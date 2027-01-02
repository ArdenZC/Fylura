//! Darwin Level B retirement. Only a fresh exclusive slot in the verified,
//! private session may be unlinked. The original parent/name is never an
//! unlink target. This confines the remaining namespace operation to the
//! current user's private session. It is not kernel exclusion of other code
//! already running as that user.
use super::super::{
    macos_private_claim_path, open_macos_private_claim_parent, private_claim_names,
    CLAIM_NAME_PREFIX,
};
use super::{
    check_cancel, component, map_directory_error, verify, Check, Error, Identity, VerifiedDirectory,
};
use std::{
    ffi::{CStr, OsStr},
    fs::File,
    io,
    os::{
        fd::{FromRawFd, RawFd},
        unix::ffi::OsStrExt,
    },
    sync::atomic::AtomicBool,
};
use uuid::Uuid;

#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Point {
    BeforeTransfer,
    AfterTransfer,
    BeforeDisposition,
}

#[cfg(test)]
pub(super) type Hook<'a> = dyn FnMut(Point, Identity, &OsStr) + 'a;

pub(crate) struct Session {
    pub(super) directory: VerifiedDirectory,
}

pub(super) struct Entry<'a> {
    pub parent: RawFd,
    pub name: &'a CStr,
    pub opened: &'a File,
    pub expected: Identity,
}

// Bind symlinks as links. An event-only fd pins metadata without requesting
// content, including for a replaced or provider-backed leaf.
pub(super) fn open_leaf(parent: RawFd, name: &CStr, expected: Identity) -> Result<File, Error> {
    let link_policy = if expected.file_type == libc::S_IFLNK as u32 {
        libc::O_SYMLINK
    } else {
        libc::O_NOFOLLOW
    };
    let flags = libc::O_CLOEXEC | libc::O_NONBLOCK | libc::O_EVTONLY | link_policy;
    let fd = unsafe { libc::openat(parent, name.as_ptr(), flags) };
    if fd < 0 {
        return Err(io::Error::last_os_error().into());
    }
    let file = unsafe { File::from_raw_fd(fd) };
    if !expected.matches_strict(Identity::from_fd(&file)?) {
        return Err(Error::MacClaimNamespaceRebound);
    }
    Ok(file)
}

impl Session {
    // The journal already locates the original fresh claim session. Keep a
    // retained entry next to that claim, even if it is the root itself.
    pub(in crate::fs_safety::source_claim) fn for_claim(
        original: &VerifiedDirectory,
        parent: &VerifiedDirectory,
        name: &OsStr,
    ) -> Result<Self, Error> {
        original.ensure_unchanged().map_err(map_directory_error)?;
        let (_, session, _) = private_claim_names(original, &parent.path().join(name))?;
        let session_id = session.to_str().and_then(|s| Uuid::try_parse(s).ok());
        if !session_id.is_some_and(|id| id.get_version_num() == 4)
            || original.identity().volume_id != parent.identity().volume_id
        {
            return Err(Error::MacClaimIdentityMismatch);
        }
        let directory =
            VerifiedDirectory::open_existing(parent.path()).map_err(map_directory_error)?;
        if directory.identity() != parent.identity() {
            return Err(Error::MacClaimNamespaceRebound);
        }
        Self::checked(directory)
    }

    // Explicit uninstall has no pre-existing source claim. Reserve its own
    // fresh session using the same no-follow, exclusive mkdir authority.
    pub(crate) fn create(parent: &VerifiedDirectory) -> Result<Self, Error> {
        parent.ensure_unchanged().map_err(map_directory_error)?;
        let path = macos_private_claim_path(
            parent.path(),
            &format!("{CLAIM_NAME_PREFIX}{}", Uuid::new_v4()),
        );
        let directory = open_macos_private_claim_parent(parent, &path)?;
        parent.ensure_unchanged().map_err(map_directory_error)?;
        Self::checked(directory)
    }

    fn checked(directory: VerifiedDirectory) -> Result<Self, Error> {
        let session = Self { directory };
        session.verify()?;
        Ok(session)
    }

    pub(crate) fn verify(&self) -> Result<(), Error> {
        self.directory
            .ensure_unchanged()
            .map_err(map_directory_error)?;
        let fd = self.directory.raw_fd();
        let mut stat = unsafe { std::mem::zeroed::<libc::stat>() };
        let mut volume = unsafe { std::mem::zeroed::<libc::statfs>() };
        if unsafe { libc::fstat(fd, &mut stat) } != 0
            || unsafe { libc::fstatfs(fd, &mut volume) } != 0
        {
            return Err(io::Error::last_os_error().into());
        }
        // Emulated ownership or an inherited ACL can invalidate 0700.
        if stat.st_uid != unsafe { libc::geteuid() }
            || stat.st_mode & libc::S_IFMT != libc::S_IFDIR
            || stat.st_mode & 0o7777 != 0o700
            || volume.f_flags & (libc::MNT_LOCAL | libc::MNT_IGNORE_OWNERSHIP) as u32
                != libc::MNT_LOCAL as u32
            || !absent_extended_acl(fd)
        {
            return Err(Error::MacMutationNotSupported(
                "mac_private_retirement_unverified",
            ));
        }
        Ok(())
    }

    pub(super) fn retire(
        &self,
        entry: Entry<'_>,
        check: &Check<'_>,
        cancel: Option<&AtomicBool>,
        #[cfg(test)] hook: &mut Hook<'_>,
    ) -> Result<(), Error> {
        self.verify()?;
        let slot_name = format!("{CLAIM_NAME_PREFIX}{}", Uuid::new_v4());
        let slot = OsStr::new(&slot_name);
        let slot_c = component(slot)?;
        let destination = self.directory.raw_fd();
        let expected = entry.expected;
        let directory = expected.file_type == libc::S_IFDIR as u32;
        check_cancel(cancel)?;
        #[cfg(test)]
        hook(Point::BeforeTransfer, expected, slot);
        if unsafe {
            libc::renameatx_np(
                entry.parent,
                entry.name.as_ptr(),
                destination,
                slot_c.as_ptr(),
                libc::RENAME_EXCL,
            )
        } != 0
        {
            return Err(io::Error::last_os_error().into());
        }

        // No rollback by name. The transferred entry might itself be a
        // replacement. Preserve both names and report the actual private slot.
        let validate = || -> Result<(), Error> {
            check_cancel(cancel)?;
            check()?;
            self.verify()?;
            match Identity::from_at(entry.parent, OsStr::from_bytes(entry.name.to_bytes())) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Ok(_) => return Err(Error::MacClaimNamespaceRebound),
                Err(_) => return Err(Error::MacClaimPathUnreadable),
            }
            let held = Identity::from_fd(entry.opened)?;
            if !expected.matches(held)
                || expected.mode != held.mode
                || (!directory && !expected.matches_strict(held))
            {
                return Err(Error::MacClaimNamespaceRebound);
            }
            verify(destination, slot, held, true)
        };
        (|| -> Result<(), Error> {
            #[cfg(test)]
            hook(Point::AfterTransfer, expected, slot);
            validate()?;
            self.directory.sync()?;
            #[cfg(test)]
            hook(Point::BeforeDisposition, expected, slot);
            validate()?;
            let flags = if directory { libc::AT_REMOVEDIR } else { 0 };
            if unsafe { libc::unlinkat(destination, slot_c.as_ptr(), flags) } != 0 {
                return Err(io::Error::last_os_error().into());
            }
            Ok(())
        })().map_err(|error| {
            let session = self.directory.path().file_name().unwrap_or_default();
            let observed = Identity::from_at(destination, slot)
                .map(|id| format!("{}:{}", id.dev, id.ino))
                .unwrap_or_else(|_| "unknown".to_owned());
            Error::RecoveryRequired(format!(
                "manual_review: private retirement session={session:?}, slot={slot_name}, expected={}:{}, observed={observed} ({error})",
                expected.dev, expected.ino
            ))
        })
    }
}

// Darwin acl_get_fd returns null with ENOENT when the descriptor has no
// extended ACL. Reject even an unreadable or unsupported ACL.
fn absent_extended_acl(fd: RawFd) -> bool {
    extern "C" {
        fn acl_get_fd(fd: libc::c_int) -> *mut libc::c_void;
        fn acl_free(acl: *mut libc::c_void) -> libc::c_int;
    }
    unsafe {
        *libc::__error() = 0;
        let acl = acl_get_fd(fd);
        if acl.is_null() {
            return *libc::__error() == libc::ENOENT;
        }
        acl_free(acl);
    }
    false
}
