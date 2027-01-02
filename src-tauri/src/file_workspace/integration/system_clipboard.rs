//! Explicit user clipboard intent. OS paths are re-admitted through Transfer;
//! exporting accepts only existing identity-bound tickets, never renderer paths.
use super::FileWorkspaceRuntime;
use crate::file_ops::manual_transfer::{CaptureRequest, TransferAction, TransferTicket};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU64;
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

// One successful publication per Main runtime. Never accept a generation or
// ticket binding supplied by the renderer or recovered from the clipboard.
pub(super) struct ClipboardWrite {
    revision: NonZeroU64,
    ticket_ids: Vec<String>,
    move_files: bool,
    #[cfg(windows)]
    external: Option<(ExternalCut, Vec<crate::file_ops::manual_transfer::Source>)>,
}

#[cfg(windows)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct ExternalCut {
    revision: NonZeroU64,
    publisher: usize,
    reader: usize,
}
#[cfg(not(windows))]
type ExternalCut = ();

type ClipboardSnapshot = (ClipboardFiles, Option<NonZeroU64>, Option<ExternalCut>);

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
    // Only a complete, journaled move of this exact cut can consume its
    // native selection. Never repeat a move if the clipboard is busy.
    #[cfg(windows)]
    pub(crate) fn finish_external_cut(
        &self,
        ids: &[String],
        logs: &[crate::file_ops::OperationLogDto],
    ) {
        let Ok(mut current) = self.inner.clipboard_write.lock() else {
            return;
        };
        let Some(record) = current.as_ref().filter(|p| p.ticket_ids == ids) else {
            return;
        };
        let Some((stamp, paths)) = &record.external else {
            return;
        };
        if paths.len() == logs.len()
            && !paths.is_empty()
            && logs
                .iter()
                .all(|log| log.status == "success" && log.operation_type == "move")
            && paths.iter().all(|path| {
                logs.iter()
                    .any(|log| log.path_before == path.clipboard_path())
            })
            && native::consume_if_current(*stamp)
        {
            *current = None;
        }
    }

    pub(crate) fn system_clipboard(
        &self,
        request: SystemClipboardRequest,
        owner: Option<usize>,
    ) -> Result<SystemClipboardTransfer, String> {
        self.system_clipboard_with(
            request,
            || native::read(owner),
            |files| native::write(files, owner),
        )
    }

    fn system_clipboard_with(
        &self,
        request: SystemClipboardRequest,
        read: impl FnOnce() -> Result<ClipboardSnapshot, String>,
        write: impl FnOnce(&ClipboardFiles) -> Result<NonZeroU64, String>,
    ) -> Result<SystemClipboardTransfer, String> {
        self.ensure_live()?;
        match request {
            SystemClipboardRequest::Read { ticket_ids } => {
                if ticket_ids.len() > MAX_PATHS {
                    return Err("workspace_clipboard_invalid_files".into());
                }
                // Serialize just the native handoff and generation check. No
                // clipboard lock spans filesystem or Transfer registry work.
                let mut last = self
                    .inner
                    .clipboard_write
                    .lock()
                    .map_err(|_| "workspace_clipboard_unavailable")?;
                let (files, revision, external) = read()?;
                files.validate()?;
                #[cfg(not(windows))]
                let _ = external;
                #[cfg(windows)]
                if let Some(stamp) = external {
                    if files.paths.len() > crate::file_ops::manual_transfer::EXTERNAL_PATH_LIMIT {
                        return Err("workspace_clipboard_external_limit".into());
                    }
                    // This lock covers generation lookup and registration together.
                    // No native clipboard handle is held during filesystem work.
                    let previous = last.as_ref().filter(|record| {
                        record.external.as_ref().is_some_and(|(s, _)| *s == stamp)
                    });
                    if let Some(previous) = previous {
                        if let Some(tickets) =
                            self.clipboard_owned_tickets(&previous.ticket_ids, &files.paths)?
                        {
                            return Ok(SystemClipboardTransfer {
                                tickets,
                                owned: false,
                                action: TransferAction::Move,
                            });
                        }
                    }
                    let release = last
                        .as_ref()
                        .filter(|record| record.external.is_some())
                        .map(|record| record.ticket_ids.clone())
                        .unwrap_or_default();
                    let proof = previous
                        .and_then(|record| record.external.as_ref())
                        .map(|(_, proof)| proof.as_slice());
                    let (tickets, sources) =
                        self.capture_external_cut(files.paths, proof, release)?;
                    *last = Some(ClipboardWrite {
                        revision: stamp.revision,
                        ticket_ids: tickets.iter().map(|ticket| ticket.id.clone()).collect(),
                        move_files: true,
                        external: Some((stamp, sources)),
                    });
                    return Ok(SystemClipboardTransfer {
                        tickets,
                        owned: false,
                        action: TransferAction::Move,
                    });
                }
                let owned = match last.as_ref() {
                    Some(published) if Some(published.revision) == revision => {
                        #[cfg(windows)]
                        if published.external.is_some() {
                            return Err("transfer_source_changed".into());
                        }
                        if published.ticket_ids != ticket_ids
                            || published.move_files != files.move_files
                        {
                            return Err("transfer_source_changed".into());
                        }
                        true
                    }
                    _ => {
                        *last = None;
                        false
                    }
                };
                drop(last);
                if owned {
                    // Never recapture a replacement using an unchanged cut
                    // after its original tickets have expired or been used.
                    let tickets = self
                        .clipboard_owned_tickets(&ticket_ids, &files.paths)?
                        .ok_or("transfer_source_changed")?;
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
                    // Only Windows has a standard external move signal.
                    // Fylura's private macOS cut metadata may have been replayed.
                    action: if files.move_files && cfg!(target_os = "windows") {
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
                let mut last = self
                    .inner
                    .clipboard_write
                    .lock()
                    .map_err(|_| "workspace_clipboard_unavailable")?;
                let revision = write(&files)?;
                *last = Some(ClipboardWrite {
                    revision,
                    ticket_ids,
                    move_files,
                    #[cfg(windows)]
                    external: None,
                });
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
    use super::{ClipboardFiles, ClipboardSnapshot, NonZeroU64};
    pub(super) fn read(_owner: Option<usize>) -> Result<ClipboardSnapshot, String> {
        Err("workspace_clipboard_platform_unsupported".into())
    }
    pub(super) fn write(_: &ClipboardFiles, _owner: Option<usize>) -> Result<NonZeroU64, String> {
        Err("workspace_clipboard_platform_unsupported".into())
    }
}

#[cfg(test)]
#[path = "system_clipboard_ownership_tests.rs"]
mod ownership_tests;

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
