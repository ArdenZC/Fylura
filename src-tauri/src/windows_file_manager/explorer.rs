use super::OPEN_FOLDER;

// The Shell appends one protective dot even to a root. Only accept filesystem
// folders, never arbitrary commands, device paths, URLs or virtual namespaces.
fn shell_folder(args: &[String]) -> Option<&str> {
    let [_, flag, value] = args else { return None };
    if flag != OPEN_FOLDER {
        return None;
    }
    let path = value.strip_suffix('.')?;
    let rest = path.strip_prefix(r"\\")?;
    let unc = if let Some(extended) = rest.strip_prefix(r"?\") {
        if let Some(volume) = extended.strip_prefix("Volume{") {
            let (id, tail) = volume.split_once(r"}\")?;
            if id.len() != 36
                || !id.bytes().enumerate().all(|(i, byte)| {
                    if matches!(i, 8 | 13 | 18 | 23) {
                        byte == b'-'
                    } else {
                        byte.is_ascii_hexdigit()
                    }
                })
                || (!tail.is_empty() && !valid_components(tail))
            {
                return None;
            }
            return Some(path);
        }
        extended.strip_prefix(r"UNC\")?
    } else {
        rest
    };
    let (host, share) = unc.split_once('\\')?;
    if share.is_empty()
        || !valid_components(unc)
        || host.contains([' ', '@'])
        || share.split('\\').next()?.eq_ignore_ascii_case("pipe")
    {
        return None;
    }
    Some(path)
}

fn valid_components(value: &str) -> bool {
    !value.contains([':', '"', '/', '|', '<', '>', '?', '*'])
        && !value.chars().any(char::is_control)
        && value
            .strip_suffix('\\')
            .unwrap_or(value)
            .split('\\')
            .all(|part| !part.is_empty() && !part.ends_with([' ', '.']) && !part.starts_with("::{"))
}

#[cfg(all(windows, not(feature = "native-qa")))]
pub fn route_shell_folder(args: &[String]) -> bool {
    use std::{
        ffi::OsString,
        os::windows::{ffi::OsStringExt, process::CommandExt},
        path::{Path, PathBuf},
        process::Command,
    };
    use windows_sys::{
        core::w,
        Win32::{
            System::SystemInformation::GetWindowsDirectoryW,
            UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK},
        },
    };

    let Some(folder) = shell_folder(args) else {
        return false;
    };
    let mut buffer = vec![0u16; 32768];
    // SAFETY: buffer is writable for its declared size in wide characters.
    let len = unsafe { GetWindowsDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    // Explicitly launch the system Explorer in new-window mode. A default
    // Shell verb would re-enter Fylura. Quote even comma-only names, and
    // never pass a non-directory target to Explorer as an executable.
    if len > 0 && len < buffer.len() && Path::new(folder).is_dir() {
        let explorer = PathBuf::from(OsString::from_wide(&buffer[..len])).join("explorer.exe");
        if Command::new(explorer)
            .raw_arg(format!(r#"/n,"{folder}""#))
            .spawn()
            .is_ok()
        {
            return true;
        }
    }
    // SAFETY: both strings are static and nul-terminated. No path is logged.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            w!("Could not open this folder in File Explorer."),
            w!("Fylura"),
            MB_OK | MB_ICONERROR,
        );
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explorer_only_receives_an_explicit_filesystem_folder_request() {
        let args = |value: &str| {
            [
                "fylura.exe".to_owned(),
                OPEN_FOLDER.to_owned(),
                value.to_owned(),
            ]
        };
        for folder in [
            r"\\NAS\share",
            r"\\192.168.1.1\Docs\file,1",
            r"\\wsl.localhost\Ubuntu\home\项目 & docs",
            r"\\?\UNC\NAS\share\",
            r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\",
        ] {
            let launch = args(&format!("{folder}."));
            assert_eq!(shell_folder(&launch), Some(folder));
            assert!(super::super::parse_launch(&launch).is_none());
        }
        for invalid in [
            r"C:\Work.",
            r"\\server.",
            r"\\server\.",
            r"\\.\C:\.",
            r"\\?\GLOBALROOT\Device\.",
            r"\\?\Volume{bad}\.",
            r"\\NAS\pipe\name.",
            r"\\NAS\share\..\other.",
            r"\\NAS\share\x:stream.",
            r"\\NAS\share\missing-dot",
            r#"\\NAS\share\",/select,evil."#,
        ] {
            assert!(shell_folder(&args(invalid)).is_none(), "{invalid}");
        }
        assert!(shell_folder(&[
            "fylura.exe".into(),
            "--background".into(),
            r"\\NAS\Share.".into()
        ])
        .is_none());
    }
}
