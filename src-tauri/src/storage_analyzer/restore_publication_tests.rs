//! Exercise Copy-Commit even when the fixture root is on one volume.
//! These are local mutation and SQLite recovery tests, not a volume probe.
use super::*;
use crate::fs_safety::{ActualPathObserver, ExpectedFileIdentity, PhaseObserver};

const PAYLOAD: &[u8] = b"restore proof";

struct Fixture {
    root: PathBuf,
    db_path: PathBuf,
    item: CleanupTrashItem,
}

impl Fixture {
    fn new() -> (Self, Database) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/storage-analyzer-tests")
            .join(format!("restore-publication-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let db_path = root.join("journal.sqlite");
        let db = Database::open(&db_path).unwrap();
        let mut item = temp_safety_tests::safe_trash_restore_test_item();
        item.trash_path = normalize_path(&root.join("trash.txt"));
        item.original_path = normalize_path(&root.join("original.txt"));
        fs::write(&item.trash_path, PAYLOAD).unwrap();
        let id = crate::fs_safety::capture_identity(Path::new(&item.trash_path), None).unwrap();
        item.size = id.size;
        item.source_modified_ns = id.modified_ns.map(|ns| ns.to_string());
        item.source_platform_volume_id
            .clone_from(&id.platform_volume_id);
        item.source_platform_file_id
            .clone_from(&id.platform_file_id);
        item.source_full_hash.clone_from(&id.full_hash);
        item.source_quick_hash.clone_from(&id.sample_hash);
        item.trash_modified_ns.clone_from(&item.source_modified_ns);
        item.trash_platform_volume_id = id.platform_volume_id;
        item.trash_platform_file_id = id.platform_file_id;
        item.trash_full_hash = id.full_hash;
        item.trash_quick_hash = id.sample_hash;
        db.save_cleanup_trash_batch(&CleanupTrashBatch {
            id: item.batch_id.clone(),
            created_at: item.moved_at.clone(),
            root: Some(normalize_path(&root)),
            total_items: 1,
            total_size: item.size,
            status: "completed".into(),
            items: vec![item.clone()],
        })
        .unwrap();
        (
            Self {
                root,
                db_path,
                item,
            },
            db,
        )
    }

    fn reopen(&self, db: Database) -> Database {
        drop(db);
        Database::open(&self.db_path).unwrap()
    }

    fn current(&self, db: &Database) -> CleanupTrashItem {
        db.cleanup_trash_item(&self.item.id).unwrap().unwrap()
    }

    fn stop_final_writes(&self, db: &Database) {
        // The journal will be exactly as it was just before the final transaction.
        db.conn()
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER stop_restore_final_writes BEFORE UPDATE ON cleanup_trash_items
             WHEN NEW.status = 'restored' OR (NEW.status = 'manual_review' AND OLD.operation_phase = 'completed')
             BEGIN SELECT RAISE(ABORT, 'interrupted restore'); END;",
            )
            .unwrap();
    }

    fn restart_after_publication(&self, db: Database, status: &str) -> Database {
        let pending = self.current(&db);
        assert_eq!(pending.status, status);
        assert_eq!(pending.operation_phase, "completed");
        assert_eq!(
            pending.claim_platform_file_id,
            self.item.trash_platform_file_id
        );
        assert_eq!(
            pending.source_platform_file_id,
            self.item.source_platform_file_id
        );
        db.conn()
            .unwrap()
            .execute_batch("DROP TRIGGER stop_restore_final_writes")
            .unwrap();
        self.reopen(db)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn copy_commit(
    request: RestoreTransfer<'_>,
    observer: &mut PhaseObserver<'_>,
    paths: &mut ActualPathObserver<'_>,
) -> Result<AtomicMoveMethod, SafeTrashMutationError> {
    let expected = ExpectedFileIdentity::from(&request.expected);
    let cancel = Some(request.cancel);
    #[cfg(windows)]
    {
        use crate::fs_safety::{
            claim_source_at, copy_commit::copy_commit_claim, FileOperationEvent, VerifiedDirectory,
        };
        paths(request.trash, request.original, Some(request.claim))?;
        let mut claim = claim_source_at(
            request.trash,
            &expected,
            request.claim,
            "test-restore",
            cancel,
        )
        .unwrap();
        observer(FileOperationEvent::Phase("source_claimed".into()))?;
        copy_commit_claim(
            &mut claim,
            VerifiedDirectory::open_existing(request.original.parent().unwrap()).unwrap(),
            request.original.file_name().unwrap(),
            cancel,
            Some(observer),
        )?;
    }
    #[cfg(target_os = "macos")]
    crate::platform::macos::copy::copy_commit_source_stable(
        request.trash,
        request.original,
        Some(&expected),
        Some(request.claim),
        cancel,
        Some(observer),
        true,
        Some(paths),
        None,
    )?;
    Ok(AtomicMoveMethod::CrossVolumeCopyCommit)
}

#[test]
fn namespace_restore_preview_requires_the_recorded_version() {
    let (fixture, db) = Fixture::new();
    let mut item = fixture.current(&db);
    item.source_full_hash = None;
    item.source_quick_hash = None;
    item.trash_full_hash = None;
    item.trash_quick_hash = None;
    db.update_cleanup_trash_item_status(&item).unwrap();
    let item = fixture.current(&db);
    let path = Path::new(&item.trash_path);
    let before = crate::file_ops::file_namespace_fingerprint(path).unwrap();
    assert!(restore_fingerprint_matches(&item, &before));
    // Only macOS admits namespace-only rows. Never let this test substitute
    // a simulated platform for the actual preview and execution guards.
    assert_eq!(
        cleanup_restore_preview_item(item.clone()).can_restore,
        cfg!(target_os = "macos")
    );
    for stamp in [None, Some("invalid".into())] {
        let mut incomplete = item.clone();
        incomplete.trash_modified_ns = stamp;
        assert!(!restore_fingerprint_matches(&incomplete, &before));
        assert!(!cleanup_restore_preview_item(incomplete).can_restore);
    }
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(modified + Duration::from_secs(60))
        .unwrap();
    let after = crate::file_ops::file_namespace_fingerprint(path).unwrap();
    assert_eq!(before.size, after.size);
    assert_eq!(before.platform_file_id, after.platform_file_id);
    assert_eq!(before.platform_volume_id, after.platform_volume_id);
    assert_ne!(before.modified_ns, after.modified_ns);
    assert!(!restore_fingerprint_matches(&item, &after));
    let preview = cleanup_restore_preview_item(item.clone());
    assert!(!preview.can_restore);
    assert_eq!(
        preview.blocking_reason.as_deref(),
        Some("replacement_detected")
    );
    assert!(safe_trash_restore_source_identity_check(&item, path).is_err());
    assert_eq!(fs::read(path).unwrap(), PAYLOAD);
    assert!(path_confirmed_missing(Path::new(&item.original_path)));
}

#[test]
fn same_volume_copy_commit_accepts_the_published_file_and_keeps_original_evidence() {
    let (fixture, db) = Fixture::new();
    let log = restore_cleanup_item_with(
        &db,
        fixture.item.clone(),
        &AtomicBool::new(false),
        copy_commit,
    )
    .unwrap();
    assert_eq!(log.status, "restored", "{log:?}");
    let restored = fixture.current(&db);
    let actual =
        crate::fs_safety::capture_identity(Path::new(&restored.original_path), None).unwrap();
    assert_eq!(
        actual.platform_volume_id,
        fixture.item.trash_platform_volume_id
    );
    assert_ne!(actual.platform_file_id, fixture.item.trash_platform_file_id);
    assert_eq!(actual.full_hash, fixture.item.trash_full_hash);
    assert_eq!(
        restored.trash_platform_file_id,
        fixture.item.trash_platform_file_id
    );
    assert_eq!(
        restored.source_platform_file_id,
        fixture.item.source_platform_file_id
    );
    assert!(restored.source_claim_path.is_none());
    let db = fixture.reopen(db);
    assert_eq!(reconcile_pending_cleanup_journal(&db).unwrap(), 0);
    assert_eq!(fixture.current(&db).status, "restored");
}

#[test]
fn same_bytes_replacing_the_published_copy_are_not_a_receipt() {
    let (fixture, db) = Fixture::new();
    let retained = fixture.root.join("retained-copy.txt");
    let log = restore_cleanup_item_with(
        &db,
        fixture.item.clone(),
        &AtomicBool::new(false),
        |request, observer, paths| {
            let target = request.original;
            let method = copy_commit(request, observer, paths)?;
            fs::rename(target, &retained).unwrap();
            fs::write(target, PAYLOAD).unwrap();
            Ok(method)
        },
    )
    .unwrap();
    assert_eq!(log.status, "manual_review");
    let db = fixture.reopen(db);
    assert_eq!(reconcile_pending_cleanup_journal(&db).unwrap(), 1);
    let review = fixture.current(&db);
    assert_eq!(review.status, "manual_review");
    assert!(review.source_claim_path.is_some());
    assert_eq!(fs::read(&review.original_path).unwrap(), PAYLOAD);
    assert_eq!(fs::read(retained).unwrap(), PAYLOAD);
}

#[test]
fn copy_commit_before_final_transaction_cannot_reconstruct_a_receipt_on_restart() {
    let (fixture, db) = Fixture::new();
    fixture.stop_final_writes(&db);
    assert!(restore_cleanup_item_with(
        &db,
        fixture.item.clone(),
        &AtomicBool::new(false),
        copy_commit
    )
    .is_err());
    let db = fixture.restart_after_publication(db, "manual_review");
    let pending = fixture.current(&db);
    assert_eq!(pending.identity_status, "restore_pending_recovery");
    assert_eq!(reconcile_pending_cleanup_journal(&db).unwrap(), 1);
    let review = fixture.current(&db);
    assert_eq!(review.status, "manual_review");
    assert!(review.restored_at.is_none());
    assert_eq!(review.source_claim_path, pending.source_claim_path);
    assert_eq!(
        review.claim_platform_file_id,
        pending.claim_platform_file_id
    );
    assert_eq!(fs::read(&review.original_path).unwrap(), PAYLOAD);
    assert_eq!(
        restore_cleanup_item(&db, review, &AtomicBool::new(false))
            .unwrap()
            .status,
        "manual_review"
    );
}

#[test]
fn publication_write_failure_retains_copy_and_source_or_claim_across_restart() {
    let (fixture, db) = Fixture::new();
    db.conn()
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER reject_publication BEFORE UPDATE ON cleanup_trash_items
         WHEN NEW.message LIKE 'Safe Trash restore phase:%' AND NEW.identity_status='restore_pending_recovery'
         BEGIN SELECT RAISE(ABORT, 'receipt write failed'); END;",
        )
        .unwrap();
    let log = restore_cleanup_item_with(
        &db,
        fixture.item.clone(),
        &AtomicBool::new(false),
        copy_commit,
    )
    .unwrap();
    assert_eq!(log.status, "manual_review");
    db.conn()
        .unwrap()
        .execute_batch("DROP TRIGGER reject_publication")
        .unwrap();
    let db = fixture.reopen(db);
    let pending = fixture.current(&db);
    assert_eq!(reconcile_pending_cleanup_journal(&db).unwrap(), 1);
    let review = fixture.current(&db);
    assert_eq!(review.status, "manual_review");
    assert_eq!(review.source_claim_path, pending.source_claim_path);
    assert_eq!(review.claim_full_hash, fixture.item.trash_full_hash);
    assert_eq!(fs::read(&review.original_path).unwrap(), PAYLOAD);
    #[cfg(windows)]
    assert_eq!(
        fs::read(review.source_claim_path.unwrap()).unwrap(),
        PAYLOAD
    );
    #[cfg(target_os = "macos")]
    assert_eq!(fs::read(review.trash_path).unwrap(), PAYLOAD);
}

#[test]
fn interrupted_rename_requires_durable_claim_and_committed_phase() {
    for missing in ["none", "claim", "phase"] {
        let (fixture, db) = Fixture::new();
        fixture.stop_final_writes(&db);
        assert!(restore_cleanup_item(&db, fixture.item.clone(), &AtomicBool::new(false)).is_err());
        let mut pending = fixture.current(&db);
        assert_eq!(pending.identity_status, "restore_pending");
        let db = fixture.restart_after_publication(db, "pending");
        if missing == "claim" {
            pending.claim_platform_file_id = None;
        } else if missing == "phase" {
            pending.operation_phase = "prepared".into();
        }
        db.update_cleanup_trash_item_status(&pending).unwrap();
        let db = fixture.reopen(db);
        assert_eq!(reconcile_pending_cleanup_journal(&db).unwrap(), 1);
        let observed = fixture.current(&db);
        if missing == "none" {
            assert_eq!(observed.status, "restored");
            assert!(observed.source_claim_path.is_none());
        } else {
            assert_eq!(observed.status, "manual_review");
            assert_eq!(observed.source_claim_path, pending.source_claim_path);
            assert!(observed.restored_at.is_none());
        }
        assert_eq!(fs::read(&observed.original_path).unwrap(), PAYLOAD);
    }
}
