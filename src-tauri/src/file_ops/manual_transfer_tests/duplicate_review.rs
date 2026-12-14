use super::*;
use crate::dedupe::{review::DuplicateReview, run_duplicate_detection, NoopDedupeEventEmitter};
use crate::fs_safety::source_claim::{set_claim_test_hook, ClaimTestPoint};

const CONTENT: &[u8] = b"owned fixture";

// Publish both objects through Managed Scan. A root row alone
// does not establish SourceUID attribution for restore finalization.
fn publish_pair(f: &Fixture, keep: &Path) {
    let entries = [f.source.as_path(), keep].map(|path| {
        let metadata = fs::metadata(path).unwrap();
        crate::db::InsertFileRequest {
            id: normalize_path(path),
            path: normalize_path(path),
            name: path.file_name().unwrap().to_str().unwrap().into(),
            extension: "txt".into(),
            size: metadata.len() as i64,
            mtime: metadata
                .modified()
                .unwrap()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs() as i64,
            ctime: 0,
            is_dir: false,
            state_code: 0,
        }
    });
    let db = &f.db;
    let root = &f.root;
    let root_text = crate::db::scan::normalize_scan_root_path(&root.to_string_lossy());
    let admission = db
        .admit_managed_scan(&crate::db::scan::ScanAdmissionOptions {
            request: crate::db::scan::ManagedScanRequest {
                roots: vec![root_text],
                request_key: Some("pair".to_string()),
                dedupe: false,
            },
            run_id_override: None,
        })
        .unwrap();
    let claimed = db.claim_queued_scan_run(&admission.runs[0].id).unwrap();
    let persisted = db
        .persist_scan_batch(
            &claimed.dto.id,
            claimed.dto.revision,
            claimed.root_revision,
            claimed.session_revision,
            &crate::db::scan::ScanBatchInput {
                entries: &entries,
                errors: &[],
                scanned_files: 2,
                scanned_directories: 0,
                processed_bytes: 2 * CONTENT.len() as i64,
                warnings: 0,
            },
        )
        .unwrap();
    let reconciled = db
        .reconcile_missing(
            &persisted.dto.id,
            persisted.dto.revision,
            persisted.root_revision,
            persisted.session_revision,
        )
        .unwrap();
    db.finalize_scan_run(
        &reconciled.dto.id,
        reconciled.dto.revision,
        reconciled.root_revision,
        reconciled.session_revision,
        &crate::db::scan::ScanFinalizeInput {
            terminal_status: "completed".to_string(),
            error_code: None,
            error_message: None,
            allow_stale_reconciliation: true,
            rule_recovery_succeeded: false,
        },
    )
    .unwrap();
}

fn reviewed_pair(f: &Fixture) -> (PathBuf, ExecuteMovesRequest, DuplicateReview) {
    let keep = f.root.join("keeper.txt");
    fs::write(&keep, CONTENT).unwrap();
    publish_pair(f, &keep);
    run_duplicate_detection(&f.db, &NoopDedupeEventEmitter).unwrap();
    let group =
        f.db.list_duplicate_groups(None, 1)
            .unwrap()
            .groups
            .remove(0);
    let review = serde_json::from_value(serde_json::json!({
        "groupId": group.id, "revision": group.revision,
        "copyFileId": f.id, "keepFileId": normalize_path(&keep)
    }))
    .unwrap();
    let runtime = runtime(f);
    let ticket = capture(&runtime, f).remove(0);
    let plan = preview_named(
        &runtime,
        vec![ticket.id],
        f.source.parent().unwrap(),
        TransferAction::Trash,
        None,
    );
    assert!(plan.rows[0].error.is_none(), "{:?}", plan.rows[0].error);
    let request = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap();
    runtime.dispose();
    (keep, request, review)
}

fn execute_review(
    f: &Fixture,
    request: ExecuteMovesRequest,
    review: &DuplicateReview,
    cancelled: bool,
) -> Result<ExecuteMovesResult, String> {
    execute_moves_with_precondition(
        &f.db,
        request,
        Arc::new(AtomicBool::new(cancelled)),
        &NoopOperationProgressEmitter,
        None,
        None,
        Some(OperationPrecondition::Duplicate(review)),
    )
}

#[test]
fn reviewed_copy_round_trips_across_folders_through_durable_history() {
    let f = Fixture::unindexed();
    let (keep, request, review) = reviewed_pair(&f);
    let key = |path: &Path| {
        crate::fs_safety::capture_physical_identity(path)
            .unwrap()
            .physical_key
            .unwrap()
    };
    let copy_key = key(&f.source);
    let keeper_key = key(&keep);
    assert_ne!(copy_key, keeper_key);
    let result = execute_review(&f, request, &review, false).unwrap();
    let log =
        f.db.get_operation_log_by_id(&result.logs[0].id)
            .unwrap()
            .unwrap();
    assert_eq!(log.status, "success", "{:?}", log.error_message);
    assert!(log.can_restore);
    assert!(!f.source.exists());
    assert_eq!(fs::read(&log.path_after).unwrap(), CONTENT);
    assert_eq!(fs::read(&keep).unwrap(), CONTENT);
    let trash = PathBuf::from(&log.path_after);
    assert_eq!(key(&trash), copy_key);
    assert_eq!(key(&keep), keeper_key);
    let restored =
        restore_moves_with_persistence(&f.db, RestoreMovesRequest { logs: vec![log] }).unwrap();
    assert_eq!(
        restored.logs[0].restore_status, "restored",
        "{:?}",
        restored.logs[0].restore_error
    );
    let durable =
        f.db.get_operation_log_by_id(&restored.logs[0].id)
            .unwrap()
            .unwrap();
    assert_eq!(durable.restore_status, "restored");
    assert!(!trash.exists());
    assert_eq!(key(&f.source), copy_key);
    assert_eq!(key(&keep), keeper_key);
    assert_eq!(fs::read(&f.source).unwrap(), CONTENT);
    assert_eq!(fs::read(keep).unwrap(), CONTENT);
    f.finish();
}

fn rewrite_preserving_mtime(path: &Path) {
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    fs::write(path, b"other fixture").unwrap();
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
}

#[test]
fn keeper_replaced_after_journal_prepare_blocks_the_move_even_with_identical_bytes() {
    let f = Fixture::unindexed();
    let (keep, request, review) = reviewed_pair(&f);
    set_claim_test_hook(Some(|point, source, _| {
        if point == ClaimTestPoint::AfterJournalPreparedBeforeClaim {
            let keeper = source
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("keeper.txt");
            let modified = fs::metadata(&keeper).unwrap().modified().unwrap();
            fs::rename(&keeper, keeper.with_extension("saved")).unwrap();
            fs::write(&keeper, CONTENT).unwrap();
            fs::File::options()
                .write(true)
                .open(&keeper)
                .unwrap()
                .set_modified(modified)
                .unwrap();
        }
    }));
    let result = execute_review(&f, request, &review, false);
    set_claim_test_hook(None);
    let log = result.unwrap().logs.remove(0);
    assert_eq!(log.status, "failed");
    assert!(log
        .error_message
        .unwrap()
        .contains("duplicate_review_stale"));
    assert_eq!(fs::read(&f.source).unwrap(), CONTENT);
    assert_eq!(fs::read(keep.with_extension("saved")).unwrap(), CONTENT);
    assert_eq!(fs::read(keep).unwrap(), CONTENT);
    f.finish();
}

#[test]
fn duplicate_review_rejects_changed_missing_linked_stale_and_cancelled_pairs() {
    for case in ["keeper", "missing", "copy", "hardlink", "stale", "cancel"] {
        let f = Fixture::unindexed();
        let (keep, request, review) = reviewed_pair(&f);
        match case {
            "keeper" => rewrite_preserving_mtime(&keep),
            "missing" => fs::remove_file(&keep).unwrap(),
            "copy" => rewrite_preserving_mtime(&f.source),
            "hardlink" => fs::hard_link(&keep, f.root.join("alias")).unwrap(),
            "stale" => {
                run_duplicate_detection(&f.db, &NoopDedupeEventEmitter).unwrap();
            }
            _ => {}
        }
        let before = fs::read(&f.source).unwrap();
        let keeper_before = fs::read(&keep).ok();
        let result = execute_review(&f, request, &review, case == "cancel");
        match result {
            Ok(result) => {
                assert_eq!(
                    result.logs[0].status,
                    if case == "cancel" {
                        "skipped"
                    } else {
                        "failed"
                    },
                    "{case}"
                );
                assert!(!result.logs[0].can_restore);
            }
            Err(error) => assert!(case == "copy" && error.contains("stale"), "{case}: {error}"),
        }
        assert_eq!(fs::read(&f.source).unwrap(), before, "{case}");
        assert_eq!(fs::read(&keep).ok(), keeper_before, "{case}");
        assert!(f.db.get_pending_operation_logs().unwrap().is_empty());
        f.finish();
    }
}

#[cfg(target_os = "macos")]
#[test]
fn unreadable_keeper_prevents_duplicate_trash() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::unindexed();
    let (keep, request, review) = reviewed_pair(&f);
    let permissions = fs::metadata(&keep).unwrap().permissions();
    fs::set_permissions(&keep, fs::Permissions::from_mode(0o000)).unwrap();
    let result = execute_review(&f, request, &review, false);
    fs::set_permissions(&keep, permissions).unwrap();
    assert_eq!(result.unwrap().logs[0].status, "failed");
    assert_eq!(fs::read(&f.source).unwrap(), CONTENT);
    assert_eq!(fs::read(keep).unwrap(), CONTENT);
    f.finish();
}
