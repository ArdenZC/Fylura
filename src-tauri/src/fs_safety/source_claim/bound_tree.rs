//! Single-use bounded proof for post-order removal. Every selected entry
//! goes through the same private retirement session, including the root.
mod quarantine;
pub(crate) use quarantine::Session;

use super::{is_cancelled, map_directory_error, SourceClaimError as Error, VerifiedDirectory};
use crate::fs_safety::identity::{DirectoryEntryNameBudget, DIRECTORY_IDENTITY_DEPTH_LIMIT};
use crate::platform::macos::identity::MacPhysicalIdentity as Identity;
use std::{
    collections::HashMap,
    ffi::{CStr, CString, OsStr, OsString},
    fs::File,
    io,
    os::{
        fd::{AsRawFd, FromRawFd, RawFd},
        unix::ffi::{OsStrExt, OsStringExt},
    },
    sync::atomic::AtomicBool,
};

pub(crate) struct Snapshot {
    name: OsString,
    expected: Identity,
    children: Vec<Snapshot>,
    retain: bool,
}

type Check<'a> = dyn Fn() -> Result<(), Error> + 'a;
type Select<'a> = dyn FnMut(RawFd, &OsStr, Identity, usize) -> Result<bool, Error> + 'a;
struct Plan<'a> {
    cancel: Option<&'a AtomicBool>,
    select: &'a mut Select<'a>,
    budget: DirectoryEntryNameBudget,
}

struct Execution<'a> {
    session: &'a Session,
    #[cfg(test)]
    hook: &'a mut quarantine::Hook<'a>,
    cancel: Option<&'a AtomicBool>,
    removed: usize,
    bytes: u64,
    links: HashMap<(u64, u64), u64>,
    on_removed: &'a mut dyn FnMut(),
}

impl Snapshot {
    /// Returning false preserves that subtree and all enclosing directories.
    pub(crate) fn capture(
        parent: &VerifiedDirectory,
        name: &OsStr,
        expected: Identity,
        cancel: Option<&AtomicBool>,
        mut select: impl FnMut(RawFd, &OsStr, Identity, usize) -> Result<bool, Error>,
    ) -> Result<Self, Error> {
        let mut plan = Plan {
            cancel,
            select: &mut select,
            budget: DirectoryEntryNameBudget::default(),
        };
        parent.ensure_unchanged().map_err(map_directory_error)?;
        let snapshot = plan.read(parent.raw_fd(), name.to_owned(), expected, 0)?;
        parent.ensure_unchanged().map_err(map_directory_error)?;
        Ok(snapshot)
    }

    /// Recheck the original snapshot before irreversible, non-filesystem
    /// steps such as clearing credentials. Do not refresh the proof.
    pub(crate) fn check_unchanged(&self, parent: &VerifiedDirectory) -> Result<(), Error> {
        parent.ensure_unchanged().map_err(map_directory_error)?;
        self.check_at(parent.raw_fd())?;
        parent.ensure_unchanged().map_err(map_directory_error)
    }

    fn check_at(&self, parent: RawFd) -> Result<(), Error> {
        verify(parent, &self.name, self.expected, true)?;
        if !self.children.is_empty() {
            let opened = open_directory(parent, &component(&self.name)?, self.expected)?;
            for child in &self.children {
                child.check_at(opened.as_raw_fd())?;
            }
            verify(parent, &self.name, self.expected, true)?;
        }
        Ok(())
    }

    pub(crate) fn remove(
        self,
        parent: &VerifiedDirectory,
        session: &Session,
        cancel: Option<&AtomicBool>,
        on_removed: &mut dyn FnMut(),
    ) -> Result<(), Error> {
        self.execute(
            parent,
            session,
            cancel,
            on_removed,
            #[cfg(test)]
            &mut |_, _, _| {},
        )
    }

    fn execute(
        self,
        parent: &VerifiedDirectory,
        session: &Session,
        cancel: Option<&AtomicBool>,
        on_removed: &mut dyn FnMut(),
        #[cfg(test)] hook: &mut quarantine::Hook<'_>,
    ) -> Result<(), Error> {
        let mut execution = Execution {
            session,
            #[cfg(test)]
            hook,
            cancel,
            removed: 0,
            bytes: 0,
            links: HashMap::new(),
            on_removed,
        };
        let verify_parent = || parent.ensure_unchanged().map_err(map_directory_error);
        self.visit(parent.raw_fd(), &verify_parent, &mut execution)
            .map_err(|error| {
                if execution.removed == 0 {
                    error
                } else {
                    Error::RecoveryRequired(format!(
                        "partial removal, entries removed={}, bytes removed={}, remainder retained ({error})",
                        execution.removed, execution.bytes
                    ))
                }
            })
    }

    fn visit(
        &self,
        parent: RawFd,
        check: &Check<'_>,
        execution: &mut Execution<'_>,
    ) -> Result<(), Error> {
        check_cancel(execution.cancel)?;
        check()?;
        let mut expected = self.expected;
        let key = (expected.dev, expected.ino);
        let directory = expected.file_type == libc::S_IFDIR as u32;
        if !directory {
            expected.nlink = expected
                .nlink
                .saturating_sub(*execution.links.get(&key).unwrap_or(&0));
        }
        verify(parent, &self.name, expected, true)?;
        if self.retain && self.children.is_empty() {
            return Ok(());
        }
        let name = component(&self.name)?;
        // Hold the object through exclusive transfer and final disposition.
        let opened = if directory {
            let opened = open_directory(parent, &name, expected)?;
            let check_chain = || {
                check()?;
                verify(parent, &self.name, expected, false)
            };
            check_chain()?;
            for child in &self.children {
                child.visit(opened.as_raw_fd(), &check_chain, execution)?;
            }
            opened
        } else {
            quarantine::open_leaf(parent, &name, expected)?
        };
        check_cancel(execution.cancel)?;
        check()?;
        verify(parent, &self.name, expected, !directory)?;
        if self.retain {
            return Ok(());
        }
        let entry = quarantine::Entry {
            parent,
            name: &name,
            opened: &opened,
            expected,
        };
        execution.session.retire(
            entry,
            check,
            execution.cancel,
            #[cfg(test)]
            execution.hook,
        )?;
        execution.removed += 1;
        if !directory && self.expected.nlink > 1 {
            *execution.links.entry(key).or_default() += 1;
        }
        if expected.file_type == libc::S_IFREG as u32 {
            execution.bytes = execution.bytes.saturating_add(expected.size);
        }
        (execution.on_removed)();
        Ok(())
    }
}

impl Plan<'_> {
    fn read(
        &mut self,
        parent: RawFd,
        name: OsString,
        expected: Identity,
        depth: usize,
    ) -> Result<Snapshot, Error> {
        check_cancel(self.cancel)?;
        let name_c = component(&name)?;
        verify(parent, &name, expected, true)?;
        let selected = (self.select)(parent, &name, expected, depth)?;
        let mut snapshot = Snapshot {
            name,
            expected,
            children: Vec::new(),
            retain: !selected,
        };
        if !selected {
            return Ok(snapshot);
        }
        if expected.file_type == libc::S_IFDIR as u32 {
            if depth >= DIRECTORY_IDENTITY_DEPTH_LIMIT {
                return Err(Error::MacMutationNotSupported(
                    "directory_depth_limit_exceeded",
                ));
            }
            let directory = open_directory(parent, &name_c, expected)?;
            verify(parent, &snapshot.name, expected, true)?;
            let fd = directory.as_raw_fd();
            let scan = DirectoryStream::open(&directory)?;
            while let Some(child) = scan.next()? {
                check_cancel(self.cancel)?;
                self.budget
                    .reserve(child.len())
                    .ok_or(Error::MacMutationNotSupported(
                        "directory_entry_memory_budget_exceeded",
                    ))?;
                snapshot.children.try_reserve(1).map_err(|_| {
                    Error::MacMutationNotSupported("directory_entry_buffer_allocation_failed")
                })?;
                let child_id = Identity::from_at(fd, &child)?;
                if child_id.dev != expected.dev {
                    return Err(Error::CrossDevice);
                }
                let item = self.read(fd, child, child_id, depth + 1)?;
                snapshot.retain |= item.retain;
                snapshot.children.push(item);
            }
            verify(parent, &snapshot.name, expected, true)?;
        } else if expected.file_type != libc::S_IFREG as u32
            && expected.file_type != libc::S_IFLNK as u32
        {
            return Err(Error::UnsupportedFileType);
        }
        Ok(snapshot)
    }
}

fn check_cancel(cancel: Option<&AtomicBool>) -> Result<(), Error> {
    if is_cancelled(cancel) {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

fn component(name: &OsStr) -> Result<CString, Error> {
    if name.is_empty() || name == "." || name == ".." || name.as_bytes().contains(&b'/') {
        return Err(Error::MacClaimPathUnreadable);
    }
    CString::new(name.as_bytes()).map_err(|_| Error::MacClaimPathUnreadable)
}

fn verify(parent: RawFd, name: &OsStr, expected: Identity, strict: bool) -> Result<(), Error> {
    let current = Identity::from_at(parent, name).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            Error::MacClaimPathMissing
        } else {
            Error::MacClaimPathUnreadable
        }
    })?;
    if !expected.matches(current) || (strict && !expected.matches_strict(current)) {
        return Err(Error::MacClaimNamespaceRebound);
    }
    Ok(())
}

fn open_directory(parent: RawFd, name: &CStr, expected: Identity) -> Result<File, Error> {
    let fd = unsafe {
        libc::openat(
            parent,
            name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error().into());
    }
    let opened = unsafe { File::from_raw_fd(fd) };
    if !expected.matches_strict(Identity::from_fd(&opened)?) {
        return Err(Error::MacClaimNamespaceRebound);
    }
    Ok(opened)
}

struct DirectoryStream(*mut libc::DIR);

impl DirectoryStream {
    fn open(directory: &File) -> Result<Self, Error> {
        use std::os::fd::IntoRawFd;
        let fd = directory.try_clone()?.into_raw_fd();
        let stream = unsafe { libc::fdopendir(fd) };
        if stream.is_null() {
            let error = io::Error::last_os_error();
            unsafe { libc::close(fd) };
            return Err(error.into());
        }
        Ok(Self(stream))
    }

    fn next(&self) -> Result<Option<OsString>, Error> {
        loop {
            unsafe { *libc::__error() = 0 };
            let entry = unsafe { libc::readdir(self.0) };
            if entry.is_null() {
                let errno = unsafe { *libc::__error() };
                return if errno == 0 {
                    Ok(None)
                } else {
                    Err(io::Error::from_raw_os_error(errno).into())
                };
            }
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
            if name != b"." && name != b".." {
                return Ok(Some(OsString::from_vec(name.to_vec())));
            }
        }
    }
}

impl Drop for DirectoryStream {
    fn drop(&mut self) {
        unsafe { libc::closedir(self.0) };
    }
}

#[cfg(test)]
mod tests;
