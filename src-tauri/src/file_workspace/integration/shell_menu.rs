//! Windows Shell context-menu launch on backend-owned Browse entries.

use super::{runtime::FileWorkspaceRuntime, types::BrowseShellMenuRequest};
use crate::{
    file_workspace::{browse::BrowseEntryKind, BrowseEntryRef},
    fs_safety::capture_browse_identity,
    platform::windows::shell_context_menu,
};
use std::{
    collections::HashSet,
    io::Write,
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const MAX_SHELL_MENU_ITEMS: usize = 256;
const HELPER_EXE: &str = "fylura-shell-menu-helper.exe";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const MENU_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const MAX_REPLY_BYTES: usize = 1024;
static SHELL_MENU_ACTIVE: AtomicBool = AtomicBool::new(false);

struct ShellMenuGuard;

impl ShellMenuGuard {
    fn acquire() -> Result<Self, String> {
        SHELL_MENU_ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self)
            .map_err(|_| "shell_menu_already_open".into())
    }
}

impl Drop for ShellMenuGuard {
    fn drop(&mut self) {
        SHELL_MENU_ACTIVE.store(false, Ordering::Release);
    }
}

impl FileWorkspaceRuntime {
    pub(crate) fn open_windows_shell_menu(
        &self,
        request: BrowseShellMenuRequest,
        owner_hwnd: usize,
        resource_dir: Option<&Path>,
    ) -> Result<super::types::BrowseShellMenuResponse, String> {
        self.ensure_live()?;
        let _active = ShellMenuGuard::acquire()?;
        let entries = self.resolve_shell_menu_entries(request.entry_refs)?;
        let helper = resolve_helper_path(resource_dir)?;
        let ipc = shell_context_menu::helper_request(owner_hwnd, entries);
        let payload =
            serde_json::to_vec(&ipc).map_err(|_| "shell_menu_request_invalid".to_string())?;

        if payload.len() as u64 > shell_context_menu::MAX_IPC_BYTES {
            return Err("shell_menu_request_too_large".into());
        }
        let mut child = Command::new(helper)
            .arg("--fylura-shell-menu-v1")
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW; same user token, no elevation.
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "shell_menu_helper_start_failed".to_string())?;
        let (selected, error) = exchange(&mut child, payload, REQUEST_TIMEOUT, MENU_TIMEOUT)?;
        if let Some(error) = error {
            return Err(error);
        }

        // The selected Shell verb is outside Fylura's Transfer/Journal/Restore
        // authority. BrowseMode performs a fresh enumeration when this IPC
        // returns; filesystem watchers continue observing later async work.
        Ok(super::types::BrowseShellMenuResponse { selected })
    }

    pub(super) fn resolve_shell_menu_entries(
        &self,
        entry_refs: Vec<BrowseEntryRef>,
    ) -> Result<Vec<shell_context_menu::HelperMenuEntry>, String> {
        if entry_refs.is_empty() || entry_refs.len() > MAX_SHELL_MENU_ITEMS {
            return Err("shell_menu_selection_limit".into());
        }
        let first_session = browse_session_id(&entry_refs[0])?;
        let mut seen = HashSet::with_capacity(entry_refs.len());
        let mut parent = None;
        let mut entries = Vec::with_capacity(entry_refs.len());

        for entry_ref in &entry_refs {
            let (session_id, entry_id) = browse_entry_id(entry_ref)?;
            if session_id != first_session || !seen.insert(entry_id.to_string()) {
                return Err("shell_menu_selection_invalid".into());
            }
            let entry = self
                .inner
                .browse
                .resolve_current_entry(entry_ref)
                .map_err(|_| "shell_menu_entry_changed_or_unavailable".to_string())?;
            if !matches!(
                entry.kind,
                BrowseEntryKind::File | BrowseEntryKind::Directory
            ) {
                return Err("shell_menu_entry_unavailable".into());
            }
            let expected = entry
                .identity
                .as_ref()
                .ok_or_else(|| "shell_menu_identity_unavailable".to_string())?;
            let current = capture_browse_identity(&entry.path)
                .map_err(|_| "shell_menu_entry_changed_or_unavailable".to_string())?;
            if &current != expected {
                return Err("shell_menu_entry_changed_or_unavailable".into());
            }
            let metadata = std::fs::symlink_metadata(&entry.path)
                .map_err(|_| "shell_menu_entry_changed_or_unavailable".to_string())?;
            if (entry.kind == BrowseEntryKind::File && !metadata.is_file())
                || (entry.kind == BrowseEntryKind::Directory && !metadata.is_dir())
            {
                return Err("shell_menu_entry_changed_or_unavailable".into());
            }

            // Check both the Browse spelling and its resolved filesystem
            // location so a junction or symbolic ancestor cannot disguise a
            // protected Windows directory. canonicalize reads path metadata;
            // it does not open file contents.
            let resolved_path = std::fs::canonicalize(&entry.path)
                .map_err(|_| "shell_menu_entry_changed_or_unavailable".to_string())?;
            crate::file_ops::ensure_not_safe_trash_operation(&entry.path)?;
            crate::file_ops::ensure_not_safe_trash_operation(&resolved_path)?;
            crate::file_ops::ensure_general_file_operation_allowed_for_os_with_temp(
                &entry.path,
                "windows",
                None,
            )?;
            crate::file_ops::ensure_general_file_operation_allowed_for_os_with_temp(
                &resolved_path,
                "windows",
                None,
            )?;

            let current_parent = windows_parent_key(&entry.path)?;
            if parent
                .as_ref()
                .is_some_and(|parent| parent != &current_parent)
            {
                return Err("shell_menu_selection_mixed_folders".into());
            }
            parent = Some(current_parent);
            entries.push(shell_context_menu::helper_entry(&entry.path, &current)?);
        }
        Ok(entries)
    }
}

// A reply acknowledges dispatch, not completion. A modeless property sheet
// can keep the helper alive long after the next menu has been opened.
fn exchange(
    child: &mut Child,
    payload: Vec<u8>,
    write_timeout: Duration,
    menu_timeout: Duration,
) -> Result<(bool, Option<String>), String> {
    let mut invoking = false;
    let result = (|| {
        // A stalled launch must not block a large synchronous stdin write.
        // Only this writer owns the pipe. Closing it signals end of request.
        let mut stdin = child.stdin.take().ok_or("shell_menu_helper_write_failed")?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("shell-menu-request".into())
            .spawn(move || {
                let written = stdin.write_all(&payload);
                drop(stdin);
                let _ = tx.send(written);
            })
            .map_err(|_| "shell_menu_helper_write_failed")?;
        rx.recv_timeout(write_timeout)
            .map_err(|_| "shell_menu_helper_write_failed")?
            .map_err(|_| "shell_menu_helper_write_failed")?;

        let stdout = child.stdout.take().ok_or("shell_menu_helper_wait_failed")?;
        let deadline = Instant::now() + menu_timeout;
        loop {
            // Sample exit first so a final reply written just before exit
            // cannot be lost. Never read until EOF, even for a crashed helper.
            let status = child
                .try_wait()
                .map_err(|_| "shell_menu_helper_wait_failed")?;
            if let Some(reply) = peek_reply(&stdout, &mut invoking)? {
                if reply.1.is_none() && status.is_some_and(|s| !s.success()) {
                    return Err("shell_menu_helper_abnormal_exit".into());
                }
                return Ok(reply);
            }
            if status.is_some() {
                return Err("shell_menu_helper_abnormal_exit".into());
            }
            if Instant::now() >= deadline {
                return Err("shell_menu_helper_wait_failed".into());
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    })();
    if result.is_err() && !invoking {
        // Terminate a stalled launch or menu, never a Shell operation
        // already handed off or a descendant application.
        let _ = child.kill();
    }
    result
}

fn peek_reply(
    stdout: &impl AsRawHandle,
    invoking: &mut bool,
) -> Result<Option<(bool, Option<String>)>, String> {
    use windows_sys::Win32::System::Pipes::PeekNamedPipe;
    let mut bytes = [0; MAX_REPLY_BYTES];
    let mut count = 0;
    // The one JSON line fits in the pipe. Peeking leaves partial frames in
    // place and cannot block on a missing newline from a Shell extension.
    let ok = unsafe {
        PeekNamedPipe(
            stdout.as_raw_handle(),
            bytes.as_mut_ptr().cast(),
            bytes.len() as u32,
            &mut count,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err("shell_menu_helper_abnormal_exit".into());
    }
    let frame = &bytes[..count as usize];
    *invoking |= frame.first() == Some(&shell_context_menu::INVOKING);
    parse_reply(frame)
}

fn parse_reply(bytes: &[u8]) -> Result<Option<(bool, Option<String>)>, String> {
    if let Some(end) = bytes.iter().position(|b| *b == b'\n') {
        return shell_context_menu::helper_response(&bytes[..end]).map(Some);
    }
    if bytes.len() >= MAX_REPLY_BYTES {
        return Err("shell_menu_helper_response_invalid".into());
    }
    Ok(None)
}

fn browse_session_id(entry_ref: &BrowseEntryRef) -> Result<&str, String> {
    browse_entry_id(entry_ref).map(|(session_id, _)| session_id)
}

fn browse_entry_id(entry_ref: &BrowseEntryRef) -> Result<(&str, &str), String> {
    match entry_ref {
        BrowseEntryRef::Ephemeral {
            browse_session_id,
            entry_id,
        } => Ok((browse_session_id, entry_id)),
    }
}

fn windows_parent_key(path: &Path) -> Result<String, String> {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(|parent| {
            parent
                .to_string_lossy()
                .replace('/', "\\")
                .trim_end_matches('\\')
                .to_ascii_lowercase()
        })
        .ok_or_else(|| "shell_menu_entry_unavailable".to_string())
}

fn resolve_helper_path(resource_dir: Option<&Path>) -> Result<PathBuf, String> {
    let triple = option_env!("TAURI_ENV_TARGET_TRIPLE").unwrap_or("x86_64-pc-windows-msvc");
    let mut resource_error = None;
    if let Some(resources) = resource_dir {
        let packaged = resources
            .join("binaries")
            .join(format!("fylura-shell-menu-helper-{triple}.exe"));
        if packaged.is_file() {
            return Ok(packaged);
        }
        let flat = resources.join(HELPER_EXE);
        if flat.is_file() {
            return Ok(flat);
        }
        let has_differently_named_helper = std::fs::read_dir(resources.join("binaries"))
            .ok()
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .any(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                name.starts_with("fylura-shell-menu-helper-") && name.ends_with(".exe")
            });
        resource_error = Some(if has_differently_named_helper {
            "shell_menu_helper_path_invalid".into()
        } else {
            "shell_menu_helper_not_packaged".into()
        });
    }
    // Dev builds place the helper next to the app executable. Prefer bundle
    // resources above this fallback so a stale neighboring binary cannot
    // shadow the version shipped with an installed app.
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|parent| parent.join(HELPER_EXE)));
    if let Some(path) = sibling.filter(|path| path.is_file()) {
        return Ok(path);
    }
    Err(resource_error.unwrap_or_else(|| "shell_menu_helper_not_packaged".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_does_not_wait_for_an_inherited_writer_or_parse_a_partial_frame() {
        let (read, mut write) = std::io::pipe().unwrap();
        let _other_writer = write.try_clone().unwrap();
        let mut invoking = false;
        write.write_all(&[shell_context_menu::INVOKING]).unwrap();
        assert_eq!(peek_reply(&read, &mut invoking).unwrap(), None);
        assert!(invoking);
        write
            .write_all(br#"{"selected":true,"error":null}"#)
            .unwrap();
        assert_eq!(peek_reply(&read, &mut invoking).unwrap(), None);
        write.write_all(b"\n").unwrap();
        drop(write);
        assert_eq!(
            peek_reply(&read, &mut invoking).unwrap(),
            Some((true, None))
        );
        assert!(parse_reply(&[b'x'; MAX_REPLY_BYTES]).is_err());
        assert!(parse_reply(b"not json\n").is_err());
    }

    #[test]
    fn stalled_helper_is_terminated_when_the_request_cannot_be_written() {
        const CHILD: &str = "FYLURA_SHELL_MENU_STALLED_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            std::thread::sleep(Duration::from_secs(20));
            return;
        }
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("file_workspace::integration::shell_menu::tests::stalled_helper_is_terminated_when_the_request_cannot_be_written")
            .env(CHILD, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let result = exchange(
            &mut child,
            vec![b'x'; 1024 * 1024],
            Duration::from_millis(200),
            Duration::ZERO,
        );
        assert!(!child.wait().unwrap().success());
        assert_eq!(result.unwrap_err(), "shell_menu_helper_write_failed");
    }

    #[test]
    fn same_folder_comparison_ignores_windows_case_and_trailing_separator() {
        assert_eq!(
            windows_parent_key(Path::new(r"C:\Users\A\One.txt")).unwrap(),
            windows_parent_key(Path::new(r"c:\users\a\Two.txt")).unwrap()
        );
        assert_ne!(
            windows_parent_key(Path::new(r"C:\Users\A\One.txt")).unwrap(),
            windows_parent_key(Path::new(r"C:\Users\B\Two.txt")).unwrap()
        );
    }

    #[test]
    fn packaged_helper_resource_is_resolved_before_the_dev_sibling() {
        struct TestDirectory(PathBuf);
        impl Drop for TestDirectory {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let root = std::env::temp_dir().join(format!(
            "fylura-shell-helper-resource-{}",
            uuid::Uuid::new_v4()
        ));
        let binary_dir = root.join("binaries");
        std::fs::create_dir_all(&binary_dir).expect("create packaged resource directory");
        let _cleanup = TestDirectory(root.clone());
        let triple = option_env!("TAURI_ENV_TARGET_TRIPLE").unwrap_or("x86_64-pc-windows-msvc");
        let packaged = binary_dir.join(format!("fylura-shell-menu-helper-{triple}.exe"));
        std::fs::write(&packaged, b"test helper placeholder").expect("stage helper placeholder");

        assert_eq!(resolve_helper_path(Some(&root)).unwrap(), packaged);
    }

    #[test]
    fn helper_resource_failures_distinguish_missing_package_from_wrong_path() {
        struct TestDirectory(PathBuf);
        impl Drop for TestDirectory {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let root = std::env::temp_dir().join(format!(
            "fylura-shell-helper-diagnostics-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(root.join("binaries")).expect("create resource directory");
        let _cleanup = TestDirectory(root.clone());
        assert_eq!(
            resolve_helper_path(Some(&root)).unwrap_err(),
            "shell_menu_helper_not_packaged"
        );
        std::fs::write(
            root.join("binaries/fylura-shell-menu-helper-aarch64-pc-windows-msvc.exe"),
            b"wrong target helper",
        )
        .expect("stage wrong target helper");
        assert_eq!(
            resolve_helper_path(Some(&root)).unwrap_err(),
            "shell_menu_helper_path_invalid"
        );
    }
}
