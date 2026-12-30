//! Per-user Windows folder routing. No paths are carried by window events.
use crate::window_auth::require_main_window;
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::Mutex;
use tauri::{Runtime, State, WebviewWindow};

#[cfg(any(test, windows))]
mod associations;
#[cfg(any(test, all(windows, not(feature = "native-qa"))))]
mod explorer;
#[cfg(windows)]
mod registry;
#[cfg(all(windows, not(feature = "native-qa")))]
pub use explorer::route_shell_folder;

const OPEN_FILES: &str = "--fylura-open-files";
const OPEN_FOLDER: &str = "--fylura-open-folder";

#[derive(Debug, PartialEq, Serialize)]
pub struct FolderRequest {
    path: Option<String>,
}

pub(crate) fn parse_launch(args: &[String]) -> Option<FolderRequest> {
    if !cfg!(windows) {
        return None;
    }
    let path = match args {
        [_, flag] if flag == OPEN_FILES => None,
        [_, flag, value] if flag == OPEN_FOLDER => {
            // The command template adds one literal dot to protect the trailing
            // backslash in a quoted drive root. Never trim a real path component.
            let path = value.strip_suffix('.')?;
            let bytes = path.as_bytes();
            if !matches!(bytes, [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic())
                || path[3..].contains([':', '"', '/', '|', '<', '>', '?', '*'])
                || path.chars().any(char::is_control)
                || path[3..].split('\\').any(|s| matches!(s, "." | ".."))
            {
                return None;
            }
            Some(path.to_owned())
        }
        _ => return None,
    };
    Some(FolderRequest { path })
}

// Retain pending requests in arrival order during startup, modal prompts and
// pane restoration. Bound memory even if another process floods the inbox.
const MAX_PENDING: usize = 128;
pub struct FolderInbox(Mutex<VecDeque<FolderRequest>>);

impl FolderInbox {
    pub fn new(args: &[String]) -> Self {
        Self(Mutex::new(parse_launch(args).into_iter().collect()))
    }

    pub fn receive(&self, args: &[String]) -> bool {
        let Some(request) = parse_launch(args) else {
            return false;
        };
        let mut pending = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if pending.len() >= MAX_PENDING {
            return false;
        }
        pending.push_back(request);
        true
    }

    pub fn pending(&self) -> bool {
        !self.0.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
    }

    fn take(&self) -> Option<FolderRequest> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).pop_front()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileManagerStatus {
    Unavailable,
    Disabled,
    Enabled,
    Conflict,
    Partial,
}

#[tauri::command]
pub fn take_windows_folder_request<R: Runtime>(
    window: WebviewWindow<R>,
    inbox: State<'_, FolderInbox>,
) -> Result<Option<FolderRequest>, String> {
    require_main_window(&window)?;
    Ok(inbox.take())
}

#[tauri::command]
pub async fn get_windows_file_manager_status<R: Runtime>(
    window: WebviewWindow<R>,
) -> Result<FileManagerStatus, String> {
    require_main_window(&window)?;
    tauri::async_runtime::spawn_blocking(move || integration(None))
        .await
        .map_err(|_| "file_manager_unavailable".to_string())?
}

#[tauri::command]
pub async fn set_windows_file_manager<R: Runtime>(
    window: WebviewWindow<R>,
    enabled: bool,
) -> Result<FileManagerStatus, String> {
    require_main_window(&window)?;
    tauri::async_runtime::spawn_blocking(move || integration(Some(enabled)))
        .await
        .map_err(|_| "file_manager_unavailable".to_string())?
}

fn integration(change: Option<bool>) -> Result<FileManagerStatus, String> {
    #[cfg(windows)]
    if !cfg!(feature = "native-qa") {
        // Keep reads and writes ordered across the entire transaction and
        // association-change notification, without blocking the UI thread.
        static SERIAL: Mutex<()> = Mutex::new(());
        let _guard = SERIAL
            .lock()
            .map_err(|_| "file_manager_unavailable".to_string())?;
        return registry::integration(change).map_err(|_| "file_manager_unavailable".to_string());
    }
    let _ = change;
    Ok(FileManagerStatus::Unavailable)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        std::iter::once("fylura.exe")
            .chain(values.iter().copied())
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn cold_and_resident_requests_are_one_shot() {
        let inbox = FolderInbox::new(&args(&[OPEN_FOLDER, r"D:\."]));
        assert_eq!(inbox.take().unwrap().path.as_deref(), Some("D:\\"));
        assert!(!inbox.pending());
        assert!(inbox.receive(&args(&[OPEN_FILES])));
        assert_eq!(inbox.take().unwrap().path, None);
        assert!(inbox.take().is_none());
        let launch = args(&[OPEN_FOLDER, r"F:\项目 & (设计)\A.B."]);
        assert!(inbox.receive(&launch));
        assert!(!inbox.receive(&args(&["--background"])));
        assert_eq!(
            inbox.take().unwrap().path.as_deref(),
            Some(r"F:\项目 & (设计)\A.B")
        );
        let action = crate::app_control::classify_second_instance(&launch);
        assert_eq!(
            action.action,
            crate::app_control::SecondInstanceAction::ActivateMain
        );
        assert!(!format!("{:?}", action.diagnostic).contains("设计"));
    }

    #[test]
    fn background_remains_silent_unless_an_interactive_request_arrives() {
        let inbox = FolderInbox::new(&args(&["--background"]));
        assert!(!inbox.pending());
        assert!(!inbox.receive(&args(&[OPEN_FOLDER, "relative."])));
        assert!(!inbox.pending());
        assert!(inbox.receive(&args(&[OPEN_FILES])));
        assert!(inbox.pending());
        assert!(inbox.receive(&args(&[OPEN_FOLDER, r"D:\Work."])));
        assert_eq!(inbox.take().unwrap().path, None);
        assert_eq!(inbox.take().unwrap().path.as_deref(), Some(r"D:\Work"));
        assert!(!inbox.pending());
    }

    #[test]
    fn reject_non_local_or_ambiguous_arguments() {
        for path in [
            r"\\server\share.",
            r"\\?\C:\.",
            "A:.",
            "C:/.",
            "file:.",
            "C:\\",
            r"C:\a:stream.",
            r"C:\..\.",
            "C:\\a\".",
            "D:\\x|.",
        ] {
            assert!(
                parse_launch(&args(&[OPEN_FOLDER, path])).is_none(),
                "{path}"
            );
        }
        for invalid in [
            args(&["--background", OPEN_FILES]),
            args(&[OPEN_FOLDER, r"D:\.", "extra"]),
            args(&[r"C:\."]),
            args(&[OPEN_FILES, "extra"]),
        ] {
            assert!(parse_launch(&invalid).is_none());
        }
    }
}
