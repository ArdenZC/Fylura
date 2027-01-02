use super::manual_rename_tests::Fixture;
use super::manual_transfer::*;
use super::*;
use crate::file_workspace::integration::types::BrowseEntryKindDto;
use crate::file_workspace::integration::{
    types::{BrowseOpenRequest, BrowseSessionRequest, BrowseStartEnumerationRequest},
    FileWorkspaceRuntime,
};
use crate::file_workspace::{EntryRef, WorkspacePlatform};
use crate::platform::macos::quick_look::MacThumbnailService;

pub(super) fn runtime(f: &Fixture) -> FileWorkspaceRuntime {
    FileWorkspaceRuntime::new(
        f.db.clone(),
        MacThumbnailService::new(f.root.join("legacy-cache")),
        f.root.join("thumbnail-cache"),
    )
    .unwrap()
}
pub(super) fn capture(runtime: &FileWorkspaceRuntime, f: &Fixture) -> Vec<TransferTicket> {
    runtime
        .capture_transfer(CaptureRequest {
            refs: vec![EntryRef::Managed {
                file_id: f.id.clone(),
            }],
            selection: None,
            release_ids: vec![],
            external_paths: vec![],
        })
        .unwrap()
}
fn preview(
    runtime: &FileWorkspaceRuntime,
    ids: Vec<String>,
    target: &Path,
    action: TransferAction,
    both: Vec<String>,
    skip: Vec<String>,
) -> TransferPreview {
    preview_with_overwrite(runtime, ids, target, action, both, skip, vec![])
}
fn preview_with_overwrite(
    runtime: &FileWorkspaceRuntime,
    ids: Vec<String>,
    target: &Path,
    action: TransferAction,
    both: Vec<String>,
    skip: Vec<String>,
    overwrite: Vec<String>,
) -> TransferPreview {
    runtime
        .preview_transfer(TransferPreviewRequest {
            destination_browse: None,
            ticket_ids: ids,
            action,
            destination_directory: normalize_path(target),
            destination_entry: None,
            new_name: None,
            new_names: Default::default(),
            keep_both: both,
            overwrite,
            skip,
        })
        .unwrap()
}
#[test]
fn u1_batch_collects_managed_and_disposed_browse_sources_then_copies_with_journal() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    fs::create_dir(f.root.join("other")).unwrap();
    fs::write(f.root.join("other/second.txt"), b"second bytes").unwrap();
    let browse = runtime
        .open_browse(BrowseOpenRequest {
            platform: if cfg!(windows) {
                WorkspacePlatform::Windows
            } else {
                WorkspacePlatform::Macos
            },
            routing_hint: normalize_path(&f.root.join("other")),
            display_hint: None,
            global_entry_id: None,
        })
        .unwrap();
    let page = runtime
        .start_enumeration(BrowseStartEnumerationRequest {
            session_id: browse.session_id.clone(),
            request_id: "capture".into(),
            path_ref: browse.root_path_ref,
            page_size: 32,
            query: Default::default(),
        })
        .unwrap();
    let reference = match page.entries[0].entry_ref.clone() {
        crate::file_workspace::BrowseEntryRef::Ephemeral {
            browse_session_id,
            entry_id,
        } => EntryRef::Ephemeral {
            browse_session_id,
            entry_id,
        },
    };
    let mut tickets = capture(&runtime, &f);
    tickets.extend(
        runtime
            .capture_transfer(CaptureRequest {
                refs: vec![reference],
                selection: None,
                release_ids: vec![],
                external_paths: vec![],
            })
            .unwrap(),
    );
    runtime
        .dispose_browse(BrowseSessionRequest {
            session_id: browse.session_id,
        })
        .unwrap();
    let target = f.root.join("target");
    fs::create_dir(&target).unwrap();
    let plan = preview(
        &runtime,
        tickets.iter().map(|t| t.id.clone()).collect(),
        &target,
        TransferAction::Copy,
        tickets.iter().map(|ticket| ticket.id.clone()).collect(),
        vec![],
    );
    assert!(plan.rows.iter().all(|r| r.error.is_none()));
    let request = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id.clone(),
            confirmed: true,
        })
        .unwrap();
    assert!(runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true
        })
        .is_err());
    let result = execute_moves_with_persistence(&f.db, request).unwrap();
    assert_eq!(result.logs.len(), 2);
    assert!(result
        .logs
        .iter()
        .all(|l| l.status == "success" && l.can_restore && l.can_undo));
    assert_eq!(
        fs::read(target.join("original.txt")).unwrap(),
        b"owned fixture"
    );
    assert_eq!(
        fs::read(target.join("second.txt")).unwrap(),
        b"second bytes"
    );
    assert_eq!(fs::read(&f.source).unwrap(), b"owned fixture");
    assert_eq!(f.db.get_operation_logs(Some(10)).unwrap().len(), 2);
    runtime.dispose();
}

#[test]
fn file_management_duplicate_copies_in_place_and_preserves_source() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let ticket = capture(&runtime, &f).remove(0);
    let source_directory = f.source.parent().unwrap().to_path_buf();
    let plan = preview(
        &runtime,
        vec![ticket.id.clone()],
        &source_directory,
        TransferAction::Duplicate,
        vec![ticket.id],
        vec![],
    );
    let row = &plan.rows[0];
    let operation = row.preview.as_ref().unwrap();
    assert_eq!(operation.operation_type, "duplicate");
    assert_eq!(operation.new_name, "original (2).txt");

    let request = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap();
    let result = execute_moves_with_persistence(&f.db, request).unwrap();

    assert_eq!(result.logs.len(), 1);
    assert_eq!(result.logs[0].operation_type, "duplicate");
    assert_eq!(result.logs[0].status, "success");
    assert!(result.logs[0].can_restore && result.logs[0].can_undo);
    assert_eq!(fs::read(&f.source).unwrap(), b"owned fixture");
    assert_eq!(
        fs::read(source_directory.join("original (2).txt")).unwrap(),
        b"owned fixture"
    );
    assert_eq!(f.db.get_operation_logs(Some(10)).unwrap().len(), 1);
    runtime.dispose();
}

#[test]
fn native_drag_out_paths_require_live_identity_bound_tickets() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let ticket = capture(&runtime, &f).remove(0);
    assert_eq!(
        runtime
            .native_drag_out_paths(std::slice::from_ref(&ticket.id))
            .unwrap(),
        vec![f.source.canonicalize().unwrap()]
    );
    let moved = f.source.with_file_name("moved-outside.txt");
    fs::rename(&f.source, &moved).unwrap();
    fs::write(&f.source, b"replacement bytes").unwrap();
    assert_eq!(
        runtime.native_drag_out_paths(&[ticket.id]),
        Err("transfer_source_changed".into())
    );
    assert_eq!(fs::read(&f.source).unwrap(), b"replacement bytes");
    assert_eq!(fs::read(&moved).unwrap(), b"owned fixture");
    runtime.dispose();
}

#[test]
fn u1_conflict_keep_both_skip_and_cancel_do_not_overwrite() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let tickets = capture(&runtime, &f);
    let id = tickets[0].id.clone();
    let target = f.root.join("target");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("original.txt"), b"existing destination").unwrap();
    let conflict = preview(
        &runtime,
        vec![id.clone()],
        &target,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    assert_eq!(
        conflict.rows[0].error.as_deref(),
        Some("transfer_target_exists")
    );
    assert!(runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: conflict.id,
            confirmed: true
        })
        .is_err());
    let skipped = preview(
        &runtime,
        vec![id.clone()],
        &target,
        TransferAction::Copy,
        vec![],
        vec![id.clone()],
    );
    assert!(skipped.rows[0].skipped);
    assert!(skipped.rows[0].error.is_none());
    assert!(skipped.rows[0].preview.is_none());
    assert!(runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: skipped.id,
            confirmed: true,
        })
        .is_err());
    assert_eq!(
        fs::read(target.join("original.txt")).unwrap(),
        b"existing destination"
    );
    let both = preview(
        &runtime,
        vec![id.clone()],
        &target,
        TransferAction::Copy,
        vec![id],
        vec![],
    );
    assert_eq!(
        both.rows[0].preview.as_ref().unwrap().new_name,
        "original (2).txt"
    );
    let request = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: both.id,
            confirmed: true,
        })
        .unwrap();
    let result = execute_moves_with_persistence_with_progress(
        &f.db,
        request,
        Arc::new(AtomicBool::new(true)),
        &NoopOperationProgressEmitter,
    )
    .unwrap();
    assert!(result.logs.iter().all(|l| l.status != "success"));
    assert_eq!(
        fs::read(target.join("original.txt")).unwrap(),
        b"existing destination"
    );
    assert!(!target.join("original (2).txt").exists());
    assert!(f.source.exists());
    runtime.dispose();
}

#[test]
fn fl42_explicit_overwrite_supports_copy_move_duplicate_and_restore() {
    for action in [
        TransferAction::Copy,
        TransferAction::Move,
        TransferAction::Duplicate,
    ] {
        let f = Fixture::new();
        let runtime = runtime(&f);
        let id = capture(&runtime, &f)[0].id.clone();
        let destination = f.root.join("overwrite-target");
        fs::create_dir(&destination).unwrap();
        let target = destination.join(f.source.file_name().unwrap());
        fs::write(&target, b"old destination bytes").unwrap();
        let plan = preview_with_overwrite(
            &runtime,
            vec![id.clone()],
            &destination,
            action,
            vec![],
            vec![],
            vec![id],
        );
        assert!(plan.rows[0].error.is_none(), "{:?}", plan.rows[0].error);
        let request = runtime
            .take_transfer(TransferExecuteRequest {
                preview_id: plan.id,
                confirmed: true,
            })
            .unwrap();
        let result = execute_moves_with_persistence(&f.db, request).unwrap();
        assert_eq!(result.logs.len(), 1);
        assert_eq!(result.logs[0].status, "success", "{:?}", result.logs[0]);
        assert!(result.logs[0].can_restore, "{:?}", result.logs[0]);
        assert_eq!(fs::read(&target).unwrap(), b"owned fixture");
        assert_eq!(f.source.exists(), action != TransferAction::Move);
        if action != TransferAction::Move {
            assert_eq!(
                crate::path_identity::normalize_for_compare(Path::new(
                    &f.db.get_file_library_detail(&f.id).unwrap().path,
                )),
                crate::path_identity::normalize_for_compare(&f.source),
                "Copy and Duplicate must leave the indexed source at its original path"
            );
        }

        let app_data = f.root.join("app-data");
        fs::create_dir(&app_data).unwrap();
        let mut logs = result.logs;
        logs.reverse();
        let restored = restore_moves_with_persistence_with_app_data(
            &f.db,
            RestoreMovesRequest { logs },
            Arc::new(AtomicBool::new(false)),
            &NoopOperationProgressEmitter,
            Some(app_data),
        )
        .unwrap();
        assert_eq!(restored.restored, 1, "{:?}", restored.logs);
        assert_eq!(restored.logs[0].restore_status, "restored");
        assert_eq!(fs::read(&target).unwrap(), b"old destination bytes");
        assert_eq!(fs::read(&f.source).unwrap(), b"owned fixture");
        runtime.dispose();
    }
}

#[test]
fn fl42_directory_overwrite_merges_and_undo_restores_only_changed_entries() {
    for action in [TransferAction::Copy, TransferAction::Move] {
        let f = Fixture::new();
        let runtime = runtime(&f);
        let source = f.root.join("merge-source");
        fs::create_dir_all(source.join("nested")).unwrap();
        fs::write(source.join("same.txt"), b"incoming root").unwrap();
        fs::write(source.join("new.txt"), b"new root").unwrap();
        fs::write(source.join("nested/same.txt"), b"incoming nested").unwrap();
        let ticket = runtime
            .capture_transfer(CaptureRequest {
                refs: vec![],
                selection: None,
                release_ids: vec![],
                external_paths: vec![normalize_path(&source)],
            })
            .unwrap()
            .remove(0);
        let destination = f.root.join("merge-destination");
        let target_root = destination.join("merge-source");
        fs::create_dir_all(target_root.join("nested")).unwrap();
        fs::write(target_root.join("same.txt"), b"old root").unwrap();
        fs::write(target_root.join("extra.txt"), b"keep root extra").unwrap();
        fs::write(target_root.join("nested/same.txt"), b"old nested").unwrap();
        fs::write(target_root.join("nested/extra.txt"), b"keep nested extra").unwrap();

        let plan = preview_with_overwrite(
            &runtime,
            vec![ticket.id.clone()],
            &destination,
            action,
            vec![],
            vec![],
            vec![ticket.id],
        );
        assert!(plan.rows[0].error.is_none(), "{:?}", plan.rows[0].error);
        let request = runtime
            .take_transfer(TransferExecuteRequest {
                preview_id: plan.id,
                confirmed: true,
            })
            .unwrap();
        let app_data = f.root.join("app-data");
        fs::create_dir(&app_data).unwrap();
        let result = execute_moves_with_persistence_with_progress_and_app_data(
            &f.db,
            request,
            Arc::new(AtomicBool::new(false)),
            &NoopOperationProgressEmitter,
            Some(app_data.clone()),
            None,
        )
        .unwrap();
        assert!(!result.logs.is_empty());
        assert!(
            result.logs.iter().all(|log| log.status == "success"),
            "{:?}",
            result.logs
        );
        assert_eq!(
            fs::read(target_root.join("same.txt")).unwrap(),
            b"incoming root"
        );
        assert_eq!(fs::read(target_root.join("new.txt")).unwrap(), b"new root");
        assert_eq!(
            fs::read(target_root.join("extra.txt")).unwrap(),
            b"keep root extra"
        );
        assert_eq!(
            fs::read(target_root.join("nested/same.txt")).unwrap(),
            b"incoming nested"
        );
        assert_eq!(
            fs::read(target_root.join("nested/extra.txt")).unwrap(),
            b"keep nested extra"
        );
        assert_eq!(source.exists(), action == TransferAction::Copy);

        let mut logs = result.logs;
        logs.reverse();
        let restored = restore_moves_with_persistence_with_app_data(
            &f.db,
            RestoreMovesRequest { logs },
            Arc::new(AtomicBool::new(false)),
            &NoopOperationProgressEmitter,
            Some(app_data),
        )
        .unwrap();
        assert_eq!(
            restored.restored,
            restored.logs.len(),
            "{:?}",
            restored.logs
        );
        assert!(
            restored
                .logs
                .iter()
                .all(|log| log.restore_status == "restored"),
            "{:?}",
            restored.logs
        );
        assert_eq!(fs::read(target_root.join("same.txt")).unwrap(), b"old root");
        assert!(!target_root.join("new.txt").exists());
        assert_eq!(
            fs::read(target_root.join("extra.txt")).unwrap(),
            b"keep root extra"
        );
        assert_eq!(
            fs::read(target_root.join("nested/same.txt")).unwrap(),
            b"old nested"
        );
        assert_eq!(
            fs::read(target_root.join("nested/extra.txt")).unwrap(),
            b"keep nested extra"
        );
        assert!(source.join("same.txt").exists());
        assert!(source.join("nested/same.txt").exists());
        runtime.dispose();
    }
}

#[test]
fn fl42_overwrite_rejects_type_mismatch_and_target_identity_changes() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let id = capture(&runtime, &f)[0].id.clone();
    let destination = f.root.join("mismatch-destination");
    fs::create_dir(&destination).unwrap();
    let target = destination.join(f.source.file_name().unwrap());
    fs::create_dir(&target).unwrap();
    let mismatch = preview_with_overwrite(
        &runtime,
        vec![id.clone()],
        &destination,
        TransferAction::Copy,
        vec![],
        vec![],
        vec![id.clone()],
    );
    assert_eq!(
        mismatch.rows[0].error.as_deref(),
        Some("transfer_conflict_type_mismatch")
    );
    assert!(f.source.exists());
    fs::remove_dir(&target).unwrap();
    fs::write(&target, b"original destination").unwrap();

    let stale = preview_with_overwrite(
        &runtime,
        vec![id.clone()],
        &destination,
        TransferAction::Copy,
        vec![],
        vec![],
        vec![id],
    );
    fs::remove_file(&target).unwrap();
    fs::write(&target, b"replacement after choice").unwrap();
    assert!(runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: stale.id,
            confirmed: true,
        })
        .is_err());
    assert_eq!(fs::read(&target).unwrap(), b"replacement after choice");
    assert!(f.source.exists());
    runtime.dispose();
}

#[cfg(target_os = "macos")]
#[test]
fn fl42_move_directory_cleanup_preserves_private_retirement_and_trash_entries() {
    let f = Fixture::new();
    let source = f.root.join("empty-merge-source");
    fs::create_dir(&source).unwrap();
    assert!(source_directory_is_empty_after_move(&source).unwrap());

    let session = source
        .join(".zen-canvas-retirement")
        .join(uuid::Uuid::new_v4().to_string());
    fs::create_dir_all(&session).unwrap();
    assert!(source_directory_is_empty_after_move(&source).unwrap());

    let retained_claim = session.join(format!(".zen-canvas-claim-{}", uuid::Uuid::new_v4()));
    fs::write(&retained_claim, b"preserve claim").unwrap();
    assert!(source_directory_is_empty_after_move(&source).unwrap());

    let nested_trash = source.join(".zen-canvas-trash/operations/0123456789abcdef01234567/nested");
    fs::create_dir_all(&nested_trash).unwrap();
    fs::write(
        nested_trash.join("preserved.txt"),
        b"preserve nested undo data",
    )
    .unwrap();
    assert!(source_directory_is_empty_after_move(&source).unwrap());

    fs::remove_file(retained_claim).unwrap();
    let user_data = source.join("user.txt");
    fs::write(&user_data, b"preserve user data").unwrap();
    assert!(!source_directory_is_empty_after_move(&source).unwrap());
    fs::remove_file(user_data).unwrap();
    fs::write(
        source.join(".zen-canvas-trash/random.txt"),
        b"unknown private entry",
    )
    .unwrap();
    assert!(!source_directory_is_empty_after_move(&source).unwrap());
}

#[cfg(not(target_os = "macos"))]
#[test]
fn fl42_move_directory_cleanup_preserves_only_private_move_artifacts() {
    let f = Fixture::new();
    let source = f.root.join("claim-only-merge-source");
    fs::create_dir(&source).unwrap();
    let retained_claim = source.join(format!(".zen-canvas-claim-{}", uuid::Uuid::new_v4()));
    fs::write(&retained_claim, b"preserve claim").unwrap();
    assert!(source_directory_is_empty_after_move(&source).unwrap());

    let nested_trash = source.join(".zen-canvas-trash/operations/0123456789abcdef01234567/nested");
    fs::create_dir_all(&nested_trash).unwrap();
    fs::write(
        nested_trash.join("preserved.txt"),
        b"preserve nested undo data",
    )
    .unwrap();
    assert!(source_directory_is_empty_after_move(&source).unwrap());

    fs::remove_file(retained_claim).unwrap();
    let user_data = source.join("user.txt");
    fs::write(&user_data, b"preserve user data").unwrap();
    assert!(!source_directory_is_empty_after_move(&source).unwrap());
    fs::remove_file(user_data).unwrap();
    fs::write(
        source.join(".zen-canvas-trash/random.txt"),
        b"unknown private entry",
    )
    .unwrap();
    assert!(!source_directory_is_empty_after_move(&source).unwrap());
}

#[test]
fn fl42_copy_undo_refuses_to_remove_a_modified_destination() {
    for action in [TransferAction::Copy, TransferAction::Duplicate] {
        let f = Fixture::new();
        let runtime = runtime(&f);
        let id = capture(&runtime, &f)[0].id.clone();
        let destination = f.root.join("copy-undo-destination");
        fs::create_dir(&destination).unwrap();
        let plan = preview(&runtime, vec![id], &destination, action, vec![], vec![]);
        let result = execute_moves_with_persistence(
            &f.db,
            runtime
                .take_transfer(TransferExecuteRequest {
                    preview_id: plan.id,
                    confirmed: true,
                })
                .unwrap(),
        )
        .unwrap();
        assert_eq!(result.logs[0].status, "success");
        assert!(result.logs[0].can_restore);
        let copied_target = PathBuf::from(&result.logs[0].path_after);
        fs::write(&copied_target, b"modified by the user after copying").unwrap();

        let app_data = f.root.join("app-data");
        fs::create_dir(&app_data).unwrap();
        let restored = restore_moves_with_persistence_with_app_data(
            &f.db,
            RestoreMovesRequest { logs: result.logs },
            Arc::new(AtomicBool::new(false)),
            &NoopOperationProgressEmitter,
            Some(app_data),
        )
        .unwrap();
        assert_eq!(restored.restored, 0);
        assert_eq!(restored.logs[0].restore_status, "manual_review");
        assert_eq!(
            fs::read(&copied_target).unwrap(),
            b"modified by the user after copying"
        );
        assert_eq!(fs::read(&f.source).unwrap(), b"owned fixture");
        runtime.dispose();
    }
}

#[test]
fn copy_undo_restart_requires_the_complete_linked_trash_batch() {
    for missing_child in [true, false] {
        let action = TransferAction::Copy;
        let f = Fixture::new();
        let runtime = runtime(&f);
        let id = capture(&runtime, &f)[0].id.clone();
        let destination = f.root.join("copy-undo-destination");
        fs::create_dir(&destination).unwrap();
        let plan = preview(&runtime, vec![id], &destination, action, vec![], vec![]);
        let result = execute_moves_with_persistence(
            &f.db,
            runtime
                .take_transfer(TransferExecuteRequest {
                    preview_id: plan.id,
                    confirmed: true,
                })
                .unwrap(),
        )
        .unwrap();
        assert_eq!(result.logs[0].status, "success");
        assert!(result.logs[0].can_restore);
        let copied_target = PathBuf::from(&result.logs[0].path_after);
        assert_eq!(fs::read(&copied_target).unwrap(), b"owned fixture");
        assert_eq!(fs::read(&f.source).unwrap(), b"owned fixture");

        let app_data = f.root.join("app-data");
        fs::create_dir(&app_data).unwrap();
        let parent = result.logs[0].id.clone();
        set_operation_test_fault(Some(
            OperationTestFaultPoint::AfterRestoreTargetCommittedBeforeFinalPersist,
        ));
        let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = restore_moves_with_persistence_with_app_data(
                &f.db,
                RestoreMovesRequest { logs: result.logs },
                Arc::new(AtomicBool::new(false)),
                &NoopOperationProgressEmitter,
                Some(app_data),
            );
        }));
        set_operation_test_fault(None);
        assert!(interrupted.is_err());
        let pending =
            f.db.get_operation_logs(None)
                .unwrap()
                .into_iter()
                .find(|log| log.id == parent)
                .unwrap();
        let batch_id = copy_undo_batch_id(&pending).unwrap();
        let batch = f.db.get_operation_batch(&batch_id).unwrap().unwrap();
        verify_copy_undo_child(&pending, &batch).unwrap();
        if missing_child {
            f.db.journal_conn()
                .unwrap()
                .execute(
                    "UPDATE operation_batches SET is_complete=0 WHERE id=?1",
                    [&batch_id],
                )
                .unwrap();
        }
        assert_eq!(reconcile_pending_operation_journal(&f.db).unwrap(), 1);
        let restored =
            f.db.get_operation_logs(None)
                .unwrap()
                .into_iter()
                .find(|log| log.id == parent)
                .unwrap();
        assert_eq!(
            restored.restore_status,
            if missing_child {
                "manual_review"
            } else {
                "restored"
            }
        );
        assert!(Path::new(&batch.logs[0].path_after).exists());
        assert_eq!(fs::read(&f.source).unwrap(), b"owned fixture");
        runtime.dispose();
    }
}

#[test]
fn fl42_copy_and_duplicate_undo_removes_only_the_new_target() {
    for action in [TransferAction::Copy, TransferAction::Duplicate] {
        let f = Fixture::new();
        let runtime = runtime(&f);
        let id = capture(&runtime, &f)[0].id.clone();
        let destination = f.root.join("copy-undo-destination");
        fs::create_dir(&destination).unwrap();
        let plan = preview(&runtime, vec![id], &destination, action, vec![], vec![]);
        let result = execute_moves_with_persistence(
            &f.db,
            runtime
                .take_transfer(TransferExecuteRequest {
                    preview_id: plan.id,
                    confirmed: true,
                })
                .unwrap(),
        )
        .unwrap();
        assert_eq!(result.logs[0].status, "success");
        assert!(result.logs[0].can_restore);
        let copied_target = PathBuf::from(&result.logs[0].path_after);
        assert_eq!(fs::read(&copied_target).unwrap(), b"owned fixture");
        assert_eq!(fs::read(&f.source).unwrap(), b"owned fixture");

        let app_data = f.root.join("app-data");
        fs::create_dir(&app_data).unwrap();
        let restored = restore_moves_with_persistence_with_app_data(
            &f.db,
            RestoreMovesRequest { logs: result.logs },
            Arc::new(AtomicBool::new(false)),
            &NoopOperationProgressEmitter,
            Some(app_data),
        )
        .unwrap();
        assert_eq!(restored.restored, 1, "{:?}", restored.logs);
        assert_eq!(restored.logs[0].restore_status, "restored");
        assert!(!copied_target.exists());
        assert_eq!(fs::read(&f.source).unwrap(), b"owned fixture");
        runtime.dispose();
    }
}

#[test]
fn fl42_directory_copy_undo_uses_published_target_identity() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let source = f.root.join("directory-copy-source");
    fs::create_dir_all(source.join("nested")).unwrap();
    fs::write(source.join("root.txt"), b"root payload").unwrap();
    fs::write(source.join("nested/entry.txt"), b"nested payload").unwrap();
    let ticket = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&source)],
        })
        .unwrap()
        .remove(0);
    let destination = f.root.join("directory-copy-destination");
    fs::create_dir(&destination).unwrap();
    let plan = preview(
        &runtime,
        vec![ticket.id],
        &destination,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    let request = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap();
    let result = execute_moves_with_persistence(&f.db, request).unwrap();
    assert_eq!(result.logs[0].status, "success", "{:?}", result.logs[0]);
    assert!(result.logs[0].can_undo);
    let copied_target = PathBuf::from(&result.logs[0].path_after);
    let target_tree = directory_tree_snapshot(&copied_target).unwrap();
    let expected_tree = encode_directory_tree_journal_fingerprint(&target_tree).unwrap();
    assert_eq!(
        result.logs[0].target_full_hash.as_deref(),
        Some(expected_tree.as_str())
    );

    let restored =
        restore_moves_with_persistence(&f.db, RestoreMovesRequest { logs: result.logs }).unwrap();
    assert_eq!(restored.restored, 1, "{:?}", restored.logs);
    assert!(!copied_target.exists());
    assert!(source.join("root.txt").is_file());
    assert!(source.join("nested/entry.txt").is_file());
    runtime.dispose();
}

#[test]
fn fl42_directory_copy_undo_refuses_modified_descendant() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let source = f.root.join("directory-copy-source");
    fs::create_dir_all(source.join("nested")).unwrap();
    fs::write(source.join("nested/entry.txt"), b"original payload").unwrap();
    let ticket = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&source)],
        })
        .unwrap()
        .remove(0);
    let destination = f.root.join("directory-copy-destination");
    fs::create_dir(&destination).unwrap();
    let plan = preview(
        &runtime,
        vec![ticket.id],
        &destination,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    let result = execute_moves_with_persistence(
        &f.db,
        runtime
            .take_transfer(TransferExecuteRequest {
                preview_id: plan.id,
                confirmed: true,
            })
            .unwrap(),
    )
    .unwrap();
    assert_eq!(result.logs[0].status, "success");
    assert!(result.logs[0].can_undo);
    let copied_target = PathBuf::from(&result.logs[0].path_after);
    fs::write(
        copied_target.join("nested/entry.txt"),
        b"user edited payload",
    )
    .unwrap();

    let restored =
        restore_moves_with_persistence(&f.db, RestoreMovesRequest { logs: result.logs }).unwrap();
    assert_eq!(restored.restored, 0);
    assert_eq!(restored.logs[0].restore_status, "manual_review");
    assert_eq!(
        fs::read(copied_target.join("nested/entry.txt")).unwrap(),
        b"user edited payload"
    );
    assert_eq!(
        fs::read(source.join("nested/entry.txt")).unwrap(),
        b"original payload"
    );
    runtime.dispose();
}

#[test]
fn fl20_skip_still_revalidates_ticket_identity() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let id = capture(&runtime, &f)[0].id.clone();
    let target = f.root.join("target");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("original.txt"), b"existing destination").unwrap();
    fs::write(&f.source, b"source changed after capture").unwrap();

    let preview = preview(
        &runtime,
        vec![id.clone()],
        &target,
        TransferAction::Copy,
        vec![],
        vec![id],
    );

    assert!(!preview.rows[0].skipped);
    assert_eq!(
        preview.rows[0].error.as_deref(),
        Some("transfer_source_changed")
    );
    assert_eq!(
        fs::read(target.join("original.txt")).unwrap(),
        b"existing destination"
    );
    runtime.dispose();
}

#[test]
fn u1_cut_move_restore_preserves_identity_and_changed_source_or_destination_rejects() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let id = capture(&runtime, &f)[0].id.clone();
    let target = f.root.join("target");
    fs::create_dir(&target).unwrap();
    let plan = preview(
        &runtime,
        vec![id.clone()],
        &target,
        TransferAction::Move,
        vec![],
        vec![],
    );
    assert!(runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id.clone(),
            confirmed: false
        })
        .is_err());
    fs::rename(&target, f.root.join("retired-target")).unwrap();
    fs::create_dir(&target).unwrap();
    assert!(runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true
        })
        .is_err());
    let plan = preview(
        &runtime,
        vec![id.clone()],
        &target,
        TransferAction::Move,
        vec![],
        vec![],
    );
    let result = execute_moves_with_persistence(
        &f.db,
        runtime
            .take_transfer(TransferExecuteRequest {
                preview_id: plan.id,
                confirmed: true,
            })
            .unwrap(),
    )
    .unwrap();
    assert_eq!(result.logs[0].status, "success");
    assert!(!f.source.exists());
    let restored =
        restore_moves_with_persistence(&f.db, RestoreMovesRequest { logs: result.logs }).unwrap();
    assert_eq!(restored.logs[0].restore_status, "restored");
    assert_eq!(fs::read(&f.source).unwrap(), b"owned fixture");
    fs::rename(&f.source, f.root.join("retired-source")).unwrap();
    fs::write(&f.source, b"replacement").unwrap();
    let stale = preview(
        &runtime,
        vec![id],
        &target,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    assert_eq!(
        stale.rows[0].error.as_deref(),
        Some("transfer_source_changed")
    );
    runtime.dispose();
}

#[test]
fn u1_favorites_survive_runtime_recreation_and_unavailable_locations_are_hints_only() {
    use crate::file_workspace::integration::places::PlacesRequest;
    let f = Fixture::new();
    let runtime = runtime(&f);
    let folder = f.root.join("favorite");
    fs::create_dir(&folder).unwrap();
    let admitted = runtime
        .open_browse(BrowseOpenRequest {
            platform: if cfg!(windows) {
                WorkspacePlatform::Windows
            } else {
                WorkspacePlatform::Macos
            },
            routing_hint: normalize_path(&folder),
            display_hint: None,
            global_entry_id: None,
        })
        .unwrap();
    let saved = runtime
        .places(PlacesRequest {
            session_id: Some(admitted.session_id),
            path_ref: Some(admitted.root_path_ref),
            favorite: Some(true),
            remove_id: None,
        })
        .unwrap();
    assert!(saved[0].favorite && saved[0].current && !saved[0].unavailable);
    runtime.dispose();
    drop(runtime);
    fs::rename(&folder, f.root.join("retired-favorite")).unwrap();
    let next = FileWorkspaceRuntime::new(
        f.db.clone(),
        MacThumbnailService::new(f.root.join("legacy-next")),
        f.root.join("cache-next"),
    )
    .unwrap();
    let saved = next
        .places(PlacesRequest {
            session_id: None,
            path_ref: None,
            favorite: None,
            remove_id: None,
        })
        .unwrap();
    assert!(saved[0].favorite && saved[0].unavailable);
    assert!(next
        .open_browse(BrowseOpenRequest {
            platform: if cfg!(windows) {
                WorkspacePlatform::Windows
            } else {
                WorkspacePlatform::Macos
            },
            routing_hint: saved[0].routing_hint.clone(),
            display_hint: None,
            global_entry_id: None
        })
        .is_err());
    next.dispose();
}

#[test]
fn u1_partial_batch_cancellation_preserves_unprocessed_sources_and_durable_results() {
    struct CancelAtTen(Arc<AtomicBool>);
    impl OperationProgressEmitter for CancelAtTen {
        fn emit_progress(&self, payload: OperationProgressPayload) {
            if payload.processed >= 10 {
                self.0.store(true, Ordering::Relaxed);
            }
        }
    }
    let f = Fixture::new();
    let runtime = runtime(&f);
    for number in 0..10 {
        fs::write(
            f.source
                .parent()
                .unwrap()
                .join(format!("batch-{number}.txt")),
            b"batch owned bytes",
        )
        .unwrap();
    }
    let admitted = runtime
        .open_browse(BrowseOpenRequest {
            platform: if cfg!(windows) {
                WorkspacePlatform::Windows
            } else {
                WorkspacePlatform::Macos
            },
            routing_hint: normalize_path(f.source.parent().unwrap()),
            display_hint: None,
            global_entry_id: None,
        })
        .unwrap();
    let page = runtime
        .start_enumeration(BrowseStartEnumerationRequest {
            session_id: admitted.session_id,
            request_id: "batch".into(),
            path_ref: admitted.root_path_ref,
            page_size: 32,
            query: Default::default(),
        })
        .unwrap();
    let refs = page
        .entries
        .into_iter()
        .map(|entry| match entry.entry_ref {
            crate::file_workspace::BrowseEntryRef::Ephemeral {
                browse_session_id,
                entry_id,
            } => EntryRef::Ephemeral {
                browse_session_id,
                entry_id,
            },
        })
        .collect();
    let tickets = runtime
        .capture_transfer(CaptureRequest {
            refs,
            selection: None,
            release_ids: vec![],
            external_paths: vec![],
        })
        .unwrap();
    assert_eq!(tickets.len(), 11);
    let target = f.root.join("batch-target");
    fs::create_dir(&target).unwrap();
    let plan = preview(
        &runtime,
        tickets.iter().map(|t| t.id.clone()).collect(),
        &target,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    let request = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let result = execute_moves_with_persistence_with_progress(
        &f.db,
        request,
        Arc::clone(&cancel),
        &CancelAtTen(cancel),
    )
    .unwrap();
    assert_eq!(
        result
            .logs
            .iter()
            .filter(|log| log.status == "success")
            .count(),
        10
    );
    assert_eq!(
        result
            .logs
            .iter()
            .filter(|log| log.status == "skipped")
            .count(),
        1
    );
    assert_eq!(fs::read_dir(&target).unwrap().count(), 10);
    assert!(tickets
        .iter()
        .all(|ticket| Path::new(&ticket.path).exists()));
    assert_eq!(f.db.get_operation_logs(Some(20)).unwrap().len(), 11);
    runtime.dispose();
}

#[cfg(windows)]
#[test]
fn u1_locked_source_never_publishes_a_destination() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    let runtime = runtime(&f);
    let ticket = capture(&runtime, &f).remove(0);
    let target = f.root.join("locked-target");
    fs::create_dir(&target).unwrap();
    let plan = preview(
        &runtime,
        vec![ticket.id],
        &target,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    let request = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap();
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&f.source)
        .unwrap();
    let result = execute_moves_with_persistence(&f.db, request);
    assert!(
        result.is_err()
            || result
                .unwrap()
                .logs
                .iter()
                .all(|log| log.status != "success")
    );
    assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
    drop(locked);
    assert_eq!(fs::read(&f.source).unwrap(), b"owned fixture");
    runtime.dispose();
}

#[cfg(target_os = "macos")]
#[test]
fn u1_macos_directory_copy_move_and_restore_reuse_the_existing_tree_transaction() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let parent = f.root.join("folders");
    let source = parent.join("tree");
    fs::create_dir_all(source.join("nested")).unwrap();
    fs::write(source.join("nested/content.txt"), b"owned directory bytes").unwrap();
    let admitted = runtime
        .open_browse(BrowseOpenRequest {
            platform: WorkspacePlatform::Macos,
            routing_hint: normalize_path(&parent),
            display_hint: None,
            global_entry_id: None,
        })
        .unwrap();
    let page = runtime
        .start_enumeration(BrowseStartEnumerationRequest {
            session_id: admitted.session_id,
            request_id: "folder".into(),
            path_ref: admitted.root_path_ref,
            page_size: 32,
            query: Default::default(),
        })
        .unwrap();
    let reference = match page
        .entries
        .into_iter()
        .find(|entry| entry.name == "tree")
        .unwrap()
        .entry_ref
    {
        crate::file_workspace::BrowseEntryRef::Ephemeral {
            browse_session_id,
            entry_id,
        } => EntryRef::Ephemeral {
            browse_session_id,
            entry_id,
        },
    };
    let ticket = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![reference],
            selection: None,
            release_ids: vec![],
            external_paths: vec![],
        })
        .unwrap()
        .remove(0);
    for action in [TransferAction::Copy, TransferAction::Move] {
        let target = f.root.join(if action == TransferAction::Copy {
            "folder-copy"
        } else {
            "folder-move"
        });
        fs::create_dir(&target).unwrap();
        let plan = preview(
            &runtime,
            vec![ticket.id.clone()],
            &target,
            action,
            vec![],
            vec![],
        );
        assert!(plan.rows[0].error.is_none(), "{:?}", plan.rows[0].error);
        let executed = execute_moves_with_persistence(
            &f.db,
            runtime
                .take_transfer(TransferExecuteRequest {
                    preview_id: plan.id,
                    confirmed: true,
                })
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            executed.logs[0].status, "success",
            "{:?}",
            executed.logs[0].error_message
        );
        assert_eq!(
            fs::read(target.join("tree/nested/content.txt")).unwrap(),
            b"owned directory bytes"
        );
        if action == TransferAction::Move {
            assert!(!source.exists());
            let restored = restore_moves_with_persistence(
                &f.db,
                RestoreMovesRequest {
                    logs: executed.logs,
                },
            )
            .unwrap();
            assert_eq!(
                restored.logs[0].restore_status, "restored",
                "{:?}",
                restored.logs[0].restore_error
            );
        }
        assert_eq!(
            fs::read(source.join("nested/content.txt")).unwrap(),
            b"owned directory bytes"
        );
    }
    runtime.dispose();
}

#[cfg(target_os = "macos")]
struct IsolatedApfsVolume {
    _root: TaskApfsDirectory,
    mountpoint: PathBuf,
    attached: bool,
}

#[cfg(target_os = "macos")]
struct TaskApfsDirectory(PathBuf);

#[cfg(target_os = "macos")]
impl Drop for TaskApfsDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(target_os = "macos")]
impl IsolatedApfsVolume {
    fn create() -> Self {
        use std::process::Command;

        let root_path = std::env::temp_dir().join(format!(
            "fylura-fl23-apfs-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir(&root_path).expect("task-owned APFS image directory");
        let root = TaskApfsDirectory(root_path);
        let mountpoint = root.0.join("mount");
        fs::create_dir(&mountpoint).expect("APFS mountpoint");
        let image = root.0.join("fixture.sparseimage");
        let name = format!("FyluraFL23-{}", uuid::Uuid::new_v4());
        let created = Command::new("hdiutil")
            .args([
                "create", "-size", "128m", "-fs", "APFS", "-type", "SPARSE", "-volname",
            ])
            .arg(&name)
            .arg(&image)
            .output();
        let created = created.expect("required APFS qualification needs hdiutil");
        if !created.status.success() {
            panic!(
                "APFS-capable macOS host could not create isolated APFS image: {}",
                String::from_utf8_lossy(&created.stderr).trim()
            );
        }
        let attached = Command::new("hdiutil")
            .args(["attach", "-quiet", "-nobrowse", "-mountpoint"])
            .arg(&mountpoint)
            .arg(&image)
            .output();
        let attached = attached.expect("required APFS qualification needs hdiutil attach");
        if !attached.status.success() {
            let _ = Command::new("hdiutil")
                .args(["detach", "-quiet", "-force"])
                .arg(&mountpoint)
                .output();
            panic!(
                "APFS-capable macOS host could not attach isolated APFS image: {}",
                String::from_utf8_lossy(&attached.stderr).trim()
            );
        }
        let volume = Self {
            _root: root,
            mountpoint,
            attached: true,
        };
        assert_eq!(
            macos_filesystem_type(&volume.mountpoint),
            "apfs",
            "the isolated image must be mounted as APFS before the move test runs"
        );
        volume
    }

    fn detach(&mut self) -> Result<(), String> {
        use std::process::Command;

        if !self.attached {
            return Ok(());
        }
        let mut last_error = String::new();
        for force in [false, true] {
            let mut command = Command::new("hdiutil");
            command.args(["detach", "-quiet"]);
            if force {
                command.arg("-force");
            }
            let result = command.arg(&self.mountpoint).output();
            match result {
                Ok(output) if output.status.success() => {
                    self.attached = false;
                    return Ok(());
                }
                Ok(output) => {
                    last_error = String::from_utf8_lossy(&output.stderr).trim().to_string();
                }
                Err(error) => last_error = error.to_string(),
            }
        }
        Err(format!(
            "could not detach task-owned APFS fixture: {last_error}"
        ))
    }
}

#[cfg(target_os = "macos")]
fn macos_filesystem_type(path: &Path) -> String {
    use std::{ffi::CStr, os::unix::ffi::OsStrExt};

    let path = std::ffi::CString::new(path.as_os_str().as_bytes())
        .expect("APFS mountpoint contains no NUL");
    let mut info = unsafe { std::mem::zeroed::<libc::statfs>() };
    assert_eq!(
        unsafe { libc::statfs(path.as_ptr(), &mut info) },
        0,
        "statfs must confirm the APFS fixture mount: {}",
        std::io::Error::last_os_error()
    );
    unsafe { CStr::from_ptr(info.f_fstypename.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

#[cfg(target_os = "macos")]
impl Drop for IsolatedApfsVolume {
    fn drop(&mut self) {
        if let Err(error) = self.detach() {
            eprintln!("{error}");
        }
    }
}

#[cfg(target_os = "macos")]
fn set_test_xattr(path: &Path, name: &str, value: &[u8]) {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};

    let path = CString::new(path.as_os_str().as_bytes()).expect("fixture path has no NUL");
    let name = CString::new(name).expect("xattr name has no NUL");
    let result = unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
            0,
        )
    };
    assert_eq!(
        result,
        0,
        "setxattr failed: {}",
        std::io::Error::last_os_error()
    );
}

#[cfg(target_os = "macos")]
fn read_test_xattr(path: &Path, name: &str) -> Vec<u8> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};

    let path = CString::new(path.as_os_str().as_bytes()).expect("fixture path has no NUL");
    let name = CString::new(name).expect("xattr name has no NUL");
    let size =
        unsafe { libc::getxattr(path.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0, 0, 0) };
    assert!(
        size >= 0,
        "getxattr size failed for {} on {}: {}",
        name.to_string_lossy(),
        path.to_string_lossy(),
        std::io::Error::last_os_error()
    );
    let mut value = vec![0; size as usize];
    let read = unsafe {
        libc::getxattr(
            path.as_ptr(),
            name.as_ptr(),
            value.as_mut_ptr().cast(),
            value.len(),
            0,
            0,
        )
    };
    assert_eq!(
        read,
        size,
        "getxattr failed for {} on {}: {}",
        name.to_string_lossy(),
        path.to_string_lossy(),
        std::io::Error::last_os_error()
    );
    value
}

#[cfg(target_os = "macos")]
fn add_test_acl(path: &Path) {
    let output = std::process::Command::new("chmod")
        .args(["+a", "everyone deny write"])
        .arg(path)
        .output()
        .expect("macOS chmod supports ACL fixtures");
    assert!(
        output.status.success(),
        "could not create ACL fixture: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
}

#[cfg(target_os = "macos")]
fn read_test_acl(path: &Path) -> Vec<String> {
    let output = std::process::Command::new("ls")
        .args(["-le"])
        .arg(path)
        .output()
        .expect("macOS ls can inspect ACL fixtures");
    assert!(
        output.status.success(),
        "could not inspect ACL fixture: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| {
            line.split_once(": ")
                .is_some_and(|(_, entry)| entry.contains(" allow ") || entry.contains(" deny "))
        })
        .map(str::to_owned)
        .collect()
}

#[cfg(target_os = "macos")]
#[test]
fn fl23_macos_apfs_cross_volume_directory_move_and_restore_preserve_resource_forks() {
    let filesystem = run_apfs_cross_volume_fixture();
    eprintln!(
        "FL23_APFS_NATIVE_PASS fs={} distinct_volume=true directory_move=true restore=true source_retired=true",
        filesystem
    );
}

#[cfg(target_os = "macos")]
fn run_apfs_cross_volume_fixture() -> String {
    let mut volume = IsolatedApfsVolume::create();
    use std::os::unix::fs::MetadataExt;

    let f = Fixture::new();
    let runtime = runtime(&f);
    let source = f.root.join("跨卷目录.app");
    fs::create_dir_all(source.join("Contents").join("MacOS").join("空目录")).unwrap();
    fs::write(
        source.join("Contents").join("Info.plist"),
        b"package fixture",
    )
    .unwrap();
    let source_file = source.join("Contents").join("MacOS").join("内容.bin");
    fs::write(&source_file, b"APFS cross-volume directory payload").unwrap();
    set_test_xattr(&source, "com.fylura.fl23.directory", b"directory metadata");
    set_test_xattr(
        &source_file,
        "com.apple.ResourceFork",
        b"resource fork fixture",
    );
    set_test_xattr(
        &source_file,
        "com.fylura.fl23.user",
        b"extended attribute fixture",
    );
    assert_eq!(
        read_test_xattr(&source_file, "com.apple.ResourceFork"),
        b"resource fork fixture",
        "the APFS source fixture must contain its ResourceFork before transfer"
    );
    add_test_acl(&source_file);
    let source_acl = read_test_acl(&source_file);
    assert!(!source_acl.is_empty(), "ACL fixture was not created");
    assert_ne!(
        fs::metadata(&source).unwrap().dev(),
        fs::metadata(&volume.mountpoint).unwrap().dev(),
        "the APFS fixture must be a distinct filesystem volume"
    );

    let ticket = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&source)],
        })
        .unwrap()
        .remove(0);
    let destination = volume.mountpoint.join("destination");
    fs::create_dir(&destination).unwrap();
    let plan = preview(
        &runtime,
        vec![ticket.id],
        &destination,
        TransferAction::Move,
        vec![],
        vec![],
    );
    assert!(plan.rows[0].error.is_none(), "{:?}", plan.rows[0].error);
    let moved = execute_moves_with_persistence(
        &f.db,
        runtime
            .take_transfer(TransferExecuteRequest {
                preview_id: plan.id,
                confirmed: true,
            })
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        moved.logs[0].status, "success",
        "{:?}",
        moved.logs[0].error_message
    );
    assert!(moved.logs[0].can_restore);
    let target = destination.join("跨卷目录.app");
    assert!(!source.exists());
    assert!(target.join("Contents/MacOS/空目录").is_dir());
    assert_eq!(
        blake3::hash(&fs::read(target.join("Contents/MacOS/内容.bin")).unwrap()),
        blake3::hash(b"APFS cross-volume directory payload")
    );
    assert_eq!(
        read_test_xattr(&target, "com.fylura.fl23.directory"),
        b"directory metadata"
    );
    assert_eq!(
        read_test_xattr(
            &target.join("Contents/MacOS/内容.bin"),
            "com.apple.ResourceFork"
        ),
        b"resource fork fixture"
    );
    assert_eq!(
        read_test_xattr(
            &target.join("Contents/MacOS/内容.bin"),
            "com.fylura.fl23.user"
        ),
        b"extended attribute fixture"
    );
    assert_eq!(
        read_test_acl(&target.join("Contents/MacOS/内容.bin")),
        source_acl
    );

    let restored =
        restore_moves_with_persistence(&f.db, RestoreMovesRequest { logs: moved.logs }).unwrap();
    assert_eq!(
        restored.logs[0].restore_status, "restored",
        "{:?}",
        restored.logs[0].restore_error
    );
    assert_eq!(
        read_test_xattr(&source, "com.fylura.fl23.directory"),
        b"directory metadata"
    );
    assert_eq!(
        read_test_xattr(
            &source.join("Contents/MacOS/内容.bin"),
            "com.apple.ResourceFork"
        ),
        b"resource fork fixture"
    );
    assert_eq!(
        read_test_xattr(
            &source.join("Contents/MacOS/内容.bin"),
            "com.fylura.fl23.user"
        ),
        b"extended attribute fixture"
    );
    assert_eq!(
        read_test_acl(&source.join("Contents/MacOS/内容.bin")),
        source_acl
    );
    assert!(!target.exists());
    let link_ticket = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&source)],
        })
        .unwrap()
        .remove(0);
    let link_path = source.join("Contents/MacOS/内容链接");
    std::os::unix::fs::symlink("内容.bin", &link_path).expect("symlink fixture");
    let link_plan = preview(
        &runtime,
        vec![link_ticket.id],
        &destination,
        TransferAction::Move,
        vec![],
        vec![],
    );
    assert!(
        link_plan.rows[0]
            .error
            .as_deref()
            .is_some_and(|error| error == "symlink_or_reparse_point"),
        "an unpreserved link must be explicitly rejected: {:?}",
        link_plan.rows[0].error
    );
    assert!(
        source.exists(),
        "rejected link operation must keep its source"
    );
    assert!(
        !target.exists(),
        "rejected link operation must not publish a target"
    );
    fs::remove_file(link_path).expect("remove symlink fixture");
    // The native lane invokes this test alone. Process-wide I/O counters
    // cannot be reset while unrelated unit tests may also be copying.
    if std::env::args().any(|arg| arg == "--exact")
        && std::env::args().any(|arg| arg == "--test-threads=1")
    {
        verify_apfs_cross_volume_copy(&f, &runtime, &destination);
    }
    runtime.dispose();
    let filesystem = macos_filesystem_type(&volume.mountpoint);
    volume.detach().expect("detach task-owned APFS fixture");
    filesystem
}

// Share FL23's distinct APFS image and its isolated process. Use the
// regular Preview -> confirmed Copy -> History route with cloning enabled.
#[cfg(target_os = "macos")]
fn verify_apfs_cross_volume_copy(f: &Fixture, runtime: &FileWorkspaceRuntime, destination: &Path) {
    use crate::platform::macos::copy;
    use std::{os::unix::fs::MetadataExt, time::Instant};
    let source = f.root.join("cross-volume-copy");
    fs::create_dir(&source).unwrap();
    let payload = vec![0x5au8; 1024 * 1024];
    fs::write(source.join("payload"), &payload).unwrap();
    for n in 0..128u32 {
        fs::write(source.join(n.to_string()), n.to_le_bytes()).unwrap();
    }
    let ticket = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&source)],
        })
        .unwrap()
        .remove(0);
    let start = Instant::now();
    let plan = preview(
        runtime,
        vec![ticket.id],
        destination,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    assert!(plan.rows[0].error.is_none(), "{:?}", plan.rows[0].error);
    let preview_ms = start.elapsed().as_millis();
    copy::reset_copy_io_metrics();
    copy::reset_directory_tree_clone_metrics();
    let start = Instant::now();
    let result = execute_moves_with_persistence(
        &f.db,
        runtime
            .take_transfer(TransferExecuteRequest {
                preview_id: plan.id,
                confirmed: true,
            })
            .unwrap(),
    )
    .unwrap();
    let execute_ms = start.elapsed().as_millis();
    assert_eq!(
        result.logs[0].status, "success",
        "{:?}",
        result.logs[0].error_message
    );
    let (_, bytes) = copy::copy_io_metrics();
    assert!(bytes >= payload.len() as u64);
    assert_eq!(copy::directory_tree_clone_metrics(), (0, 0));
    let target = destination.join("cross-volume-copy");
    assert_ne!(
        fs::metadata(&source).unwrap().dev(),
        fs::metadata(&target).unwrap().dev()
    );
    for path in [&source, &target] {
        assert_eq!(fs::read_dir(path).unwrap().count(), 129);
        assert_eq!(fs::read(path.join("payload")).unwrap(), payload);
        for n in 0..128u32 {
            assert_eq!(fs::read(path.join(n.to_string())).unwrap(), n.to_le_bytes());
        }
    }
    assert!(f
        .db
        .get_operation_logs(Some(10))
        .unwrap()
        .iter()
        .any(|log| log.id == result.logs[0].id
            && log.status == "success"
            && log.operation_phase == "completed"));
    let input = source.join("payload");
    set_test_xattr(&input, "com.apple.ResourceFork", b"fallback fork");
    copy::verify_cross_volume_clone_fallback(&input, destination);
    assert_eq!(
        read_test_xattr(&destination.join("fl23-fallback"), "com.apple.ResourceFork"),
        b"fallback fork"
    );
    assert_eq!(
        read_test_xattr(
            &destination.join("fl23-no-progress"),
            "com.apple.ResourceFork"
        ),
        b"fallback fork"
    );
    eprintln!("APFS_FORCED_ATTEMPT fallbacks=1 contentVerified=true resourceForkVerified=true");
    eprintln!("APFS_CROSS_VOLUME_COPY entries=129 previewMs={preview_ms} executeMs={execute_ms} streamReadBytes={bytes} cloneAttempts=0 contentsVerified=true journalVerified=true");
}

#[test]
fn u1_skipped_same_name_does_not_reserve_a_batch_destination() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let other = f.root.join("other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("original.txt"), b"other source").unwrap();
    let browse = runtime
        .open_browse(BrowseOpenRequest {
            platform: if cfg!(windows) {
                WorkspacePlatform::Windows
            } else {
                WorkspacePlatform::Macos
            },
            routing_hint: normalize_path(&other),
            display_hint: None,
            global_entry_id: None,
        })
        .unwrap();
    let page = runtime
        .start_enumeration(BrowseStartEnumerationRequest {
            session_id: browse.session_id,
            request_id: "same-name".into(),
            path_ref: browse.root_path_ref,
            page_size: 32,
            query: Default::default(),
        })
        .unwrap();
    let reference = match page.entries[0].entry_ref.clone() {
        crate::file_workspace::BrowseEntryRef::Ephemeral {
            browse_session_id,
            entry_id,
        } => EntryRef::Ephemeral {
            browse_session_id,
            entry_id,
        },
    };
    let mut tickets = capture(&runtime, &f);
    tickets.extend(
        runtime
            .capture_transfer(CaptureRequest {
                refs: vec![reference],
                selection: None,
                release_ids: vec![],
                external_paths: vec![],
            })
            .unwrap(),
    );
    let target = f.root.join("target");
    fs::create_dir(&target).unwrap();
    let ids = tickets
        .iter()
        .map(|ticket| ticket.id.clone())
        .collect::<Vec<_>>();
    let conflict = preview(
        &runtime,
        ids.clone(),
        &target,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    assert_eq!(
        conflict.rows[1].error.as_deref(),
        Some("transfer_target_exists")
    );
    let plan = preview(
        &runtime,
        ids,
        &target,
        TransferAction::Copy,
        vec![],
        vec![tickets[0].id.clone()],
    );
    assert!(plan.rows[0].skipped);
    assert!(plan.rows[1].error.is_none());
    assert_eq!(
        plan.rows[1].preview.as_ref().unwrap().new_name,
        "original.txt"
    );
    let execution = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap();
    assert_eq!(execution.operations.len(), 1);
    assert_eq!(
        execution.operations[0].source_path,
        normalize_path(&other.join("original.txt").canonicalize().unwrap())
    );
    assert!(f.source.exists());
    assert!(!target.join("original.txt").exists());
}

#[cfg(windows)]
#[test]
fn windows_directory_preview_counts_each_hard_link_and_warns() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let source = f.root.join("drop-source");
    fs::create_dir_all(source.join("nested/deeper")).unwrap();
    fs::write(source.join("root.txt"), b"root bytes").unwrap();
    fs::write(source.join("nested/deeper/child.txt"), b"nested bytes").unwrap();
    fs::hard_link(source.join("root.txt"), source.join("nested/link.txt")).unwrap();
    let tickets = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&source)],
        })
        .unwrap();
    assert_eq!(tickets.len(), 1);
    assert!(tickets[0].is_directory);
    assert_eq!(tickets[0].relative_path, "drop-source");

    let destination = f.root.join("destination");
    fs::create_dir(&destination).unwrap();
    let plan = preview(
        &runtime,
        tickets.iter().map(|ticket| ticket.id.clone()).collect(),
        &destination,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    assert!(plan.expands_hard_links);
    assert!(plan.rows[0].error.is_none());
    assert_eq!(copy_size_for_test(&source), 32);
    let request = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap();
    let result = execute_moves_with_persistence(&f.db, request).unwrap();
    assert_eq!(
        result.logs[0].status, "success",
        "{:?}",
        result.logs[0].error_message
    );
    let dest = destination.join("drop-source");
    let identity = |p: &Path| crate::fs_safety::capture_source_object_identity(p).unwrap();
    let original = identity(&source.join("root.txt"));
    assert_eq!(original.link_count, Some(2));
    let copy = identity(&dest.join("root.txt"));
    let alias = identity(&dest.join("nested/link.txt"));
    assert_eq!((copy.link_count, alias.link_count), (Some(1), Some(1)));
    assert_ne!(copy.physical_key, alias.physical_key);
    assert_ne!(copy.physical_key, original.physical_key);
    assert_eq!(
        fs::read(dest.join("nested/link.txt")).unwrap(),
        b"root bytes"
    );
    runtime.dispose();
    drop(runtime);
    f.finish();
}

#[test]
fn fl20_external_directory_copy_preserves_nested_paths_and_rejects_stale_tree_preview() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let source = f.root.join("drop-source");
    fs::create_dir_all(source.join("nested/deeper")).unwrap();
    fs::write(source.join("root.txt"), b"root bytes").unwrap();
    fs::write(source.join("nested/deeper/child.txt"), b"nested bytes").unwrap();
    let tickets = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&source)],
        })
        .unwrap();
    assert_eq!(tickets.len(), 1);
    assert!(tickets[0].is_directory);
    assert_eq!(tickets[0].relative_path, "drop-source");

    let destination = f.root.join("destination");
    fs::create_dir(&destination).unwrap();
    let plan = preview(
        &runtime,
        tickets.iter().map(|ticket| ticket.id.clone()).collect(),
        &destination,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    assert!(
        plan.rows.iter().all(|row| row.error.is_none()),
        "{:?}",
        plan.rows
            .iter()
            .map(|row| row.error.as_deref())
            .collect::<Vec<_>>()
    );
    assert!(plan.rows[0]
        .preview
        .as_ref()
        .is_some_and(|preview| Path::new(&preview.target_path).ends_with("drop-source")));

    let stale = source.join("late.txt");
    fs::write(&stale, b"arrived after preview").unwrap();
    let stale_plan = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap_err();
    assert_eq!(stale_plan, "transfer_source_tree_changed");
    assert!(!destination.join("drop-source").exists());
    fs::remove_file(&stale).unwrap();

    let fresh = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&source)],
        })
        .unwrap();
    let plan = preview(
        &runtime,
        fresh.iter().map(|ticket| ticket.id.clone()).collect(),
        &destination,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    let request = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap();
    let result = execute_moves_with_persistence(&f.db, request).unwrap();
    assert_eq!(result.logs.len(), 1);
    assert!(
        result
            .logs
            .iter()
            .all(|log| log.status == "success" && log.can_restore && log.can_undo),
        "unexpected external copy journal state: {:?}",
        result.logs
    );
    assert!(
        result.logs[0].source_claim_path.is_none(),
        "ordinary directory Copy must not create a source-claim journal path"
    );
    assert_eq!(
        fs::read(destination.join("drop-source/root.txt")).unwrap(),
        b"root bytes"
    );
    assert_eq!(
        fs::read(destination.join("drop-source/nested/deeper/child.txt")).unwrap(),
        b"nested bytes"
    );
    assert!(source.join("root.txt").exists());
    runtime.dispose();
}

#[cfg(windows)]
#[test]
fn fl20_external_directory_copy_supports_extended_windows_paths() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let source = f.root.join("extended-source");
    fs::create_dir_all(source.join("nested")).unwrap();
    fs::write(source.join("nested/inside.txt"), b"extended path copy").unwrap();
    let destination = f.root.join("extended-destination");
    fs::create_dir(&destination).unwrap();

    let source = PathBuf::from(format!(r"\\?\{}", source.display()));
    let destination = PathBuf::from(format!(r"\\?\{}", destination.display()));
    let tickets = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&source)],
        })
        .unwrap();
    let plan = preview(
        &runtime,
        tickets.iter().map(|ticket| ticket.id.clone()).collect(),
        &destination,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    assert!(
        plan.rows.iter().all(|row| row.error.is_none()),
        "errors: {:?}",
        plan.rows
            .iter()
            .map(|row| row.error.as_deref())
            .collect::<Vec<_>>()
    );
    let request = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap();

    let result = execute_moves_with_persistence(&f.db, request).unwrap();
    assert_eq!(result.logs.len(), 1);
    assert_eq!(result.logs[0].status, "success", "{:?}", result.logs[0]);
    assert_eq!(
        fs::read(destination.join("extended-source/nested/inside.txt")).unwrap(),
        b"extended path copy"
    );
    assert!(source.join("nested/inside.txt").is_file());
    runtime.dispose();
}

#[cfg(windows)]
#[test]
fn fl20_cancelled_directory_copy_rolls_back_source_and_cleans_partial_stage_with_journal() {
    use crate::fs_safety::atomic_move::test_faults::{self, AtomicFaultPoint};

    let f = Fixture::new();
    let runtime = runtime(&f);
    let source = f.root.join("cancelled-folder");
    fs::create_dir(&source).unwrap();
    fs::write(
        source.join("a.txt"),
        b"first file copied before deterministic cancellation",
    )
    .unwrap();
    fs::write(source.join("b.txt"), b"second file must remain uncopied").unwrap();
    let ticket = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&source)],
        })
        .unwrap()
        .remove(0);
    let destination = f.root.join("cancelled-folder-target");
    fs::create_dir(&destination).unwrap();
    let plan = preview(
        &runtime,
        vec![ticket.id],
        &destination,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    let request = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap();

    test_faults::set_fault(Some(AtomicFaultPoint::CancelDirectoryCopyAfterEntry));
    let result = execute_moves_with_persistence(&f.db, request).unwrap();
    test_faults::set_fault(None);

    assert_eq!(result.logs.len(), 1);
    assert_eq!(result.logs[0].status, "skipped");
    assert_eq!(result.logs[0].operation_phase, "copying");
    assert!(result.logs[0].source_claim_path.is_none());
    assert!(source.join("a.txt").is_file());
    assert!(source.join("b.txt").is_file());
    assert_eq!(fs::read_dir(&destination).unwrap().count(), 0);
    assert!(fs::read_dir(f.root.as_path()).unwrap().all(|entry| !entry
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with(".fylura-claim-")));
    let history = f.db.get_operation_logs(Some(10)).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].status, "skipped");
    assert_eq!(history[0].operation_phase, "copying");
    assert!(history[0].source_claim_path.is_none());
    assert_eq!(
        crate::path_identity::normalize_for_compare(Path::new(&history[0].source_path)),
        crate::path_identity::normalize_for_compare(&source)
    );
    assert_eq!(
        crate::path_identity::normalize_for_compare(Path::new(&history[0].target_path)),
        crate::path_identity::normalize_for_compare(&destination.join("cancelled-folder"))
    );
    runtime.dispose();
}

#[test]
fn fl20_external_directory_conflict_requires_skip_or_keep_both_without_overwrite() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let source = f.root.join("folder-conflict");
    fs::create_dir_all(source.join("nested/empty")).unwrap();
    fs::write(source.join("nested/item.txt"), b"incoming tree").unwrap();
    let ticket = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&source)],
        })
        .unwrap()
        .remove(0);
    let destination = f.root.join("folder-conflict-target");
    fs::create_dir(&destination).unwrap();
    fs::create_dir(destination.join("folder-conflict")).unwrap();
    fs::write(
        destination.join("folder-conflict/existing.txt"),
        b"keep existing",
    )
    .unwrap();

    let conflict = preview(
        &runtime,
        vec![ticket.id.clone()],
        &destination,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    assert_eq!(
        conflict.rows[0].error.as_deref(),
        Some("transfer_target_exists")
    );
    let skipped = preview(
        &runtime,
        vec![ticket.id.clone()],
        &destination,
        TransferAction::Copy,
        vec![],
        vec![ticket.id.clone()],
    );
    assert!(skipped.rows[0].skipped);
    assert!(skipped.rows[0].error.is_none());
    assert!(skipped.rows[0].preview.is_none());
    assert_eq!(
        fs::read(destination.join("folder-conflict/existing.txt")).unwrap(),
        b"keep existing"
    );

    let keep_both = preview(
        &runtime,
        vec![ticket.id.clone()],
        &destination,
        TransferAction::Copy,
        vec![ticket.id],
        vec![],
    );
    assert!(
        keep_both.rows[0].error.is_none(),
        "{:?}",
        keep_both.rows[0].error
    );
    assert!(keep_both.rows[0]
        .preview
        .as_ref()
        .is_some_and(|operation| operation.new_name == "folder-conflict (2)"));
    let result = execute_moves_with_persistence(
        &f.db,
        runtime
            .take_transfer(TransferExecuteRequest {
                preview_id: keep_both.id,
                confirmed: true,
            })
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        result.logs[0].status, "success",
        "{:?}",
        result.logs[0].error_message
    );
    assert_eq!(
        fs::read(destination.join("folder-conflict/existing.txt")).unwrap(),
        b"keep existing"
    );
    assert_eq!(
        fs::read(destination.join("folder-conflict (2)/nested/item.txt")).unwrap(),
        b"incoming tree"
    );
    assert!(destination
        .join("folder-conflict (2)/nested/empty")
        .is_dir());
    assert!(source.join("nested/item.txt").is_file());
    runtime.dispose();
}

#[test]
fn fl20_external_directory_copy_preserves_empty_directories_and_empty_roots() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let source = f.root.join("empty-source");
    fs::create_dir_all(source.join("nested/deeper")).unwrap();
    fs::write(
        source.join("nested/content.txt"),
        b"content beside empty branch",
    )
    .unwrap();
    let tickets = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&source)],
        })
        .unwrap();
    assert_eq!(tickets.len(), 1);
    let destination = f.root.join("empty-destination");
    fs::create_dir(&destination).unwrap();
    let plan = preview(
        &runtime,
        vec![tickets[0].id.clone()],
        &destination,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    assert!(plan.rows[0].error.is_none(), "{:?}", plan.rows[0].error);
    let result = execute_moves_with_persistence(
        &f.db,
        runtime
            .take_transfer(TransferExecuteRequest {
                preview_id: plan.id,
                confirmed: true,
            })
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        result.logs[0].status, "success",
        "{:?}",
        result.logs[0].error_message
    );
    assert!(destination.join("empty-source/nested/deeper").is_dir());
    assert_eq!(
        fs::read(destination.join("empty-source/nested/content.txt")).unwrap(),
        b"content beside empty branch"
    );
    assert!(source.join("nested/deeper").is_dir());

    let empty = f.root.join("completely-empty");
    fs::create_dir(&empty).unwrap();
    let empty_ticket = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&empty)],
        })
        .unwrap()
        .remove(0);
    let empty_plan = preview(
        &runtime,
        vec![empty_ticket.id],
        &destination,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    assert!(
        empty_plan.rows[0].error.is_none(),
        "{:?}",
        empty_plan.rows[0].error
    );
    let empty_result = execute_moves_with_persistence(
        &f.db,
        runtime
            .take_transfer(TransferExecuteRequest {
                preview_id: empty_plan.id,
                confirmed: true,
            })
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        empty_result.logs[0].status, "success",
        "{:?}",
        empty_result.logs[0].error_message
    );
    assert!(destination.join("completely-empty").is_dir());
    assert_eq!(
        fs::read_dir(destination.join("completely-empty"))
            .unwrap()
            .count(),
        0
    );
    assert!(empty.is_dir());
    runtime.dispose();
}

#[cfg(windows)]
#[test]
fn fl23_windows_same_volume_directory_move_is_journaled_and_restorable() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let source = f.root.join("move-source");
    fs::create_dir_all(source.join("nested")).unwrap();
    fs::write(source.join("nested/content.txt"), b"source remains").unwrap();
    let ticket = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&source)],
        })
        .unwrap()
        .remove(0);
    let destination = f.root.join("move-target");
    fs::create_dir(&destination).unwrap();
    let plan = preview(
        &runtime,
        vec![ticket.id],
        &destination,
        TransferAction::Move,
        vec![],
        vec![],
    );
    assert!(plan.rows[0].error.is_none(), "{:?}", plan.rows[0].error);
    let executed = execute_moves_with_persistence(
        &f.db,
        runtime
            .take_transfer(TransferExecuteRequest {
                preview_id: plan.id,
                confirmed: true,
            })
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        executed.logs[0].status, "success",
        "{:?}",
        executed.logs[0].error_message
    );
    assert!(executed.logs[0].can_restore);
    assert!(!source.exists());
    let expected_hash = blake3::hash(b"source remains");
    assert_eq!(
        blake3::hash(&fs::read(destination.join("move-source/nested/content.txt")).unwrap()),
        expected_hash
    );
    let restored = restore_moves_with_persistence(
        &f.db,
        RestoreMovesRequest {
            logs: executed.logs,
        },
    )
    .unwrap();
    assert_eq!(
        restored.logs[0].restore_status, "restored",
        "{:?}",
        restored.logs[0].restore_error
    );
    assert_eq!(
        blake3::hash(&fs::read(source.join("nested/content.txt")).unwrap()),
        expected_hash
    );
    assert!(!destination.join("move-source").exists());
    runtime.dispose();
}

#[cfg(windows)]
#[test]
fn fl23_windows_same_volume_directory_restore_refuses_a_changed_tree() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let source = f.root.join("changed-tree-source");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("content.txt"), b"before move").unwrap();
    let ticket = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&source)],
        })
        .unwrap()
        .remove(0);
    let destination = f.root.join("changed-tree-target");
    fs::create_dir(&destination).unwrap();
    let plan = preview(
        &runtime,
        vec![ticket.id],
        &destination,
        TransferAction::Move,
        vec![],
        vec![],
    );
    let executed = execute_moves_with_persistence(
        &f.db,
        runtime
            .take_transfer(TransferExecuteRequest {
                preview_id: plan.id,
                confirmed: true,
            })
            .unwrap(),
    )
    .unwrap();
    assert_eq!(executed.logs[0].status, "success");
    let moved = destination.join("changed-tree-source");
    fs::write(moved.join("content.txt"), b"content changed after the move").unwrap();

    let restored = restore_moves_with_persistence(
        &f.db,
        RestoreMovesRequest {
            logs: executed.logs,
        },
    )
    .unwrap();
    assert_eq!(restored.logs[0].restore_status, "manual_review");
    assert!(
        restored.logs[0]
            .restore_error
            .as_deref()
            .is_some_and(|error| error.contains("restore_directory_tree_changed")),
        "{:?}",
        restored.logs[0].restore_error
    );
    assert!(!source.exists());
    assert_eq!(
        fs::read(moved.join("content.txt")).unwrap(),
        b"content changed after the move"
    );
    runtime.dispose();
}

#[test]
fn fl20_external_transfer_rejects_a_replaced_destination_root() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let source = f.root.join("external-root-identity.txt");
    fs::write(&source, b"destination identity guard").unwrap();
    let tickets = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&source)],
        })
        .unwrap();
    let destination = f.root.join("replaceable-destination");
    fs::create_dir(&destination).unwrap();
    let plan = preview(
        &runtime,
        vec![tickets[0].id.clone()],
        &destination,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    let original = f.root.join("replaceable-destination-original");
    let replacement = f.root.join("replacement-destination");
    fs::create_dir(&replacement).unwrap();
    fs::rename(&destination, &original).unwrap();
    fs::rename(&replacement, &destination).unwrap();

    let error = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap_err();
    assert_eq!(error, "operation_preview_stale");
    assert_eq!(fs::read(&source).unwrap(), b"destination identity guard");
    assert!(!destination.join("external-root-identity.txt").exists());
    runtime.dispose();
}

#[test]
fn fl20_external_file_move_is_previewed_journaled_and_restored_without_indexing() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let source = f.root.join("external-move.txt");
    fs::write(&source, b"external source bytes").unwrap();
    let tickets = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&source)],
        })
        .unwrap();
    let destination = f.root.join("destination");
    fs::create_dir(&destination).unwrap();
    let plan = preview(
        &runtime,
        vec![tickets[0].id.clone()],
        &destination,
        TransferAction::Move,
        vec![],
        vec![],
    );
    let request = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap();
    let result = execute_moves_with_persistence(&f.db, request).unwrap();
    assert_eq!(result.logs[0].status, "success");
    assert!(result.logs[0].can_restore);
    assert!(!source.exists());
    assert_eq!(
        fs::read(destination.join("external-move.txt")).unwrap(),
        b"external source bytes"
    );
    let restore =
        restore_moves_with_persistence(&f.db, RestoreMovesRequest { logs: result.logs }).unwrap();
    assert_eq!(restore.logs[0].restore_status, "restored");
    assert_eq!(fs::read(&source).unwrap(), b"external source bytes");
    assert!(!destination.join("external-move.txt").exists());
    runtime.dispose();
}

#[cfg(windows)]
#[test]
fn fl23_native_cross_volume_directory_move_and_history_restore_use_one_journal() {
    use std::process::Command;
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};

    struct TargetVolumeFixture(PathBuf);
    impl Drop for TargetVolumeFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    let f = Fixture::new();
    let source_root_identity = crate::fs_safety::capture_namespace_identity_only(&f.root, None)
        .expect("source volume identity");
    let drive_mask = unsafe { GetLogicalDrives() };
    let Some(target_fixture) = (b'A'..=b'Z').find_map(|letter| {
        if drive_mask & (1 << (letter - b'A')) == 0 {
            return None;
        }
        let drive_root = PathBuf::from(format!("{}:\\", letter as char));
        let wide = crate::fs_safety::source_claim::windows_wide_path(&drive_root);
        if !matches!(unsafe { GetDriveTypeW(wide.as_ptr()) }, 2 | 3) {
            return None;
        }
        let identity = crate::fs_safety::capture_namespace_identity_only(&drive_root, None).ok()?;
        if identity.platform_volume_id == source_root_identity.platform_volume_id {
            return None;
        }
        let fixture = drive_root.join(format!("Fylura-QA-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&fixture).ok().map(|_| fixture)
    }) else {
        eprintln!("UNVERIFIED: no writable independent local volume was available for FL-23 History Restore");
        let fixture_root = f.root.clone();
        drop(f);
        let _ = fs::remove_dir_all(fixture_root);
        return;
    };
    let target_fixture = TargetVolumeFixture(target_fixture);

    let source = f.root.join("external tree");
    fs::create_dir_all(source.join("nested").join("empty")).expect("nested empty directory");
    fs::write(source.join("根.txt"), b"cross-volume root payload").expect("root payload");
    fs::write(
        source.join("nested").join("內容.bin"),
        b"cross-volume nested payload",
    )
    .expect("nested payload");
    let inheritance = Command::new("icacls")
        .arg(&source)
        .args(["/inheritance:d"])
        .output()
        .expect("disable inherited ACLs on the isolated source fixture");
    assert!(
        inheritance.status.success(),
        "could not make the source DACL fixture explicit: {}",
        String::from_utf8_lossy(&inheritance.stderr).trim()
    );
    let explicit_acl = Command::new("icacls")
        .arg(&source)
        .args(["/grant", "*S-1-5-32-545:(OI)(CI)(RX)"])
        .output()
        .expect("add explicit source DACL fixture");
    assert!(
        explicit_acl.status.success(),
        "could not add the explicit source DACL fixture: {}",
        String::from_utf8_lossy(&explicit_acl.stderr).trim()
    );
    let expected_root_hash = fixture_file_hash(&source.join("根.txt"));
    let expected_nested_hash = fixture_file_hash(&source.join("nested").join("內容.bin"));

    let runtime = runtime(&f);
    let tickets = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&source)],
        })
        .expect("capture external directory");
    let destination = target_fixture.0.join("destination");
    fs::create_dir(&destination).expect("destination directory");
    let plan = preview(
        &runtime,
        vec![tickets[0].id.clone()],
        &destination,
        TransferAction::Move,
        vec![],
        vec![],
    );
    assert!(plan.rows[0].error.is_none(), "{:?}", plan.rows[0].error);
    let request = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .expect("consume live transfer preview");
    let moved = execute_moves_with_persistence(&f.db, request).expect("execute directory move");
    assert_eq!(
        moved.logs[0].status, "success",
        "{:?}",
        moved.logs[0].error_message
    );
    assert!(moved.logs[0]
        .target_full_hash
        .as_deref()
        .is_some_and(|proof| proof.starts_with("directory-tree-v1:")));
    let moved_target = destination.join("external tree");
    assert!(!source.exists());
    assert_eq!(
        fixture_file_hash(&moved_target.join("根.txt")),
        expected_root_hash
    );
    assert_eq!(
        fixture_file_hash(&moved_target.join("nested").join("內容.bin")),
        expected_nested_hash
    );
    assert!(moved_target.join("nested").join("empty").is_dir());

    let restored = restore_moves_with_persistence(&f.db, RestoreMovesRequest { logs: moved.logs })
        .expect("restore cross-volume directory move from History");
    assert_eq!(restored.logs[0].restore_status, "restored");
    assert_eq!(
        fixture_file_hash(&source.join("根.txt")),
        expected_root_hash
    );
    assert_eq!(
        fixture_file_hash(&source.join("nested").join("內容.bin")),
        expected_nested_hash
    );
    assert!(source.join("nested").join("empty").is_dir());
    assert!(!moved_target.exists());

    runtime.dispose();
    drop(runtime);
    let fixture_root = f.root.clone();
    drop(f);
    let _ = fs::remove_dir_all(fixture_root);
}

#[test]
fn fl20_releasing_external_candidates_invalidates_unconfirmed_previews() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let source = f.root.join("external-cancel.txt");
    fs::write(&source, b"must remain unchanged").unwrap();
    let tickets = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&source)],
        })
        .unwrap();
    let destination = f.root.join("cancel-destination");
    fs::create_dir(&destination).unwrap();
    let plan = preview(
        &runtime,
        vec![tickets[0].id.clone()],
        &destination,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![tickets[0].id.clone()],
            external_paths: vec![],
        })
        .unwrap();

    let error = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap_err();
    assert_eq!(error, "operation_preview_stale");
    assert_eq!(fs::read(&source).unwrap(), b"must remain unchanged");
    assert!(!destination.join("external-cancel.txt").exists());
    runtime.dispose();
}

#[test]
fn fl20_releasing_a_repeated_external_capture_preserves_the_basket_ticket() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let source = f.root.join("shared-source.txt");
    fs::write(&source, b"basket owner survives external cancellation").unwrap();
    let capture = || {
        runtime
            .capture_transfer(CaptureRequest {
                refs: vec![],
                selection: None,
                release_ids: vec![],
                external_paths: vec![normalize_path(&source)],
            })
            .unwrap()
            .remove(0)
    };

    let basket_ticket = capture();
    let cancelled_external_ticket = capture();
    assert_ne!(basket_ticket.id, cancelled_external_ticket.id);
    runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![cancelled_external_ticket.id],
            external_paths: vec![],
        })
        .unwrap();

    let destination = f.root.join("basket-destination");
    fs::create_dir(&destination).unwrap();
    let plan = preview(
        &runtime,
        vec![basket_ticket.id],
        &destination,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    assert!(plan.rows[0].error.is_none(), "{:?}", plan.rows[0].error);
    let request = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap();
    let result = execute_moves_with_persistence(&f.db, request).unwrap();
    assert_eq!(result.logs[0].status, "success");
    assert_eq!(
        fs::read(&source).unwrap(),
        b"basket owner survives external cancellation"
    );
    assert_eq!(
        fs::read(destination.join("shared-source.txt")).unwrap(),
        b"basket owner survives external cancellation"
    );
    runtime.dispose();
}

#[test]
fn fl20_browse_folder_row_is_a_current_backend_resolved_destination() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let source = f.root.join("external-source.txt");
    fs::write(&source, b"external bytes").unwrap();
    let tickets = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&source)],
        })
        .unwrap();
    let destination = f.root.join("drop-target");
    fs::create_dir(&destination).unwrap();
    let browse = runtime
        .open_browse(BrowseOpenRequest {
            platform: if cfg!(windows) {
                WorkspacePlatform::Windows
            } else {
                WorkspacePlatform::Macos
            },
            routing_hint: normalize_path(&f.root),
            display_hint: None,
            global_entry_id: None,
        })
        .unwrap();
    let page = runtime
        .start_enumeration(BrowseStartEnumerationRequest {
            session_id: browse.session_id.clone(),
            request_id: "external-destination".into(),
            path_ref: browse.root_path_ref.clone(),
            page_size: 64,
            query: Default::default(),
        })
        .unwrap();
    let row = page
        .entries
        .iter()
        .find(|entry| entry.name == "drop-target")
        .unwrap();
    assert_eq!(row.kind, BrowseEntryKindDto::Directory);
    let plan = runtime
        .preview_transfer(TransferPreviewRequest {
            destination_browse: None,
            ticket_ids: vec![tickets[0].id.clone()],
            action: TransferAction::Copy,
            destination_directory: String::new(),
            destination_entry: Some(row.entry_ref.clone()),
            new_name: None,
            new_names: Default::default(),
            keep_both: vec![],
            overwrite: vec![],
            skip: vec![],
        })
        .unwrap();
    assert_eq!(
        plan.destination_directory,
        normalize_path(&destination.canonicalize().unwrap())
    );

    runtime
        .start_enumeration(BrowseStartEnumerationRequest {
            session_id: browse.session_id.clone(),
            request_id: "external-destination-refresh".into(),
            path_ref: browse.root_path_ref,
            page_size: 64,
            query: Default::default(),
        })
        .unwrap();
    let stale = runtime.preview_transfer(TransferPreviewRequest {
        destination_browse: None,
        ticket_ids: vec![tickets[0].id.clone()],
        action: TransferAction::Copy,
        destination_directory: String::new(),
        destination_entry: Some(row.entry_ref.clone()),
        new_name: None,
        new_names: Default::default(),
        keep_both: vec![],
        overwrite: vec![],
        skip: vec![],
    });
    assert!(stale.is_err());
    runtime.dispose();
}

fn preview_named(
    runtime: &FileWorkspaceRuntime,
    ids: Vec<String>,
    target: &Path,
    action: TransferAction,
    new_name: Option<&str>,
) -> TransferPreview {
    runtime
        .preview_transfer(TransferPreviewRequest {
            destination_browse: None,
            ticket_ids: ids,
            action,
            destination_directory: normalize_path(target),
            destination_entry: None,
            new_name: new_name.map(str::to_string),
            new_names: Default::default(),
            keep_both: vec![],
            overwrite: vec![],
            skip: vec![],
        })
        .unwrap()
}

pub(super) fn capture_named(
    runtime: &FileWorkspaceRuntime,
    directory: &Path,
    name: &str,
) -> TransferTicket {
    let browse = runtime
        .open_browse(BrowseOpenRequest {
            platform: if cfg!(windows) {
                WorkspacePlatform::Windows
            } else {
                WorkspacePlatform::Macos
            },
            routing_hint: normalize_path(directory),
            display_hint: None,
            global_entry_id: None,
        })
        .unwrap();
    let page = runtime
        .start_enumeration(BrowseStartEnumerationRequest {
            session_id: browse.session_id.clone(),
            request_id: format!("capture-{name}"),
            path_ref: browse.root_path_ref,
            page_size: 64,
            query: Default::default(),
        })
        .unwrap();
    let reference = match page
        .entries
        .into_iter()
        .find(|entry| entry.name == name)
        .unwrap_or_else(|| panic!("fixture entry {name:?} was not enumerated"))
        .entry_ref
    {
        crate::file_workspace::BrowseEntryRef::Ephemeral {
            browse_session_id,
            entry_id,
        } => EntryRef::Ephemeral {
            browse_session_id,
            entry_id,
        },
    };
    let ticket = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![reference],
            selection: None,
            release_ids: vec![],
            external_paths: vec![],
        })
        .unwrap()
        .remove(0);
    runtime
        .dispose_browse(BrowseSessionRequest {
            session_id: browse.session_id,
        })
        .unwrap();
    ticket
}

fn fixture_file_hash(path: &Path) -> blake3::Hash {
    blake3::hash(&fs::read(path).unwrap())
}

#[test]
fn interrupted_system_trash_needs_a_persisted_handoff_and_absent_source() {
    for (committed, reappeared) in [(true, true), (true, false), (false, false)] {
        let mut f = Fixture::unindexed();
        let request = ExecuteMovesRequest {
            operations: vec![OperationPreviewRequest {
                id: "shell-reopen".into(),
                file_id: f.id.clone(),
                operation_type: "move_to_system_trash".into(),
                source_path: normalize_path(&f.source),
                target_path: "System Trash".into(),
                old_name: "original.txt".into(),
                new_name: "original.txt".into(),
                is_executable: Some(true),
            }],
        };
        persist_pending_operation_journal(&f.db, &request, "shell-reopen", "1").unwrap();
        // Exercise journal recovery without touching the user's actual trash.
        let retained = f.root.join("retained.txt");
        fs::rename(&f.source, &retained).unwrap();
        if committed {
            let mut log = f.db.get_pending_operation_logs().unwrap().remove(0);
            log.operation_phase = "target_committed".into();
            f.db.update_operation_phase(&log).unwrap();
        }
        if reappeared {
            fs::rename(&retained, &f.source).unwrap();
        }
        drop(f.db);
        f.db = Database::open(f.root.join("fixture.sqlite3")).unwrap();
        assert_eq!(reconcile_pending_operation_journal(&f.db).unwrap(), 1);
        assert_eq!(reconcile_pending_operation_journal(&f.db).unwrap(), 0);
        let log = f.db.get_operation_logs(Some(1)).unwrap().remove(0);
        if committed && !reappeared {
            assert_eq!(log.status, "success");
            assert_eq!(log.restore_status, "unavailable");
        } else {
            assert_eq!(log.status, "manual_review");
            assert_eq!(log.restore_status, "manual_review");
            assert_ne!(log.operation_phase, "rolled_back");
        }
        assert!(!log.can_undo && !log.can_restore);
        assert_eq!(
            fs::read(if reappeared { &f.source } else { &retained }).unwrap(),
            b"owned fixture"
        );
        f.finish();
    }
}

#[test]
fn interrupted_create_path_write_keeps_the_committed_file_or_folder_for_review() {
    for action in [TransferAction::CreateFile, TransferAction::CreateDirectory] {
        let f = Fixture::new();
        let runtime = runtime(&f);
        let target = f.root.join("new-entry");
        let directory = matches!(action, TransferAction::CreateDirectory);
        let plan = runtime
            .preview_transfer(TransferPreviewRequest {
                destination_browse: None,
                ticket_ids: vec![],
                action,
                destination_directory: normalize_path(&f.root),
                destination_entry: None,
                new_name: Some("new-entry".into()),
                new_names: Default::default(),
                keep_both: vec![],
                overwrite: vec![],
                skip: vec![],
            })
            .unwrap();
        let request = runtime
            .take_transfer(TransferExecuteRequest {
                preview_id: plan.id,
                confirmed: true,
            })
            .unwrap();
        rusqlite::Connection::open(f.root.join("fixture.sqlite3"))
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER reject_created_path BEFORE UPDATE OF path_before ON operation_logs
             WHEN NEW.status='pending'
             BEGIN SELECT RAISE(ABORT, 'injected path persistence failure'); END;",
            )
            .unwrap();
        let result = execute_moves_with_persistence(&f.db, request).unwrap();
        assert_eq!(result.logs[0].status, "manual_review");
        assert!(if directory {
            target.is_dir()
        } else {
            target.is_file()
        });
        let log = f.db.get_operation_logs(Some(1)).unwrap().remove(0);
        assert_eq!(log.operation_phase, "target_committed");
        assert_eq!(log.status, "manual_review");
        assert!(!log.can_undo && !log.can_restore);
        assert!(log.source_claim_path.is_none());
        assert_eq!(reconcile_pending_operation_journal(&f.db).unwrap(), 0);
        runtime.dispose();
        drop(runtime);
        f.finish();
    }
}

#[test]
fn fl24_create_folder_uses_preview_confirm_and_non_restorable_journal() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let folder = f.root.join("created-folder");
    let request = |name: &str| TransferPreviewRequest {
        destination_browse: None,
        ticket_ids: vec![],
        action: TransferAction::CreateDirectory,
        destination_directory: normalize_path(&f.root),
        destination_entry: None,
        new_name: Some(name.into()),
        new_names: Default::default(),
        keep_both: vec![],
        overwrite: vec![],
        skip: vec![],
    };
    let plan = runtime.preview_transfer(request("created-folder")).unwrap();
    assert_eq!(plan.rows.len(), 1);
    assert_eq!(
        plan.rows[0]
            .preview
            .as_ref()
            .map(|preview| preview.operation_type.as_str()),
        Some("create_directory")
    );
    assert!(!folder.exists(), "Preview must not create the folder");

    let execution = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap();
    let result = execute_moves_with_persistence(&f.db, execution).unwrap();
    assert_eq!(result.logs.len(), 1);
    assert_eq!(result.logs[0].operation_type, "create_directory");
    assert_eq!(result.logs[0].status, "success");
    assert!(!result.logs[0].can_restore);
    assert!(folder.is_dir());
    let journal = f.db.get_operation_logs(Some(10)).unwrap();
    assert_eq!(journal.len(), 1);
    assert_eq!(journal[0].operation_type, "create_directory");
    assert_eq!(journal[0].operation_phase, "completed");
    assert!(!journal[0].can_restore);

    // An already present destination is rejected before a preview is issued.
    let conflict = runtime.preview_transfer(request("created-folder")).unwrap();
    assert_eq!(
        conflict.rows[0].error.as_deref(),
        Some("transfer_target_exists")
    );

    // A destination created after the preview cannot be replaced on confirm.
    let late_folder = f.root.join("late-conflict");
    let late_plan = runtime.preview_transfer(request("late-conflict")).unwrap();
    fs::create_dir(&late_folder).unwrap();
    assert!(runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: late_plan.id,
            confirmed: true,
        })
        .is_err());
    assert!(late_folder.is_dir());
    assert_eq!(fs::read_dir(&late_folder).unwrap().count(), 0);
    assert_eq!(f.db.get_operation_logs(Some(10)).unwrap().len(), 1);
    runtime.dispose();
}

#[test]
fn fl25_create_empty_file_uses_preview_confirm_and_never_overwrites() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let path = f.root.join("created-empty.txt");
    let request = |name: &str| TransferPreviewRequest {
        destination_browse: None,
        ticket_ids: vec![],
        action: TransferAction::CreateFile,
        destination_directory: normalize_path(&f.root),
        destination_entry: None,
        new_name: Some(name.into()),
        new_names: Default::default(),
        keep_both: vec![],
        overwrite: vec![],
        skip: vec![],
    };

    let plan = runtime
        .preview_transfer(request("created-empty.txt"))
        .unwrap();
    assert_eq!(plan.rows.len(), 1);
    assert_eq!(
        plan.rows[0]
            .preview
            .as_ref()
            .map(|preview| preview.operation_type.as_str()),
        Some("create_file")
    );
    assert!(!path.exists(), "Preview must not create the file");

    let execution = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap();
    let result = execute_moves_with_persistence(&f.db, execution).unwrap();
    assert_eq!(result.logs.len(), 1);
    assert_eq!(result.logs[0].operation_type, "create_file");
    assert_eq!(result.logs[0].status, "success");
    assert!(!result.logs[0].can_restore);
    assert_eq!(fs::read(&path).unwrap(), b"");

    let existing = f.root.join("existing.txt");
    fs::write(&existing, b"keep these bytes").unwrap();
    let conflict = runtime.preview_transfer(request("existing.txt")).unwrap();
    assert_eq!(
        conflict.rows[0].error.as_deref(),
        Some("transfer_target_exists")
    );
    assert_eq!(fs::read(&existing).unwrap(), b"keep these bytes");

    let late_plan = runtime
        .preview_transfer(request("late-created.txt"))
        .unwrap();
    let late_target = f.root.join("late-created.txt");
    fs::write(&late_target, b"arrived after preview").unwrap();
    assert!(runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: late_plan.id,
            confirmed: true,
        })
        .is_err());
    assert_eq!(fs::read(&late_target).unwrap(), b"arrived after preview");
    runtime.dispose();
}

#[test]
fn fl24_folder_rename_conflict_and_restore_preserve_fixture_bytes() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let source = f.root.join("source-folder");
    let payload = source.join("nested").join("payload.bin");
    fs::create_dir_all(payload.parent().unwrap()).unwrap();
    fs::write(&payload, b"directory fixture bytes").unwrap();
    let original_hash = fixture_file_hash(&payload);
    let rename_ticket = capture_named(&runtime, &f.root, "source-folder");

    let conflicting_target = f.root.join("renamed-folder");
    fs::create_dir(&conflicting_target).unwrap();
    let conflict = preview_named(
        &runtime,
        vec![rename_ticket.id.clone()],
        &f.root,
        TransferAction::Rename,
        Some("renamed-folder"),
    );
    assert_eq!(
        conflict.rows[0].error.as_deref(),
        Some("transfer_target_exists")
    );
    fs::remove_dir(&conflicting_target).unwrap();

    let rename_plan = preview_named(
        &runtime,
        vec![rename_ticket.id.clone()],
        &f.root,
        TransferAction::Rename,
        Some("renamed-folder"),
    );
    assert!(
        rename_plan.rows[0].error.is_none(),
        "unexpected rename preview error: {:?}",
        rename_plan.rows[0].error
    );
    assert_eq!(
        rename_plan.rows[0].preview.as_ref().unwrap().operation_type,
        "rename"
    );
    let renamed = f.root.join("renamed-folder");
    let renamed_result = execute_moves_with_persistence(
        &f.db,
        runtime
            .take_transfer(TransferExecuteRequest {
                preview_id: rename_plan.id,
                confirmed: true,
            })
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        renamed_result.logs[0].status, "success",
        "rename failed: {:?}",
        renamed_result.logs[0].error_message
    );
    assert!(renamed_result.logs[0].can_restore);
    let renamed_payload = renamed.join("nested").join("payload.bin");
    assert_eq!(fixture_file_hash(&renamed_payload), original_hash);
    let restored_rename = restore_moves_with_persistence(
        &f.db,
        RestoreMovesRequest {
            logs: renamed_result.logs,
        },
    )
    .unwrap();
    assert_eq!(restored_rename.logs[0].restore_status, "restored");
    assert_eq!(fixture_file_hash(&payload), original_hash);
    runtime.dispose();
}

#[test]
fn fl24_batch_rename_uses_ticket_identity_and_journal_restore() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let second = f.source.parent().unwrap().join("second.txt");
    fs::write(&second, b"second fixture bytes").unwrap();
    let parent = f.source.parent().unwrap();
    let first_ticket = capture_named(&runtime, parent, "original.txt");
    let second_ticket = capture_named(&runtime, parent, "second.txt");
    let names = std::collections::HashMap::from([
        (first_ticket.id.clone(), "renamed-first.txt".to_string()),
        (second_ticket.id.clone(), "renamed-second.txt".to_string()),
    ]);
    let plan = runtime
        .preview_transfer(TransferPreviewRequest {
            destination_browse: None,
            ticket_ids: vec![first_ticket.id.clone(), second_ticket.id.clone()],
            action: TransferAction::Rename,
            destination_directory: normalize_path(parent),
            destination_entry: None,
            new_name: None,
            new_names: names,
            keep_both: vec![],
            overwrite: vec![],
            skip: vec![],
        })
        .unwrap();
    assert_eq!(plan.rows.len(), 2);
    assert!(plan.rows.iter().all(|row| row.error.is_none()));
    assert!(plan.rows.iter().all(|row| row
        .preview
        .as_ref()
        .is_some_and(|preview| preview.operation_type == "rename")));

    let result = execute_moves_with_persistence(
        &f.db,
        runtime
            .take_transfer(TransferExecuteRequest {
                preview_id: plan.id,
                confirmed: true,
            })
            .unwrap(),
    )
    .unwrap();
    assert_eq!(result.logs.len(), 2);
    assert!(result
        .logs
        .iter()
        .all(|log| log.status == "success" && log.can_restore));
    assert!(!f.source.exists());
    assert!(!second.exists());
    assert_eq!(
        fs::read(parent.join("renamed-first.txt")).unwrap(),
        b"owned fixture"
    );
    assert_eq!(
        fs::read(parent.join("renamed-second.txt")).unwrap(),
        b"second fixture bytes"
    );

    let restored =
        restore_moves_with_persistence(&f.db, RestoreMovesRequest { logs: result.logs }).unwrap();
    assert_eq!(restored.logs.len(), 2);
    assert!(restored
        .logs
        .iter()
        .all(|log| log.restore_status == "restored"));
    assert_eq!(fs::read(&f.source).unwrap(), b"owned fixture");
    assert_eq!(fs::read(&second).unwrap(), b"second fixture bytes");
    runtime.dispose();
}

#[test]
fn fl24_stale_folder_identity_cannot_be_renamed_after_external_path_change() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let folder = f.root.join("stale-folder");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("content.txt"), b"unchanged fixture").unwrap();
    let ticket = capture_named(&runtime, &f.root, "stale-folder");
    fs::rename(&folder, f.root.join("moved-folder")).unwrap();

    let stale = preview_named(
        &runtime,
        vec![ticket.id],
        &f.root,
        TransferAction::Rename,
        Some("replacement-folder"),
    );
    assert!(matches!(
        stale.rows[0].error.as_deref(),
        Some("transfer_source_changed" | "source_missing")
    ));
    assert!(!f.root.join("replacement-folder").exists());
    runtime.dispose();
}

#[test]
fn fl24_folder_safe_trash_restores_from_journal_and_preserves_hash() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let folder = f.root.join("trash-folder");
    let payload = folder.join("nested").join("content.bin");
    fs::create_dir_all(payload.parent().unwrap()).unwrap();
    fs::write(&payload, b"trash restore fixture").unwrap();
    let expected_hash = fixture_file_hash(&payload);
    let ticket = capture_named(&runtime, &f.root, "trash-folder");
    let plan = preview_named(
        &runtime,
        vec![ticket.id],
        &f.root,
        TransferAction::Trash,
        None,
    );
    assert!(plan.rows[0].error.is_none(), "{:?}", plan.rows[0].error);
    let result = execute_moves_with_persistence(
        &f.db,
        runtime
            .take_transfer(TransferExecuteRequest {
                preview_id: plan.id,
                confirmed: true,
            })
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        result.logs[0].status, "success",
        "Safe Trash failed: {:?}",
        result.logs[0].error_message
    );
    assert!(!folder.exists());
    let trashed = Path::new(&result.logs[0].path_after)
        .join("nested")
        .join("content.bin");
    assert_eq!(fixture_file_hash(&trashed), expected_hash);
    assert!(result.logs[0].can_restore);
    let restored =
        restore_moves_with_persistence(&f.db, RestoreMovesRequest { logs: result.logs }).unwrap();
    assert_eq!(restored.logs[0].restore_status, "restored");
    assert_eq!(fixture_file_hash(&payload), expected_hash);
    assert_eq!(fs::read(&payload).unwrap(), b"trash restore fixture");
    runtime.dispose();
}

#[test]
fn fl24_legacy_safe_trash_path_restores_after_database_reopen() {
    let mut f = Fixture::new();
    let runtime = runtime(&f);
    let folder = f.root.join("legacy-trash-folder");
    let payload = folder.join("nested").join("content.bin");
    fs::create_dir_all(payload.parent().unwrap()).unwrap();
    fs::write(&payload, b"legacy Safe Trash restore fixture").unwrap();
    let expected_hash = fixture_file_hash(&payload);
    let ticket = capture_named(&runtime, &f.root, "legacy-trash-folder");
    let plan = preview_named(
        &runtime,
        vec![ticket.id],
        &f.root,
        TransferAction::Trash,
        None,
    );
    assert!(plan.rows[0].error.is_none(), "{:?}", plan.rows[0].error);
    let moved = execute_moves_with_persistence(
        &f.db,
        runtime
            .take_transfer(TransferExecuteRequest {
                preview_id: plan.id,
                confirmed: true,
            })
            .unwrap(),
    )
    .unwrap();
    assert_eq!(moved.logs[0].status, "success");
    assert!(moved.logs[0].path_after.contains(".fylura-trash"));

    let current_root = f.root.join(".fylura-trash");
    let legacy_root = f.root.join(".zen-canvas-trash");
    fs::rename(&current_root, &legacy_root).unwrap();
    let historical_trash_path = moved.logs[0]
        .path_after
        .replace(".fylura-trash", ".zen-canvas-trash");
    f.db.conn()
        .unwrap()
        .execute(
            "UPDATE operation_logs SET path_after = ?1 WHERE id = ?2",
            rusqlite::params![historical_trash_path, moved.logs[0].id],
        )
        .unwrap();
    runtime.dispose();
    drop(runtime);
    drop(f.db);
    f.db = Database::open(f.root.join("fixture.sqlite3")).unwrap();
    let history =
        f.db.get_restorable_operation_logs_by_ids(std::slice::from_ref(&moved.logs[0].id))
            .unwrap();
    assert_eq!(history[0].path_after, historical_trash_path);
    let restored =
        restore_moves_with_persistence(&f.db, RestoreMovesRequest { logs: history }).unwrap();
    assert_eq!(restored.logs[0].restore_status, "restored");
    assert_eq!(fixture_file_hash(&payload), expected_hash);
    assert_eq!(
        fs::read(&payload).unwrap(),
        b"legacy Safe Trash restore fixture"
    );
    f.finish();
}

#[test]
fn fl24_safe_trash_sources_and_destinations_are_reserved_for_history_restore() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let trash_root = f.root.join(".fylura-trash");
    fs::create_dir_all(&trash_root).unwrap();
    let trashed_path = trash_root.join("protected-item.txt");
    fs::write(&trashed_path, b"journal-owned bytes").unwrap();
    let trashed_ticket = capture_named(&runtime, &trash_root, "protected-item.txt");

    for action in [
        TransferAction::Copy,
        TransferAction::Move,
        TransferAction::Trash,
    ] {
        let plan = preview(
            &runtime,
            vec![trashed_ticket.id.clone()],
            &f.root,
            action,
            vec![],
            vec![],
        );
        assert!(
            plan.rows[0]
                .error
                .as_deref()
                .is_some_and(|error| error.to_ascii_lowercase().contains("protected")),
            "{action:?} must reject a Safe Trash source during Preview: {:?}",
            plan.rows[0].error
        );
    }
    let rename = preview_named(
        &runtime,
        vec![trashed_ticket.id],
        &trash_root,
        TransferAction::Rename,
        Some("renamed-item.txt"),
    );
    assert!(
        rename.rows[0]
            .error
            .as_deref()
            .is_some_and(|error| error.to_ascii_lowercase().contains("protected")),
        "Safe Trash rename preview should fail with a protected-path reason: {:?}",
        rename.rows[0].error
    );
    let trash_folder_ticket = capture_named(&runtime, &f.root, ".fylura-trash");
    let rename_trash_root = preview_named(
        &runtime,
        vec![trash_folder_ticket.id],
        &f.root,
        TransferAction::Rename,
        Some("renamed-trash"),
    );
    assert!(
        rename_trash_root.rows[0]
            .error
            .as_deref()
            .is_some_and(|error| error.to_ascii_lowercase().contains("protected")),
        "Safe Trash root rename preview should fail with a protected-path reason: {:?}",
        rename_trash_root.rows[0].error
    );
    assert!(trash_root.is_dir());
    assert_eq!(fs::read(&trashed_path).unwrap(), b"journal-owned bytes");

    let regular_ticket = capture(&runtime, &f).remove(0);
    let destination_preview = runtime
        .preview_transfer(TransferPreviewRequest {
            destination_browse: None,
            ticket_ids: vec![regular_ticket.id],
            action: TransferAction::Copy,
            destination_directory: normalize_path(&trash_root),
            destination_entry: None,
            new_name: None,
            new_names: Default::default(),
            keep_both: vec![],
            overwrite: vec![],
            skip: vec![],
        })
        .unwrap();
    assert!(destination_preview.rows[0]
        .error
        .as_deref()
        .is_some_and(|error| error.to_ascii_lowercase().contains("protected")));

    let create_error = runtime
        .preview_transfer(TransferPreviewRequest {
            destination_browse: None,
            ticket_ids: vec![],
            action: TransferAction::CreateDirectory,
            destination_directory: normalize_path(&trash_root),
            destination_entry: None,
            new_name: Some("child".into()),
            new_names: Default::default(),
            keep_both: vec![],
            overwrite: vec![],
            skip: vec![],
        })
        .err()
        .unwrap();
    assert!(create_error.to_ascii_lowercase().contains("protected"));
    assert_eq!(fs::read(&trashed_path).unwrap(), b"journal-owned bytes");
    runtime.dispose();
}

#[cfg(windows)]
#[test]
fn fl24_windows_extended_prefix_is_allowed_without_allowing_wildcards() {
    assert!(validate_cleanup_path_syntax(Path::new(r"\\?\D:\fixtures\ordinary-folder")).is_ok());
    assert!(validate_cleanup_path_syntax(Path::new(r"\\?\D:\fixtures\wild?card-folder")).is_err());
}

#[test]
fn clipboard_reuse_checks_original_ticket_identity_and_does_not_capture_a_replacement() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let tickets = capture(&runtime, &f);
    let ids = tickets
        .iter()
        .map(|ticket| ticket.id.clone())
        .collect::<Vec<_>>();
    let paths = tickets
        .iter()
        .map(|ticket| ticket.path.clone())
        .collect::<Vec<_>>();
    assert!(runtime
        .clipboard_owned_tickets(&ids, &paths)
        .unwrap()
        .is_some());
    assert!(runtime
        .clipboard_owned_tickets(&ids, &[normalize_path(&f.root.join("other.txt"))])
        .unwrap()
        .is_none());
    let original = PathBuf::from(&tickets[0].path);
    let moved = original.with_extension("old-copy");
    fs::rename(&original, &moved).unwrap();
    fs::write(&original, b"replacement").unwrap();
    assert!(runtime
        .clipboard_owned_tickets(&ids, &paths)
        .err()
        .unwrap()
        .contains("source_changed"));
    assert!(runtime
        .clipboard_transfer_paths(&ids)
        .unwrap_err()
        .contains("source_changed"));
}

#[test]
fn transfer_destination_browse_binding_rejects_another_directory_or_rebound_root() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let tickets = capture(&runtime, &f);
    let destination = f.root.join("bound-device");
    let other = f.root.join("other-device");
    fs::create_dir(&destination).unwrap();
    fs::create_dir(&other).unwrap();
    let browse = runtime
        .open_browse(BrowseOpenRequest {
            platform: if cfg!(windows) {
                WorkspacePlatform::Windows
            } else {
                WorkspacePlatform::Macos
            },
            routing_hint: normalize_path(&destination),
            display_hint: None,
            global_entry_id: None,
        })
        .unwrap();
    let request = |path: &Path| TransferPreviewRequest {
        ticket_ids: tickets.iter().map(|ticket| ticket.id.clone()).collect(),
        action: TransferAction::Copy,
        destination_directory: normalize_path(path),
        destination_entry: None,
        destination_browse: Some(TransferBrowseDestination {
            sync_source: None,
            session_id: browse.session_id.clone(),
            path_ref: browse.root_path_ref.clone(),
        }),
        new_name: None,
        new_names: Default::default(),
        keep_both: vec![],
        overwrite: vec![],
        skip: vec![],
    };
    let mut overlap = request(&destination);
    overlap.destination_browse.as_mut().unwrap().sync_source = Some(SyncSourceDirectory {
        session_id: browse.session_id.clone(),
        path_ref: browse.root_path_ref.clone(),
        folder: None,
    });
    assert!(runtime
        .preview_transfer(overlap)
        .err()
        .unwrap()
        .contains("transfer_directory_into_itself"));
    assert!(runtime.preview_transfer(request(&destination)).is_ok());
    assert!(runtime
        .preview_transfer(request(&other))
        .err()
        .unwrap()
        .contains("destination_changed"));
    let retained = f.root.join("disconnected-device");
    fs::rename(&destination, retained).unwrap();
    fs::create_dir(&destination).unwrap();
    assert!(runtime
        .preview_transfer(request(&destination))
        .err()
        .unwrap()
        .contains("directory_unavailable"));
    assert_eq!(fs::read_dir(&destination).unwrap().count(), 0);
}

mod background;
mod conflicts;
mod duplicate_review;

#[test]
fn s06_batch_rename_refuses_dependencies_before_consent() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let parent = f.source.parent().unwrap();
    let names = ["original.txt", "second.txt", "third.txt"];
    for name in &names[1..] {
        fs::write(parent.join(name), name.as_bytes()).unwrap();
    }
    let tickets = names.map(|name| capture_named(&runtime, parent, name));
    for targets in [
        ["second.txt", "original.txt", "new.txt"],
        ["second.txt", "third.txt", "original.txt"],
        ["SECOND.txt", "new.txt", "other.txt"],
        ["Café.txt", "Cafe\u{301}.txt", "other.txt"],
        ["ORIGINAL.txt", "new.txt", "other.txt"],
        ["result.txt", "RESULT.txt", "unique.txt"],
    ] {
        let result = runtime.preview_transfer(TransferPreviewRequest {
            destination_browse: None,
            ticket_ids: tickets.iter().map(|ticket| ticket.id.clone()).collect(),
            action: TransferAction::Rename,
            destination_directory: normalize_path(parent),
            destination_entry: None,
            new_name: None,
            new_names: tickets
                .iter()
                .zip(targets)
                .map(|(ticket, name)| (ticket.id.clone(), name.to_string()))
                .collect(),
            keep_both: vec![],
            overwrite: vec![],
            skip: vec![],
        });
        #[cfg(windows)]
        if targets[0] == "ORIGINAL.txt"
            && crate::fs_safety::case_alias(&f.source, &parent.join("ORIGINAL.txt"))
        {
            let preview = result.unwrap();
            assert_eq!(preview.rows.len(), 3);
            assert!(preview
                .rows
                .iter()
                .all(|r| r.error.is_none() && r.preview.is_some()));
            continue;
        }
        assert_eq!(result.err().as_deref(), Some("transfer_target_exists"));
    }
    assert_eq!(fs::read(&f.source).unwrap(), b"owned fixture");
    runtime.dispose();
}

#[test]
fn s06_batch_rename_rejects_parent_with_child() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let parent = f.source.parent().unwrap();
    let folder = parent.join("folder");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("child.txt"), b"untouched").unwrap();
    let parent_ticket = capture_named(&runtime, parent, "folder");
    let child_ticket = capture_named(&runtime, &folder, "child.txt");
    let request = TransferPreviewRequest {
        destination_browse: None,
        ticket_ids: vec![parent_ticket.id.clone(), child_ticket.id.clone()],
        action: TransferAction::Rename,
        destination_directory: normalize_path(parent),
        destination_entry: None,
        new_name: None,
        new_names: std::collections::HashMap::from([
            (parent_ticket.id, "new-folder".to_string()),
            (child_ticket.id, "new-child.txt".to_string()),
        ]),
        keep_both: vec![],
        overwrite: vec![],
        skip: vec![],
    };
    assert_eq!(
        runtime.preview_transfer(request).err().as_deref(),
        Some("transfer_rename_same_directory_required")
    );
    assert_eq!(fs::read(folder.join("child.txt")).unwrap(), b"untouched");
    runtime.dispose();
}

#[test]
#[ignore = "Real 500-item Transfer, History and Restore qualification"]
fn s06_full_rename_batch_round_trip() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let parent = f.source.parent().unwrap();
    let paths: Vec<_> = (0..500)
        .map(|n| {
            let path = parent.join(format!("item-{n:03}.txt"));
            fs::write(&path, n.to_string()).unwrap();
            normalize_path(&path)
        })
        .collect();
    let execution = reviewed_rename_batch(&runtime, parent, &paths);
    let result = execute_moves_with_persistence(&f.db, execution).unwrap();
    assert_eq!(result.logs.len(), 500);
    assert!(result
        .logs
        .iter()
        .all(|l| l.status == "success" && l.can_restore));
    runtime.dispose();
    let logs = f.db.get_operation_logs(Some(500)).unwrap();
    assert_eq!(logs.len(), 500);
    for n in 0..500 {
        assert_eq!(
            fs::read_to_string(parent.join(format!("done-item-{n:03}.txt"))).unwrap(),
            n.to_string()
        );
    }
    let restored = restore_moves_with_persistence(&f.db, RestoreMovesRequest { logs }).unwrap();
    assert_eq!(restored.logs.len(), 500);
    assert!(restored.logs.iter().all(|l| l.restore_status == "restored"));
    for (n, path) in paths.iter().enumerate() {
        assert_eq!(fs::read_to_string(path).unwrap(), n.to_string());
    }
}

fn reviewed_rename_batch(
    runtime: &FileWorkspaceRuntime,
    parent: &Path,
    paths: &[String],
) -> ExecuteMovesRequest {
    let mut tickets = Vec::new();
    let _preview = rename_probe::span(rename_probe::Phase::Preview);
    for part in paths.chunks(250) {
        tickets.extend(
            runtime
                .capture_transfer(CaptureRequest {
                    refs: vec![],
                    selection: None,
                    release_ids: vec![],
                    external_paths: part.to_vec(),
                })
                .unwrap(),
        );
    }
    assert_eq!(tickets.len(), paths.len());
    let plan = runtime
        .preview_transfer(TransferPreviewRequest {
            ticket_ids: tickets.iter().map(|t| t.id.clone()).collect(),
            action: TransferAction::Rename,
            destination_directory: normalize_path(parent),
            destination_entry: None,
            destination_browse: None,
            new_name: None,
            new_names: tickets
                .iter()
                .map(|t| (t.id.clone(), format!("done-{}", t.name)))
                .collect(),
            keep_both: vec![],
            overwrite: vec![],
            skip: vec![],
        })
        .unwrap();
    assert_eq!(plan.rows.len(), paths.len());
    assert!(plan
        .rows
        .iter()
        .all(|r| r.error.is_none() && r.preview.is_some()));
    runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap()
}

#[test]
#[ignore = "Real 10000-item qualification with 500-item consent units and cancellation"]
fn s06_ten_thousand_rename_and_restore() {
    profile_rename(10_000);
}

#[test]
#[ignore = "Two independent 500-item runs with cancellation and restore"]
fn s06_profile_500() {
    profile_rename(500);
    profile_rename(500);
}

fn profile_rename(count: usize) {
    struct CancelAtTen(Arc<AtomicBool>);
    impl OperationProgressEmitter for CancelAtTen {
        fn emit_progress(&self, payload: OperationProgressPayload) {
            if payload.processed >= 10 {
                self.0.store(true, Ordering::Relaxed);
            }
        }
    }
    let f = Fixture::new();
    let parent = f.source.parent().unwrap();
    let paths: Vec<_> = (0..count)
        .map(|n| {
            let path = parent.join(format!("item-{n:05}.txt"));
            fs::write(&path, n.to_string()).unwrap();
            normalize_path(&path)
        })
        .collect();
    let mut batches = Vec::new();
    for (index, part) in paths.chunks(500).enumerate() {
        let profile = rename_probe::batch("execute", index);
        let start = std::time::Instant::now();
        let rt = runtime(&f);
        let request = reviewed_rename_batch(&rt, parent, part);
        let mut logs = if index == 0 {
            let flag = Arc::new(AtomicBool::new(false));
            execute_moves_with_persistence_with_progress(
                &f.db,
                request,
                flag.clone(),
                &CancelAtTen(flag),
            )
            .unwrap()
            .logs
        } else {
            execute_moves_with_persistence(&f.db, request).unwrap().logs
        };
        assert_eq!(logs.len(), 500);
        rt.dispose();
        let mut retried = 0;
        if index == 0 {
            let ids = logs.iter().map(|l| l.id.clone()).collect::<Vec<_>>();
            let recorded = f.db.get_operation_logs_by_ids(&ids).unwrap();
            assert_eq!(recorded.len(), 500);
            assert_eq!(
                recorded.iter().filter(|l| l.status == "skipped").count(),
                490
            );
            logs.retain(|l| l.status == "success");
            assert_eq!(logs.len(), 10);
            let remaining = part
                .iter()
                .filter(|p| Path::new(p).exists())
                .cloned()
                .collect::<Vec<_>>();
            assert_eq!(remaining.len(), 490);
            retried = remaining.len();
            let rt = runtime(&f);
            let request = reviewed_rename_batch(&rt, parent, &remaining);
            logs.extend(execute_moves_with_persistence(&f.db, request).unwrap().logs);
            rt.dispose();
        }
        let ids = logs.iter().map(|l| l.id.clone()).collect::<Vec<_>>();
        let recorded = f.db.get_operation_logs_by_ids(&ids).unwrap();
        assert_eq!(recorded.len(), 500);
        assert!(recorded
            .iter()
            .all(|l| l.status == "success" && l.can_restore));
        println!(
            "S06CSV,execute,{index},500,{retried},{}",
            start.elapsed().as_millis()
        );
        profile.report(retried);
        batches.push(ids);
    }
    for (n, path) in paths.iter().enumerate() {
        assert!(!Path::new(path).exists());
        assert_eq!(
            fs::read_to_string(parent.join(format!("done-item-{n:05}.txt"))).unwrap(),
            n.to_string()
        );
    }
    for (index, ids) in batches.iter().enumerate().rev() {
        let profile = rename_probe::batch("restore", index);
        let start = std::time::Instant::now();
        let logs = f.db.get_operation_logs_by_ids(ids).unwrap();
        let restored = restore_moves_with_persistence(&f.db, RestoreMovesRequest { logs }).unwrap();
        assert_eq!(restored.logs.len(), 500);
        assert!(restored.logs.iter().all(|l| l.restore_status == "restored"));
        println!(
            "S06CSV,restore,{index},500,0,{}",
            start.elapsed().as_millis()
        );
        profile.report(0);
    }
    for (n, path) in paths.iter().enumerate() {
        assert_eq!(fs::read_to_string(path).unwrap(), n.to_string());
        assert!(!parent.join(format!("done-item-{n:05}.txt")).exists());
    }
    f.finish();
}

#[test]
fn s08_retry_rechecks_journal_status_identity_and_absent_target() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let parent = f.root.join("retry");
    fs::create_dir(&parent).unwrap();
    let target = parent.join("original.txt");
    let op = OperationPreviewRequest {
        id: "item".into(),
        file_id: f.id.clone(),
        operation_type: "copy".into(),
        source_path: normalize_path(&f.source),
        target_path: normalize_path(&target),
        old_name: "original.txt".into(),
        new_name: "original.txt".into(),
        is_executable: Some(true),
    };
    let mut log = journal::make_operation_log(
        "retry",
        "2026-01-01",
        0,
        &op,
        "failed",
        None,
        op.target_path.clone(),
    );
    journal::apply_source_fingerprint(&mut log, &file_identity_fingerprint(&f.source).unwrap());
    let id = log.id.clone();
    let retry = || {
        runtime.capture_intent(CaptureIntent::Retry {
            retry_log_id: id.clone(),
            action: "copy".into(),
            destination_directory: normalize_path(&parent),
        })
    };
    assert!(retry().is_err());
    log.operation_phase = "rolled_back".into();
    f.db.save_operation_logs("retry", std::slice::from_ref(&log))
        .unwrap();
    assert_eq!(retry().unwrap().len(), 1);
    fs::write(&target, b"already done").unwrap();
    assert!(retry().is_err());
    fs::remove_file(&target).unwrap();
    log.status = "success".into();
    f.db.save_operation_logs("retry", std::slice::from_ref(&log))
        .unwrap();
    assert!(retry().is_err());
    log.status = "failed".into();
    f.db.save_operation_logs("retry", std::slice::from_ref(&log))
        .unwrap();
    fs::rename(&f.source, f.root.join("old")).unwrap();
    fs::write(&f.source, b"owned fixture").unwrap();
    assert!(retry().is_err());
    runtime.dispose();
}

mod replacement_recovery;
#[cfg(windows)]
mod resume;

#[cfg(windows)]
#[test]
fn windows_case_only_browse_folder_round_trip() {
    let f = Fixture::new();
    let runtime = runtime(&f);
    let source = f.root.join("TestFolder");
    let target = f.root.join("TESTFolder");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("payload.txt"), b"payload").unwrap();
    let ticket = capture_named(&runtime, &f.root, "TestFolder");
    let plan = preview_named(
        &runtime,
        vec![ticket.id.clone()],
        &f.root,
        TransferAction::Rename,
        Some("TESTFolder"),
    );
    assert!(plan.rows[0].error.is_none(), "{:?}", plan.rows[0].error);
    let request = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap();
    let result = execute_moves_with_persistence(&f.db, request).unwrap();
    assert_eq!(
        result.logs[0].status, "success",
        "{:?}",
        result.logs[0].error_message
    );
    assert_eq!(
        target.canonicalize().unwrap().file_name(),
        target.file_name()
    );
    let restored =
        restore_moves_with_persistence(&f.db, RestoreMovesRequest { logs: result.logs }).unwrap();
    assert_eq!(restored.restored, 1, "{:?}", restored.logs[0].restore_error);
    assert_eq!(
        source.canonicalize().unwrap().file_name(),
        source.file_name()
    );
    assert_eq!(fs::read(source.join("payload.txt")).unwrap(), b"payload");
    runtime.dispose();
}
