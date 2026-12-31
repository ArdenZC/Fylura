//! Windows cleanup never resolves a descendant by its full path. Hold every
//! ancestor and every removal target without delete sharing, enumerate through
//! the parent handle, and issue disposition on the exact checked handle.
use super::{safe_trash_name, windows_owner, CleanupResult, DATABASE_NAME};
use crate::fs_safety::{
    verified_directory::{open_windows_child_handle, open_windows_root},
    PathGuardError,
};
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fs::File,
    io,
    mem::{offset_of, size_of, size_of_val},
    os::windows::{ffi::OsStringExt, io::AsRawHandle},
    path::{Component, Path, Prefix},
};
use windows_sys::{
    Wdk::Storage::FileSystem::{
        FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_NO_RECALL,
    },
    Win32::{
        Foundation::{GetLastError, ERROR_NO_MORE_FILES},
        Storage::FileSystem::{
            FileDispositionInfo, FileIdBothDirectoryInfo, FileIdBothDirectoryRestartInfo,
            GetFileInformationByHandle, GetFileInformationByHandleEx, SetFileInformationByHandle,
            BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_READONLY,
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO, FILE_ID_BOTH_DIR_INFO,
            FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
            READ_CONTROL, SYNCHRONIZE,
        },
    },
};

const STOP: &str = "Cannot verify or remove Fylura data safely. Close Fylura, inspect the original profile and retry as its owner.";
const DB_STOP: &str =
    "Cannot reserve the Fylura database. Close Fylura and retry as the data owner.";

#[derive(Clone, Copy, PartialEq, Eq)]
struct Entry {
    id: u64,
    directory: bool,
}

// FileIdBothDirectoryInfo returns a chain of variable-size records. Bound
// each name to its own record before decoding the original UTF-16 component.
fn inventory(parent: &File) -> Result<BTreeMap<OsString, Entry>, String> {
    let mut names = BTreeMap::new();
    let mut buffer = vec![0u64; 8192];
    let mut class = FileIdBothDirectoryRestartInfo;
    loop {
        let bytes = size_of_val(buffer.as_slice());
        if unsafe {
            GetFileInformationByHandleEx(
                parent.as_raw_handle(),
                class,
                buffer.as_mut_ptr().cast(),
                bytes as u32,
            )
        } == 0
        {
            if unsafe { GetLastError() } == ERROR_NO_MORE_FILES {
                return Ok(names);
            }
            return Err(STOP.into());
        }
        class = FileIdBothDirectoryInfo;
        let mut position = 0;
        loop {
            if position + size_of::<FILE_ID_BOTH_DIR_INFO>() > bytes {
                return Err(STOP.into());
            }
            let raw = unsafe { buffer.as_ptr().cast::<u8>().add(position) };
            let info = unsafe { raw.cast::<FILE_ID_BOTH_DIR_INFO>().read_unaligned() };
            let next = info.NextEntryOffset as usize;
            let length = info.FileNameLength as usize;
            let start = offset_of!(FILE_ID_BOTH_DIR_INFO, FileName);
            let available = if next == 0 { bytes - position } else { next };
            if !position.is_multiple_of(8)
                || length == 0
                || !length.is_multiple_of(2)
                || available > bytes - position
                || start + length > available
            {
                return Err(STOP.into());
            }
            let name = OsString::from_wide(unsafe {
                std::slice::from_raw_parts(raw.add(start).cast::<u16>(), length / 2)
            });
            if name != "." && name != ".." {
                let entry = Entry {
                    id: info.FileId as u64,
                    directory: info.FileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0,
                };
                if names.insert(name, entry).is_some() {
                    return Err(STOP.into());
                }
            }
            if next == 0 {
                break;
            }
            position += next;
        }
    }
}

fn verify(file: &File, expected: Option<Entry>) -> Result<(), String> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
        || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
    {
        return Err(STOP.into());
    }
    let entry = Entry {
        id: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
        directory: info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0,
    };
    if entry.id == 0
        || expected.is_some_and(|original| original != entry)
        || (!entry.directory
            && (info.nNumberOfLinks != 1 || info.dwFileAttributes & FILE_ATTRIBUTE_READONLY != 0))
    {
        return Err(STOP.into());
    }
    windows_owner::check_file(file)
}

fn open_target(parent: &File, name: &OsStr, directory: bool) -> Result<File, PathGuardError> {
    open_windows_child_handle(
        parent,
        name,
        DELETE
            | READ_CONTROL
            | FILE_READ_ATTRIBUTES
            | SYNCHRONIZE
            | if directory { FILE_LIST_DIRECTORY } else { 0 },
        if directory { FILE_SHARE_READ } else { 0 },
        FILE_OPEN,
        // FILE_DIRECTORY_FILE rejects FILE_OPEN_NO_RECALL. All opens are
        // no-follow and reparse directories are rejected before enumeration.
        if directory {
            FILE_DIRECTORY_FILE
        } else {
            FILE_NON_DIRECTORY_FILE | FILE_OPEN_NO_RECALL
        },
    )
}

fn dispose(file: File) -> Result<(), String> {
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&disposition as *const FILE_DISPOSITION_INFO).cast(),
            size_of_val(&disposition) as u32,
        )
    } == 0
    {
        return Err(STOP.into());
    }
    Ok(())
}

struct Directory {
    handle: File,
    expected: BTreeMap<OsString, Entry>,
    items: Vec<(OsString, Target)>,
}

enum Target {
    File(File),
    Database(File),
    Directory(Directory),
}

impl Directory {
    fn prepare(
        handle: File,
        data_root: bool,
        depth: usize,
        preserved: &mut usize,
    ) -> Result<Self, String> {
        if depth > 128 {
            return Err(STOP.into());
        }
        let expected = inventory(&handle)?;
        let mut items = Vec::new();
        for (name, entry) in &expected {
            if safe_trash_name(name) {
                *preserved += 1;
                continue;
            }
            let database = data_root
                && ["", "-wal", "-shm", "-journal"].iter().any(|suffix| {
                    name.eq_ignore_ascii_case(OsStr::new(&format!("{DATABASE_NAME}{suffix}")))
                });
            if database && entry.directory {
                return Err(DB_STOP.into());
            }
            let file = open_target(&handle, name, entry.directory).map_err(|_| {
                if database {
                    DB_STOP
                } else {
                    STOP
                }
            })?;
            verify(&file, Some(*entry))?;
            let target = if entry.directory {
                Target::Directory(Self::prepare(file, false, depth + 1, preserved)?)
            } else if database {
                Target::Database(file)
            } else {
                Target::File(file)
            };
            items.push((name.clone(), target));
        }
        Ok(Self {
            handle,
            expected,
            items,
        })
    }

    fn revalidate(&self) -> Result<(), String> {
        verify(&self.handle, None)?;
        if inventory(&self.handle)? != self.expected {
            return Err(STOP.into());
        }
        for (name, target) in &self.items {
            match target {
                Target::Directory(child) => child.revalidate()?,
                Target::File(file) | Target::Database(file) => {
                    verify(file, Some(self.expected[name]))?
                }
            }
        }
        Ok(())
    }

    // The first pass retains SQLite and its sidecars exclusively through
    // credential removal. A second pass can dispose only those same handles.
    fn remove_items(&mut self, keep_database: bool) -> Result<(), String> {
        for (name, target) in std::mem::take(&mut self.items) {
            match target {
                Target::Database(_) if keep_database => {
                    self.items.push((name, target));
                    continue;
                }
                Target::File(file) | Target::Database(file) => dispose(file)?,
                Target::Directory(mut child) => {
                    child.remove_items(keep_database)?;
                    if !child.expected.is_empty() {
                        self.items.push((name, Target::Directory(child)));
                        continue;
                    }
                    dispose(child.handle)?;
                }
            }
            self.expected.remove(&name);
        }
        if inventory(&self.handle)? != self.expected {
            return Err(STOP.into());
        }
        Ok(())
    }
}

pub(super) struct Cleanup {
    root: Option<Directory>,
    // Retain the whole path, even when a parent is user-writable.
    ancestors: Vec<File>,
    missing: Option<OsString>,
    preserved: usize,
}

impl Cleanup {
    pub(super) fn prepare(path: &Path, data: bool) -> Result<Self, String> {
        let mut components = path.components();
        let Some(Component::Prefix(prefix)) = components.next() else {
            return Err(STOP.into());
        };
        if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
            || components.next() != Some(Component::RootDir)
        {
            return Err(STOP.into());
        }
        let volume: std::path::PathBuf = path.components().take(2).collect();
        let mut plan = Self {
            root: None,
            ancestors: vec![open_windows_root(&volume, false).map_err(|_| STOP)?],
            missing: None,
            preserved: 0,
        };
        let mut parts = components.peekable();
        while let Some(component) = parts.next() {
            let Component::Normal(name) = component else {
                return Err(STOP.into());
            };
            let parent = plan.ancestors.last().ok_or(STOP)?;
            let final_component = parts.peek().is_none();
            let opened = if final_component {
                open_target(parent, name, true)
            } else {
                open_windows_child_handle(
                    parent,
                    name,
                    FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    FILE_OPEN,
                    FILE_DIRECTORY_FILE,
                )
            };
            let file = match opened {
                Ok(file) => file,
                Err(PathGuardError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
                    plan.missing = Some(name.to_os_string());
                    return Ok(plan);
                }
                Err(_) => return Err(STOP.into()),
            };
            if final_component {
                verify(&file, None)?;
                plan.root = Some(Directory::prepare(file, data, 0, &mut plan.preserved)?);
                return Ok(plan);
            }
            if crate::app_data::redirected(&file.metadata().map_err(|_| STOP)?) {
                return Err(STOP.into());
            }
            plan.ancestors.push(file);
        }
        Err(STOP.into())
    }

    pub(super) fn revalidate(&self) -> Result<(), String> {
        for parent in &self.ancestors {
            if crate::app_data::redirected(&parent.metadata().map_err(|_| STOP)?) {
                return Err(STOP.into());
            }
        }
        if let Some(root) = &self.root {
            root.revalidate()?;
        } else {
            // An absent root is a valid orphan-credential recovery case.
            // Its first absent component must still be absent under the
            // pinned parent. Never adopt a directory created mid-cleanup.
            let result = open_windows_child_handle(
                self.ancestors.last().ok_or(STOP)?,
                self.missing.as_deref().ok_or(STOP)?,
                FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                FILE_SHARE_READ,
                FILE_OPEN,
                FILE_OPEN_NO_RECALL,
            );
            if !matches!(result, Err(PathGuardError::Io(error)) if error.kind() == io::ErrorKind::NotFound)
            {
                return Err(STOP.into());
            }
        }
        Ok(())
    }

    pub(super) fn remove_non_database(&mut self) -> Result<(), String> {
        if let Some(root) = &mut self.root {
            root.remove_items(true)?;
        }
        self.revalidate()
    }

    pub(super) fn finish(self) -> Result<CleanupResult, String> {
        self.revalidate()?;
        if let Some(mut root) = self.root {
            root.remove_items(false)?;
            if root.expected.is_empty() {
                dispose(root.handle)?;
            }
        }
        Ok(CleanupResult {
            preserved_safe_trash_roots: self.preserved,
        })
    }
}
