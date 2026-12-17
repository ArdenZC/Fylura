//! Explicit user clipboard intent. OS paths are re-admitted through Transfer;
//! exporting accepts only existing identity-bound tickets, never renderer paths.
use super::FileWorkspaceRuntime;
use crate::file_ops::manual_transfer::{CaptureRequest, TransferAction, TransferTicket};
use serde::{Deserialize, Serialize};
#[cfg(target_os = "macos")]
use std::path::PathBuf;

const MAX_PATHS: usize = crate::file_ops::manual_transfer::LIMIT;
const MAX_PATH_LENGTH: usize = 4096;

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SystemClipboardRequest {
    Read {
        #[serde(default)]
        ticket_ids: Vec<String>,
    },
    Write {
        ticket_ids: Vec<String>,
        move_files: bool,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemClipboardTransfer {
    tickets: Vec<TransferTicket>,
    action: TransferAction,
    owned: bool,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ClipboardFiles {
    paths: Vec<String>,
    move_files: bool,
}

#[cfg(target_os = "macos")]
fn file_url_to_path(value: &str) -> Result<PathBuf, &'static str> {
    url::Url::parse(value)
        .map_err(|_| "workspace_clipboard_invalid_files")?
        .to_file_path()
        .map_err(|_| "workspace_clipboard_invalid_files")
}

impl ClipboardFiles {
    fn validate(&self) -> Result<(), String> {
        if self.paths.len() > MAX_PATHS
            || self.paths.iter().any(|path| {
                path.is_empty()
                    || path.len() > MAX_PATH_LENGTH
                    || path.contains('\0')
                    || !std::path::Path::new(path).is_absolute()
            })
        {
            return Err("workspace_clipboard_invalid_files".into());
        }
        Ok(())
    }
}

impl FileWorkspaceRuntime {
    pub(crate) fn system_clipboard(
        &self,
        request: SystemClipboardRequest,
        owner: Option<usize>,
    ) -> Result<SystemClipboardTransfer, String> {
        self.ensure_live()?;
        match request {
            SystemClipboardRequest::Read { ticket_ids } => {
                if ticket_ids.len() > MAX_PATHS {
                    return Err("workspace_clipboard_invalid_files".into());
                }
                let files = native::read(owner)?;
                files.validate()?;
                if let Some(tickets) = self.clipboard_owned_tickets(&ticket_ids, &files.paths)? {
                    return Ok(SystemClipboardTransfer {
                        tickets,
                        owned: true,
                        action: if files.move_files {
                            TransferAction::Move
                        } else {
                            TransferAction::Copy
                        },
                    });
                }
                if files.paths.len() > crate::file_ops::manual_transfer::EXTERNAL_PATH_LIMIT {
                    return Err("workspace_clipboard_external_limit".into());
                }
                let tickets = self.capture_transfer(CaptureRequest {
                    refs: Vec::new(),
                    selection: None,
                    release_ids: Vec::new(),
                    external_paths: files.paths,
                })?;
                Ok(SystemClipboardTransfer {
                    tickets,
                    owned: false,
                    action: if files.move_files {
                        TransferAction::Move
                    } else {
                        TransferAction::Copy
                    },
                })
            }
            SystemClipboardRequest::Write {
                ticket_ids,
                move_files,
            } => {
                if ticket_ids.is_empty() || ticket_ids.len() > MAX_PATHS {
                    return Err("workspace_clipboard_invalid_files".into());
                }
                let files = ClipboardFiles {
                    paths: self.clipboard_transfer_paths(&ticket_ids)?,
                    move_files,
                };
                files.validate()?;
                native::write(&files, owner)?;
                Ok(SystemClipboardTransfer {
                    tickets: Vec::new(),
                    owned: false,
                    action: if move_files {
                        TransferAction::Move
                    } else {
                        TransferAction::Copy
                    },
                })
            }
        }
    }
}

// Native adapters handle standard OS file formats without reading file content.
#[cfg(target_os = "windows")]
#[path = "system_clipboard_windows.rs"]
mod native;

#[cfg(target_os = "macos")]
#[path = "system_clipboard_macos.rs"]
mod native;

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod native {
    use super::ClipboardFiles;
    pub(super) fn read(_owner: Option<usize>) -> Result<ClipboardFiles, String> {
        Err("workspace_clipboard_platform_unsupported".into())
    }
    pub(super) fn write(_: &ClipboardFiles, _owner: Option<usize>) -> Result<(), String> {
        Err("workspace_clipboard_platform_unsupported".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clipboard_request_cannot_export_renderer_paths() {
        assert!(serde_json::from_value::<SystemClipboardRequest>(serde_json::json!({"kind":"write","ticketIds":[],"moveFiles":false,"paths":["/tmp/forbidden"]})).is_err());
    }
    #[test]
    fn validates_bounded_absolute_file_lists() {
        assert!(ClipboardFiles {
            paths: vec!["relative".into()],
            move_files: false
        }
        .validate()
        .is_err());
        assert!(ClipboardFiles {
            paths: vec!["x".repeat(4097)],
            move_files: false
        }
        .validate()
        .is_err());
        assert!(ClipboardFiles {
            paths: vec![std::env::temp_dir().to_string_lossy().into_owned(); 1001],
            move_files: false
        }
        .validate()
        .is_err());
        assert!(ClipboardFiles {
            paths: vec![std::env::temp_dir().to_string_lossy().into_owned()],
            move_files: false
        }
        .validate()
        .is_ok());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn file_url_conversion_preserves_nested_space_and_percent_names() {
        let root = std::env::temp_dir().join(format!(
            "fylura-finder-paste-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let nested = root.join("nested folder");
        std::fs::create_dir_all(&nested).expect("create nested URL fixture");
        let ordinary = root.join("ordinary.txt");
        std::fs::write(&ordinary, b"ordinary file URL fixture").expect("write ordinary fixture");
        let ordinary_url = url::Url::from_file_path(&ordinary).expect("build ordinary file URL");
        assert_eq!(
            file_url_to_path(ordinary_url.as_str()),
            Ok(ordinary.clone())
        );
        assert!(crate::file_ops::file_namespace_fingerprint(&ordinary).is_ok());

        let file = nested.join("ordinary % value.txt");
        std::fs::write(&file, b"finder url fixture").expect("write URL fixture");
        let finder_style_url = url::Url::from_file_path(&file).expect("build Finder file URL");
        assert!(finder_style_url.as_str().contains("%20"));
        assert!(finder_style_url.as_str().contains("%25"));

        assert_eq!(
            file_url_to_path(finder_style_url.as_str()),
            Ok(file.clone())
        );
        let converted = file_url_to_path(finder_style_url.as_str()).expect("convert Finder URL");
        assert!(crate::file_ops::file_namespace_fingerprint(&converted).is_ok());
        assert!(file_url_to_path("https://example.test/file.txt").is_err());

        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn physical_identity_rejects_a_file_in_a_parent_component() {
        let root = std::env::temp_dir().join(format!(
            "fylura-finder-paste-parent-type-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).expect("create parent type fixture");
        let file_parent = root.join("parent-is-a-file");
        std::fs::write(&file_parent, b"not a directory").expect("write parent file");
        let candidate = file_parent.join("child.txt");
        let result = crate::fs_safety::capture_source_object_identity(&candidate);
        assert!(matches!(
            result,
            Err(crate::fs_safety::PhysicalIdentityError::Io(error))
                if error.raw_os_error() == Some(libc::ENOTDIR)
        ));
        let _ = std::fs::remove_dir_all(root);
    }
}
