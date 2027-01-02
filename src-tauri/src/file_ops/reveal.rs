#[cfg(windows)]
use super::validate_windows_path_component;
use crate::path_identity::{normalize_text_for_platform, PathPlatform};
use std::path::Path;

// Only this entry point accepts a renderer path. ID-based callers instead
// resolve the object through their own backend authority before reveal_path.
pub(crate) async fn reveal_local_path(path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(windows)]
        validate_local_reveal_path(&path)?;
        reveal_path(path)
    })
    .await
    .map_err(|_| "reveal_task_failed".to_string())?
}

#[cfg(windows)]
pub(crate) fn validate_local_reveal_path(path: &str) -> Result<(), String> {
    use crate::path_identity::validate_windows_path_text;
    use std::path::{Component, Prefix};
    validate_windows_path_text(path)?;
    let Some(Component::Prefix(prefix)) = Path::new(path).components().next() else {
        return Err("reveal_local_path_required".into());
    };
    if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        || !Path::new(path).is_absolute()
    {
        return Err("reveal_local_path_required".into());
    }
    // Validate ordinary components as strictly as equivalent verbatim paths,
    // before the Shell can resolve a namespace, stream or device spelling.
    let normalized = path.replace('\\', "/");
    let drive = normalized.strip_prefix("//?/").unwrap_or(&normalized);
    let rest = drive.get(3..).ok_or("reveal_local_path_required")?;
    for component in rest.split('/').filter(|name| !name.is_empty()) {
        validate_windows_path_component(component)?;
    }
    Ok(())
}

pub(crate) fn reveal_path(path: String) -> Result<(), String> {
    if path.contains('\0') || !Path::new(&path).is_absolute() {
        return Err("reveal_absolute_path_required".into());
    }
    #[cfg(target_os = "macos")]
    {
        crate::platform::macos::finder::reveal_path(Path::new(&path))
    }
    #[cfg(windows)]
    {
        select_windows_item(&path)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    Err("Reveal in folder is not supported on this platform.".to_string())
}

#[cfg(windows)]
fn select_windows_item(path: &str) -> Result<(), String> {
    use windows::{
        core::PCWSTR,
        Win32::{
            System::Com::{
                CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED,
            },
            UI::Shell::{SHOpenFolderAndSelectItems, SHParseDisplayName},
        },
    };
    // Use one absolute PIDL. Neither commas nor spaces are argument delimiters.
    let wide = windows_reveal_name(path)?;
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .map_err(|_| "reveal_com_initialization_failed")?;
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    let _apartment = Apartment;
    let mut item = std::ptr::null_mut();
    unsafe { SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut item, 0, None) }
        .map_err(|_| "reveal_item_unavailable")?;
    if item.is_null() {
        return Err("reveal_item_unavailable".into());
    }
    let result = unsafe { SHOpenFolderAndSelectItems(item, None, 0) };
    unsafe { CoTaskMemFree(Some(item.cast())) };
    result.map_err(|_| "reveal_selection_failed".into())
}

#[cfg(windows)]
fn windows_reveal_name(path: &str) -> Result<Vec<u16>, String> {
    let name = crate::path_identity::shell_win32_path(path)?;
    Ok(name.encode_utf16().chain(Some(0)).collect())
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;

    #[test]
    fn reveal_converts_only_shell_safe_names_after_backend_resolution() {
        let name = windows_reveal_name(r"\\?\UNC\server\share\文件.txt").unwrap();
        assert_eq!(
            String::from_utf16(&name[..name.len() - 1]).unwrap(),
            r"\\server\share\文件.txt"
        );
        for path in [
            r"\\?\Volume{abc}\item",
            r"\\?\C:\a.",
            r"\\.\pipe\file",
            r"C:\dir\name:stream",
        ] {
            assert!(windows_reveal_name(path).is_err());
        }
    }

    #[test]
    fn reveal_accepts_one_absolute_local_path_including_commas_unicode_and_spaces() {
        for path in [
            r"C:/Users/example/Documents/sample.txt",
            r"F:\项目, 2026\report,1.doc",
            r"\\?\F:\项目\报告.pdf",
        ] {
            validate_local_reveal_path(path).unwrap();
            let wide = windows_reveal_name(path).unwrap();
            assert_eq!(wide.last(), Some(&0));
            assert_eq!(
                String::from_utf16(&wide[..wide.len() - 1]).unwrap(),
                path.strip_prefix(r"\\?\")
                    .unwrap_or(path)
                    .replace('/', "\\")
            );
        }
    }

    #[test]
    fn raw_reveal_rejects_network_device_and_shell_syntax_before_parsing() {
        for path in [
            "",
            "  ",
            "shell:AppsFolder",
            "C:relative",
            "C:/a\0b",
            r"\\host\share\x",
            r"\\?\UNC\host\share\x",
            "//host/share/x",
            r"\\.\C:\x",
            r"C:\a\..\file",
            r"C:\file:stream",
            r"C:\NUL",
            r"C:\*",
        ] {
            assert!(validate_local_reveal_path(path).is_err(), "{path:?}");
        }
    }
}

pub(crate) fn normalize_for_compare_for_os(path: &Path, os: &str) -> String {
    let platform = match os {
        "windows" => PathPlatform::Windows,
        "macos" => PathPlatform::Macos,
        _ => PathPlatform::Unix,
    };
    normalize_text_for_platform(&path.to_string_lossy(), platform)
}
