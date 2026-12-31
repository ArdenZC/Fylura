//! Standard CF_HDROP / Preferred DropEffect, with OS-owned memory lifetime.
use super::{ClipboardFiles, ClipboardSnapshot, NonZeroU64};
use std::{mem::size_of, ptr};
use windows_sys::Win32::{
    Foundation::{GlobalFree, HGLOBAL, HWND, POINT},
    System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardOwner,
            GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
            RegisterClipboardFormatW, SetClipboardData,
        },
        Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE},
    },
    UI::Shell::{DragQueryFileW, DROPFILES},
};
const CF_HDROP: u32 = 15;

struct ClipboardGuard;
impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}
fn open(owner: Option<usize>) -> Result<ClipboardGuard, String> {
    let owner = owner
        .filter(|owner| *owner != 0)
        .ok_or("workspace_clipboard_unavailable")? as HWND;
    for _ in 0..5 {
        if unsafe { OpenClipboard(owner) } != 0 {
            return Ok(ClipboardGuard);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    Err("workspace_clipboard_busy".into())
}
fn effect_format() -> Result<u32, String> {
    let name: Vec<u16> = "Preferred DropEffect\0".encode_utf16().collect();
    let format = unsafe { RegisterClipboardFormatW(name.as_ptr()) };
    if format == 0 {
        Err("workspace_clipboard_unavailable".into())
    } else {
        Ok(format)
    }
}

// Sample while OpenClipboard still excludes other writers. The HWND used to
// open a clipboard for reading is not necessarily its publishing owner.
fn owned_revision(owner: Option<usize>) -> Result<Option<NonZeroU64>, String> {
    if Some(unsafe { GetClipboardOwner() } as usize) != owner {
        return Ok(None);
    }
    NonZeroU64::new(u64::from(unsafe { GetClipboardSequenceNumber() }))
        .map(Some)
        .ok_or_else(|| "workspace_clipboard_unavailable".into())
}

pub(super) fn read(owner: Option<usize>) -> Result<ClipboardSnapshot, String> {
    let _clipboard = open(owner)?;
    if unsafe { IsClipboardFormatAvailable(CF_HDROP) } == 0 {
        return Ok((ClipboardFiles::default(), None, None));
    }
    // Explorer may advertise a delayed format and fail to render it. This
    // needs a retryable failure, not the message for a text-only clipboard.
    let drop = unsafe { GetClipboardData(CF_HDROP) };
    if drop.is_null() {
        return Err("workspace_clipboard_unavailable".into());
    }
    let count = unsafe { DragQueryFileW(drop, u32::MAX, ptr::null_mut(), 0) };
    if count == 0 || count as usize > super::MAX_PATHS {
        return Err("workspace_clipboard_invalid_files".into());
    }
    let mut paths = Vec::with_capacity(count as usize);
    for index in 0..count {
        let length = unsafe { DragQueryFileW(drop, index, ptr::null_mut(), 0) } as usize;
        if length == 0 || length > super::MAX_PATH_LENGTH {
            return Err("workspace_clipboard_invalid_files".into());
        }
        let mut path = vec![0u16; length + 1];
        let read =
            unsafe { DragQueryFileW(drop, index, path.as_mut_ptr(), path.len() as u32) } as usize;
        if read != length {
            return Err("workspace_clipboard_invalid_files".into());
        }
        paths.push(
            String::from_utf16(&path[..length]).map_err(|_| "workspace_clipboard_invalid_files")?,
        );
    }
    let effect = unsafe { GetClipboardData(effect_format()?) };
    let mut move_files = false;
    if !effect.is_null() && unsafe { GlobalSize(effect) } >= size_of::<u32>() {
        let bytes = unsafe { GlobalLock(effect) };
        if !bytes.is_null() {
            move_files = unsafe { ptr::read_unaligned(bytes.cast::<u32>()) } & 2 != 0;
            unsafe {
                GlobalUnlock(effect);
            }
        }
    }
    let revision = owned_revision(owner)?;
    let external = if move_files && revision.is_none() {
        let publisher = unsafe { GetClipboardOwner() } as usize;
        let revision = NonZeroU64::new(unsafe { GetClipboardSequenceNumber() } as u64)
            .ok_or("workspace_clipboard_unavailable")?;
        Some(super::ExternalCut {
            revision,
            publisher,
            reader: owner.ok_or("workspace_clipboard_unavailable")?,
        })
    } else {
        None
    };
    Ok((ClipboardFiles { paths, move_files }, revision, external))
}

fn matches_cut(cut: super::ExternalCut, publisher: usize, revision: u32) -> bool {
    cut.publisher != 0 && cut.publisher == publisher && cut.revision.get() == u64::from(revision)
}

pub(super) fn consume_if_current(cut: super::ExternalCut) -> bool {
    let Ok(_guard) = open(Some(cut.reader)) else {
        return false;
    };
    // Check and consume in one exclusive clipboard section. A read or a
    // successful filesystem move is never by itself permission to clear it.
    unsafe {
        matches_cut(
            cut,
            GetClipboardOwner() as usize,
            GetClipboardSequenceNumber(),
        ) && EmptyClipboard() != 0
    }
}

struct Memory(HGLOBAL);
impl Drop for Memory {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                GlobalFree(self.0);
            }
        }
    }
}
impl Memory {
    fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let memory = Self(unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) });
        if memory.0.is_null() {
            return Err("workspace_clipboard_unavailable".into());
        }
        let target = unsafe { GlobalLock(memory.0) };
        if target.is_null() {
            return Err("workspace_clipboard_unavailable".into());
        }
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), target.cast(), bytes.len());
            GlobalUnlock(memory.0);
        }
        Ok(memory)
    }
    fn publish(&mut self, format: u32) -> Result<(), String> {
        if unsafe { SetClipboardData(format, self.0) }.is_null() {
            return Err("workspace_clipboard_unavailable".into());
        }
        self.0 = ptr::null_mut(); // Ownership transfers to Windows only on success.
        Ok(())
    }
}

pub(super) fn write(files: &ClipboardFiles, owner: Option<usize>) -> Result<NonZeroU64, String> {
    let mut names = Vec::<u16>::new();
    for path in &files.paths {
        names.extend(crate::path_identity::shell_clipboard_path(path)?.encode_utf16());
        names.push(0);
    }
    names.push(0);
    let header = DROPFILES {
        pFiles: size_of::<DROPFILES>() as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: 0,
        fWide: 1,
    };
    let mut bytes = vec![0u8; size_of::<DROPFILES>() + names.len() * size_of::<u16>()];
    unsafe {
        ptr::write_unaligned(bytes.as_mut_ptr().cast::<DROPFILES>(), header);
        ptr::copy_nonoverlapping(
            names.as_ptr().cast::<u8>(),
            bytes.as_mut_ptr().add(size_of::<DROPFILES>()),
            names.len() * size_of::<u16>(),
        );
    }
    let mut drop = Memory::from_bytes(&bytes)?;
    let mut effect =
        Memory::from_bytes(&(if files.move_files { 2u32 } else { 1u32 }).to_le_bytes())?;
    let format = effect_format()?;
    let _clipboard = open(owner)?;
    if unsafe { EmptyClipboard() } == 0 {
        return Err("workspace_clipboard_unavailable".into());
    }
    drop.publish(CF_HDROP)?;
    effect.publish(format)?;
    // Check both representations while we still own the open clipboard.
    if unsafe { IsClipboardFormatAvailable(CF_HDROP) } == 0
        || unsafe { IsClipboardFormatAvailable(format) } == 0
    {
        return Err("workspace_clipboard_unavailable".into());
    }
    owned_revision(owner)?.ok_or_else(|| "workspace_clipboard_changed".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow};

    #[test]
    fn shell_paths_preserve_unicode_unc_and_long_names_and_reject_device_spelling() {
        use crate::path_identity::shell_clipboard_path as shell;
        assert_eq!(shell("//?/C:/中文/a b.txt").unwrap(), r"C:\中文\a b.txt");
        assert_eq!(
            shell("//?/UNC/server/share/中文.txt").unwrap(),
            r"\\server\share\中文.txt"
        );
        let long = format!("C:/{}中文.txt", "dir/".repeat(90));
        assert_eq!(
            shell(&format!("//?/{long}")).unwrap(),
            long.replace('/', "\\")
        );
        for invalid in [
            "//./PhysicalDrive0",
            "//?/C:/a./b",
            "//?/C:/file:stream",
            "//?/GLOBALROOT/x",
            "C:/../other",
            "//?/UNC/server",
            "C:/con",
            "relative",
        ] {
            assert!(shell(invalid).is_err(), "{invalid}");
        }
    }

    fn assert_shell_file(
        value: &str,
        canonical: &std::path::Path,
        original: &crate::fs_safety::PhysicalFileIdentity,
    ) {
        // TEMP may use an 8.3 alias (RUNNER~1). The Shell receives the expanded
        // ticket. Verify the namespace, canonical destination and original object.
        let path = std::path::Path::new(value);
        assert!(path.is_absolute() && !value.contains('/'));
        assert!(!value.starts_with(r"\\?\") && !value.starts_with(r"\\.\"));
        assert_eq!(path.canonicalize().unwrap(), canonical);
        assert!(original.physical_key.is_some());
        assert_eq!(
            &crate::fs_safety::capture_physical_identity(path).unwrap(),
            original
        );
    }

    #[test]
    fn shell_parser_resolves_the_exported_canonical_unicode_path() {
        use windows::{
            core::PCWSTR,
            Win32::{
                System::Com::{
                    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED,
                },
                UI::Shell::SHParseDisplayName,
            },
        };
        let dir =
            crate::path_filter::managed_test_temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("中文 空格 %25.txt");
        std::fs::write(&path, b"fixture").unwrap();
        let original = crate::fs_safety::capture_physical_identity(&path).unwrap();
        let canonical = path.canonicalize().unwrap();
        let ticket = crate::path_identity::normalize_path(&canonical);
        let value = crate::path_identity::shell_clipboard_path(&ticket).unwrap();
        assert_shell_file(&value, &canonical, &original);
        assert!(!value.starts_with(r"\\?\"));
        let wide = value.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let mut item = std::ptr::null_mut();
            let result = SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut item, 0, None);
            let valid = !item.is_null();
            if valid {
                CoTaskMemFree(Some(item.cast()));
            }
            CoUninitialize();
            result.unwrap();
            assert!(valid);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn completion_requires_both_clipboard_owner_and_generation() {
        let cut = super::super::ExternalCut {
            revision: NonZeroU64::new(21).unwrap(),
            publisher: 7,
            reader: 8,
        };
        assert!(matches_cut(cut, 7, 21));
        assert!(!matches_cut(cut, 7, 22));
        assert!(!matches_cut(cut, 9, 21));
        assert!(!matches_cut(cut, 0, 21));
    }

    #[test]
    #[ignore = "uses the Windows runner's native clipboard; invoke from Windows hosted CI"]
    fn native_cf_hdrop_copy_and_move_round_trip() {
        let class = "STATIC\0".encode_utf16().collect::<Vec<_>>();
        let title = "Fylura clipboard test owner\0"
            .encode_utf16()
            .collect::<Vec<_>>();
        let owner = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!owner.is_null(), "create hidden clipboard owner window");

        let root = std::env::temp_dir().join(format!(
            "fylura-native-clipboard-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).expect("create disposable clipboard fixture");
        let file = root.join("paste space %25 marker.txt");
        std::fs::write(&file, b"native CF_HDROP fixture").expect("write disposable clipboard file");
        let original = crate::fs_safety::capture_physical_identity(&file).unwrap();
        let canonical = file.canonicalize().unwrap();
        let mut last_publication = None;

        for move_files in [false, true] {
            let requested = ClipboardFiles {
                paths: vec![crate::path_identity::normalize_path(&canonical)],
                move_files,
            };
            let published =
                write(&requested, Some(owner as usize)).expect("publish native file-drop formats");
            let (actual, revision, external) =
                read(Some(owner as usize)).expect("read native file-drop formats");
            assert!(external.is_none());
            assert_eq!(revision, Some(published));
            assert_eq!(actual.paths.len(), 1);
            assert_shell_file(&actual.paths[0], &canonical, &original);
            assert_eq!(actual.move_files, move_files);
            last_publication = Some(published);
        }

        {
            let _clipboard = open(Some(owner as usize)).expect("open clipboard for test cleanup");
            assert!(last_publication.is_some());
            assert_eq!(
                owned_revision(Some(owner as usize)).unwrap(),
                last_publication
            );
            assert_ne!(
                unsafe { EmptyClipboard() },
                0,
                "clear disposable runner clipboard"
            );
        }
        assert!(read(Some(owner as usize))
            .expect("read empty clipboard")
            .0
            .paths
            .is_empty());
        unsafe {
            DestroyWindow(owner);
        }
        std::fs::remove_dir_all(root).expect("remove disposable clipboard fixture");
    }
}
