use super::*;
use crate::fs_safety::source_claim::{lock_claim_test_hooks, set_claim_test_hook, ClaimTestPoint};

const CHILD: &str = "FYLURA_REPLACEMENT_CRASH_CHILD";
const OLD: &[u8] = b"old destination bytes";
const NEW: &[u8] = b"owned fixture";

fn replacement(f: &Fixture, action: TransferAction) -> ExecuteMovesRequest {
    let runtime = runtime(f);
    let id = capture(&runtime, f)[0].id.clone();
    let destination = f.root.join("destination");
    fs::create_dir(&destination).unwrap();
    fs::write(destination.join("original.txt"), OLD).unwrap();
    let plan = preview_with_overwrite(
        &runtime,
        vec![id.clone()],
        &destination,
        action,
        vec![],
        vec![],
        vec![id],
    );
    let request = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap();
    runtime.dispose();
    request
}

fn one_log(f: &Fixture) -> OperationLogDto {
    let mut logs = f.db.get_operation_logs(None).unwrap();
    assert_eq!(logs.len(), 1);
    logs.pop().unwrap()
}

fn verify_manual_backup(log: &OperationLogDto) -> PathBuf {
    assert_eq!(log.status, "manual_review", "{log:?}");
    assert_eq!(log.operation_phase, "manual_review");
    assert_eq!(log.restore_status, "manual_review");
    assert!(!log.can_undo && !log.can_restore);
    let retained = PathBuf::from(log.restore_claim_path.as_deref().unwrap());
    assert_eq!(fs::read(&retained).unwrap(), OLD);
    replacement_backup_identity_result(log, &retained).unwrap();
    assert_eq!(
        replacement_backup_path_for_log(log).file_name(),
        retained.file_name()
    );
    retained
}

#[test]
fn journal_replacement_crash_after_backup() {
    if let Ok(nonce) = std::env::var(CHILD) {
        let id = uuid::Uuid::parse_str(&nonce).unwrap();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(".tmp-tests")
            .join(format!("m1-r4-{id}"));
        let f = Fixture {
            db: Database::open(root.join("fixture.sqlite3")).unwrap(),
            source: root.join("folder.txt/original.txt"),
            root,
            id: std::env::var("FYLURA_REPLACEMENT_SOURCE_ID").unwrap(),
        };
        let action = match std::env::var("FYLURA_REPLACEMENT_ACTION").unwrap().as_str() {
            "Move" => TransferAction::Move,
            "Copy" => TransferAction::Copy,
            "Duplicate" => TransferAction::Duplicate,
            _ => unreachable!(),
        };
        let request = replacement(&f, action);
        set_claim_test_hook(Some(|point, _, _| {
            if point == ClaimTestPoint::AfterReplacementBackupClaimed {
                std::process::exit(74);
            }
        }));
        let result = execute_moves_with_persistence(&f.db, request);
        panic!("backup claim was not reached: {result:?}");
    }
    for action in [
        TransferAction::Move,
        TransferAction::Copy,
        TransferAction::Duplicate,
    ] {
        let f = Fixture::new();
        let nonce = f
            .root
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .strip_prefix("m1-r4-")
            .unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["journal_replacement_crash_after_backup", "--nocapture"])
            .env(CHILD, nonce)
            .env("FYLURA_REPLACEMENT_SOURCE_ID", &f.id)
            .env("FYLURA_REPLACEMENT_ACTION", format!("{action:?}"))
            .status()
            .unwrap();
        assert_eq!(child.code(), Some(74), "{action:?}");
        let pending = one_log(&f);
        assert_eq!(pending.status, "pending");
        assert!(pending.target_platform_file_id.is_some());
        assert!(pending.claim_platform_file_id.is_some());
        assert!(pending.source_claim_path.is_some());
        assert_eq!(reconcile_pending_operation_journal(&f.db).unwrap(), 1);
        assert_eq!(reconcile_pending_operation_journal(&f.db).unwrap(), 0);
        let log = one_log(&f);
        let retained = verify_manual_backup(&log);
        assert!(!Path::new(&log.path_after).exists());
        assert_eq!(fs::read(&f.source).unwrap(), NEW);
        assert_eq!(fs::read(&log.path_before).unwrap(), NEW);
        assert_eq!(log.source_claim_path, pending.source_claim_path);
        let verified = verified_replacement_backup_identity(&log, &retained).unwrap();
        let recovered = default_recovery_target_path(&log, &retained).unwrap();
        assert_eq!(recovered.file_name().unwrap(), "original (recovered).txt");
        let recover = || {
            let op = OperationPreviewRequest {
                id: new_job_id("recovery-action"),
                file_id: RECOVERY_ACTION_FILE_ID.into(),
                operation_type: "copy".into(),
                source_path: normalize_path(&retained),
                target_path: normalize_path(&recovered),
                old_name: retained.file_name().unwrap().to_string_lossy().into_owned(),
                new_name: recovered
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                is_executable: Some(true),
            };
            execute_moves_with_precondition(
                &f.db,
                ExecuteMovesRequest {
                    operations: vec![op],
                },
                Arc::new(AtomicBool::new(false)),
                &NoopOperationProgressEmitter,
                None,
                None,
                Some(OperationPrecondition::ExpectedIdentity(verified.clone())),
            )
            .unwrap()
            .logs
            .remove(0)
        };
        let recovered_log = recover();
        assert_eq!(recovered_log.status, "success", "{recovered_log:?}");
        assert_eq!(fs::read(&recovered).unwrap(), OLD);
        fs::remove_file(&recovered).unwrap();
        // A different object with identical bytes must not become a recovery item.
        fs::rename(&retained, f.root.join("saved-backup")).unwrap();
        fs::write(&retained, OLD).unwrap();
        assert!(replacement_backup_identity_result(&log, &retained).is_err());
        assert_ne!(recover().status, "success");
        assert!(!recovered.exists());
        assert_eq!(fs::read(&retained).unwrap(), OLD);
        f.finish();
    }
}

#[test]
fn journal_replacement_requires_durable_backup_proof_before_rename() {
    let f = Fixture::new();
    let request = replacement(&f, TransferAction::Move);
    let conn = rusqlite::Connection::open(f.root.join("fixture.sqlite3")).unwrap();
    // Simulate a stale write and require a zero-row UPDATE to block the rename.
    conn.execute_batch(
        "CREATE TRIGGER ignore_replacement_proof BEFORE UPDATE OF target_platform_file_id
         ON operation_logs WHEN NEW.status='pending' AND NEW.target_platform_file_id IS NOT NULL
         BEGIN SELECT RAISE(IGNORE); END;",
    )
    .unwrap();
    let result = execute_moves_with_persistence(&f.db, request).unwrap();
    let log = &result.logs[0];
    assert_eq!(log.status, "failed", "{log:?}");
    assert!(log
        .error_message
        .as_deref()
        .unwrap()
        .contains("replacement journal preparation failed"));
    assert_eq!(fs::read(&f.source).unwrap(), NEW);
    assert_eq!(fs::read(&log.path_after).unwrap(), OLD);
    assert!(!replacement_backup_path_for_log(log).exists());
    assert!(!Path::new(log.source_claim_path.as_deref().unwrap()).exists());
    drop(conn);
    f.finish();
}

#[test]
fn journal_replacement_rebound_backup_is_not_published_or_adopted() {
    let _serial = lock_claim_test_hooks();
    let f = Fixture::new();
    let request = replacement(&f, TransferAction::Move);
    set_claim_test_hook(Some(|point, _, backup| {
        if point == ClaimTestPoint::AfterReplacementBackupClaimed {
            fs::rename(backup, backup.with_file_name("displaced-original")).unwrap();
            fs::write(backup, OLD).unwrap();
        }
    }));
    let result = execute_moves_with_persistence(&f.db, request);
    set_claim_test_hook(None);
    let log = result.unwrap().logs.remove(0);
    assert_eq!(log.status, "manual_review", "{log:?}");
    assert!(log.restore_claim_path.is_none());
    assert!(!log.can_restore);
    let backup = replacement_backup_path_for_log(&log);
    assert!(replacement_backup_identity_result(&log, &backup).is_err());
    assert_eq!(
        fs::read(backup.with_file_name("displaced-original")).unwrap(),
        OLD
    );
    assert_eq!(fs::read(&backup).unwrap(), OLD);
    assert_eq!(fs::read(&f.source).unwrap(), NEW);
    assert!(!Path::new(&log.path_after).exists());
    f.finish();
}

thread_local! {
    static CANCEL: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
}

fn interrupt_claim(point: ClaimTestPoint, source: &Path, claim: &Path, backup: bool, occupy: bool) {
    if point == ClaimTestPoint::AfterClaimBeforeIdentityCheck
        && claim
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(".fylura-replace-")
            == backup
    {
        if occupy {
            fs::write(source, b"new occupant").unwrap();
        }
        CANCEL.with(|cancel| cancel.store(true, Ordering::Release));
    }
}

#[test]
fn journal_replacement_claim_cancellation_preserves_each_object() {
    let _serial = lock_claim_test_hooks();
    for (backup, occupy) in [(false, false), (false, true), (true, false), (true, true)] {
        let f = Fixture::new();
        let request = replacement(&f, TransferAction::Move);
        let token = CANCEL.with(Arc::clone);
        token.store(false, Ordering::Release);
        set_claim_test_hook(Some(match (backup, occupy) {
            (false, false) => |p, s, c| interrupt_claim(p, s, c, false, false),
            (false, true) => |p, s, c| interrupt_claim(p, s, c, false, true),
            (true, false) => |p, s, c| interrupt_claim(p, s, c, true, false),
            (true, true) => |p, s, c| interrupt_claim(p, s, c, true, true),
        }));
        let result = execute_moves_with_persistence_with_progress(
            &f.db,
            request,
            token.clone(),
            &NoopOperationProgressEmitter,
        );
        set_claim_test_hook(None);
        result.unwrap();
        assert!(token.load(Ordering::Acquire));
        let log = one_log(&f);
        let claim = Path::new(log.source_claim_path.as_deref().unwrap());
        if !occupy {
            assert_eq!(log.status, "skipped", "{log:?}");
            assert_eq!(log.operation_phase, "rolled_back");
            assert_eq!(fs::read(&f.source).unwrap(), NEW);
            assert_eq!(fs::read(&log.path_after).unwrap(), OLD);
            assert!(!claim.exists() && !replacement_backup_path_for_log(&log).exists());
        } else if backup {
            verify_manual_backup(&log);
            assert_eq!(fs::read(&f.source).unwrap(), NEW);
            assert_eq!(fs::read(&log.path_after).unwrap(), b"new occupant");
        } else {
            assert_eq!(log.status, "manual_review", "{log:?}");
            assert_eq!(log.operation_phase, "source_claimed");
            assert_eq!(fs::read(&f.source).unwrap(), b"new occupant");
            assert_eq!(fs::read(claim).unwrap(), NEW);
            assert_eq!(fs::read(&log.path_after).unwrap(), OLD);
            assert!(journal_identity_matches(&log, claim).unwrap());
        }
        f.finish();
    }
}

#[cfg(windows)]
#[test]
fn journal_replacement_completed_requires_both_physical_identities() {
    for action in [
        TransferAction::Move,
        TransferAction::Copy,
        TransferAction::Duplicate,
    ] {
        for rebound in ["none", "published", "backup", "legacy"] {
            let f = Fixture::new();
            let request = replacement(&f, action);
            set_operation_test_fault(Some(
                OperationTestFaultPoint::AfterCompletedPhaseBeforeFinalLogPersist,
            ));
            assert!(execute_moves_with_persistence(&f.db, request).is_err());
            let mut pending = one_log(&f);
            assert_eq!(pending.operation_phase, "completed", "{pending:?}");
            let backup = replacement_backup_path_for_log(&pending);
            let target = Path::new(&pending.path_after);
            match rebound {
                "published" => {
                    fs::rename(target, f.root.join("saved-published")).unwrap();
                    fs::write(target, NEW).unwrap();
                }
                "backup" => {
                    fs::rename(&backup, f.root.join("saved-backup")).unwrap();
                    fs::write(&backup, OLD).unwrap();
                }
                "legacy" => {
                    pending.target_platform_file_id = None;
                    pending.target_platform_volume_id = None;
                    pending.target_full_hash = None;
                    f.db.update_operation_phase(&pending).unwrap();
                }
                _ => {}
            }
            assert_eq!(reconcile_pending_operation_journal(&f.db).unwrap(), 1);
            let log = one_log(&f);
            if rebound == "none" {
                assert_eq!(log.status, "success", "{log:?}");
                assert!(log.can_restore && log.can_undo);
                operation_restore_identity_result(&log, target).unwrap();
            } else {
                assert_eq!(log.status, "manual_review", "{log:?}");
                assert!(!log.can_restore && !log.can_undo);
                assert_eq!(log.restore_claim_path.is_some(), rebound == "published");
            }
            assert_eq!(fs::read(target).unwrap(), NEW);
            assert_eq!(fs::read(&backup).unwrap(), OLD);
            f.finish();
        }
    }
}
