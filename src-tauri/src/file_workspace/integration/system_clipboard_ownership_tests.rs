//! Exercise the real Transfer registry without opening the user's clipboard.
use super::*;
use crate::{db::Database, platform::macos::quick_look::MacThumbnailService};
use std::{fs, path::PathBuf};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(".tmp-tests")
            .join(format!("clipboard-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("file.txt"), b"original").unwrap();
        Self(root)
    }

    fn runtime(&self) -> FileWorkspaceRuntime {
        FileWorkspaceRuntime::new(
            Database::open(self.0.join("fixture.sqlite3")).unwrap(),
            MacThumbnailService::new(self.0.join("legacy-cache")),
            self.0.join("cache"),
        )
        .unwrap()
    }

    fn capture(&self, runtime: &FileWorkspaceRuntime) -> TransferTicket {
        runtime
            .capture_transfer(CaptureRequest {
                refs: Vec::new(),
                selection: None,
                release_ids: Vec::new(),
                external_paths: vec![self.0.join("file.txt").to_string_lossy().into_owned()],
            })
            .unwrap()
            .remove(0)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn publish(
    runtime: &FileWorkspaceRuntime,
    ticket: &TransferTicket,
    revision: u64,
    move_files: bool,
) {
    runtime
        .system_clipboard_with(
            SystemClipboardRequest::Write {
                ticket_ids: vec![ticket.id.clone()],
                move_files,
            },
            || unreachable!(),
            |files| {
                assert_eq!(files.paths.as_slice(), std::slice::from_ref(&ticket.path));
                assert_eq!(files.move_files, move_files);
                Ok(NonZeroU64::new(revision).unwrap())
            },
        )
        .unwrap();
}

fn paste(
    runtime: &FileWorkspaceRuntime,
    ticket: &TransferTicket,
    revision: u64,
    move_files: bool,
) -> Result<SystemClipboardTransfer, String> {
    runtime.system_clipboard_with(
        SystemClipboardRequest::Read {
            ticket_ids: vec![ticket.id.clone()],
        },
        || {
            Ok((
                ClipboardFiles {
                    paths: vec![ticket.path.clone()],
                    move_files,
                },
                NonZeroU64::new(revision),
                None,
            ))
        },
        |_| unreachable!(),
    )
}

#[test]
fn clipboard_same_path_external_copy_recaptures_after_cut_and_replacement() {
    let f = Fixture::new();
    let runtime = f.runtime();
    let original = f.capture(&runtime);
    publish(&runtime, &original, 41, true);
    let owned = paste(&runtime, &original, 41, true).unwrap();
    assert!(owned.owned);
    assert_eq!(owned.action, TransferAction::Move);
    assert_eq!(owned.tickets[0].id, original.id);

    fs::rename(f.0.join("file.txt"), f.0.join("old.txt")).unwrap();
    fs::write(f.0.join("file.txt"), b"new file").unwrap();
    assert_eq!(
        paste(&runtime, &original, 41, true).err().as_deref(),
        Some("transfer_source_changed")
    );
    let external = paste(&runtime, &original, 42, false).unwrap();
    assert!(!external.owned);
    assert_eq!(external.action, TransferAction::Copy);
    assert_ne!(external.tickets[0].id, original.id);
    assert_eq!(
        runtime
            .clipboard_transfer_paths(std::slice::from_ref(&external.tickets[0].id))
            .unwrap(),
        [original.path]
    );
}

#[test]
fn clipboard_same_action_requires_published_tickets_and_current_generation() {
    let f = Fixture::new();
    let runtime = f.runtime();
    let original = f.capture(&runtime);
    let other = f.capture(&runtime);
    assert!(!paste(&runtime, &original, 51, false).unwrap().owned);
    publish(&runtime, &original, 51, false);
    assert!(paste(&runtime, &other, 51, false).is_err());
    assert!(paste(&runtime, &original, 51, true).is_err());
    for _ in 0..2 {
        assert!(paste(&runtime, &original, 51, false).unwrap().owned);
    }
    for revision in [52, 0] {
        publish(&runtime, &original, 51, false);
        let external = paste(&runtime, &original, revision, false).unwrap();
        assert!(!external.owned);
        assert_ne!(external.tickets[0].id, original.id);
        assert!(!paste(&runtime, &original, 51, false).unwrap().owned);
    }
}

#[test]
fn clipboard_external_move_respects_only_standard_platform_signal() {
    let f = Fixture::new();
    let runtime = f.runtime();
    let ticket = f.capture(&runtime);
    publish(&runtime, &ticket, 61, true);
    let external = paste(&runtime, &ticket, 62, true).unwrap();
    assert!(!external.owned);
    assert_ne!(external.tickets[0].id, ticket.id);
    #[cfg(windows)]
    assert_eq!(external.action, TransferAction::Move);
    #[cfg(not(windows))]
    assert_eq!(external.action, TransferAction::Copy);
}

#[test]
fn clipboard_failed_write_does_not_rebind_or_revive_expired_cut() {
    let f = Fixture::new();
    let runtime = f.runtime();
    let ticket = f.capture(&runtime);
    let second = f.capture(&runtime);
    publish(&runtime, &ticket, 71, true);
    let failed = runtime.system_clipboard_with(
        SystemClipboardRequest::Write {
            ticket_ids: vec![second.id],
            move_files: false,
        },
        || unreachable!(),
        |_| Err("workspace_clipboard_busy".into()),
    );
    assert_eq!(failed.err().as_deref(), Some("workspace_clipboard_busy"));
    assert!(paste(&runtime, &ticket, 71, true).unwrap().owned);
    runtime
        .capture_transfer(CaptureRequest {
            refs: Vec::new(),
            selection: None,
            release_ids: vec![ticket.id.clone()],
            external_paths: Vec::new(),
        })
        .unwrap();
    assert_eq!(
        paste(&runtime, &ticket, 71, true).err().as_deref(),
        Some("transfer_source_changed")
    );
    assert!(!paste(&runtime, &ticket, 72, false).unwrap().owned);
}

#[cfg(windows)]
#[test]
fn external_cut_stays_bound_to_one_ticket_until_the_native_generation_changes() {
    let f = Fixture::new();
    let runtime = f.runtime();
    let path = f.0.join("file.txt");
    let read_cut = |generation| {
        runtime.system_clipboard_with(
            SystemClipboardRequest::Read { ticket_ids: vec![] },
            || {
                Ok((
                    ClipboardFiles {
                        paths: vec![path.to_string_lossy().into_owned()],
                        move_files: true,
                    },
                    None,
                    Some(ExternalCut {
                        revision: NonZeroU64::new(generation).unwrap(),
                        publisher: 42,
                        reader: 43,
                    }),
                ))
            },
            |_| unreachable!(),
        )
    };
    let first = read_cut(77).unwrap();
    assert!(!first.owned);
    assert_eq!(first.action, TransferAction::Move);
    let again = read_cut(77).unwrap();
    assert_eq!(first.tickets[0].id, again.tickets[0].id);
    let release = |ticket: &TransferTicket| {
        runtime
            .capture_transfer(CaptureRequest {
                refs: vec![],
                selection: None,
                release_ids: vec![ticket.id.clone()],
                external_paths: vec![],
            })
            .unwrap();
    };
    release(&first.tickets[0]);
    let retried = read_cut(77).unwrap();
    assert_ne!(first.tickets[0].id, retried.tickets[0].id);
    release(&retried.tickets[0]);
    fs::rename(&path, f.0.join("previous")).unwrap();
    fs::write(&path, b"replacement").unwrap();
    assert_eq!(
        read_cut(77).err().as_deref(),
        Some("transfer_source_changed")
    );
    let fresh = read_cut(78).unwrap();
    assert_ne!(first.tickets[0].id, fresh.tickets[0].id);
}
