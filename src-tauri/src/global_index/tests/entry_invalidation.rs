use super::*;
use crate::global_index::repository::enqueue_ai_jobs_for_entry;
use rusqlite::{params, TransactionBehavior};

#[test]
fn single_entry_invalidation_stays_local_and_respects_operation_ownership() {
    let path = test_db_path();
    let db = Database::open(&path).unwrap();
    let volume = test_volume();
    db.upsert_global_volume(&volume).unwrap();
    let other = GlobalVolume {
        id: "gv_other".into(),
        stable_volume_id: "other".into(),
        mount_path: r"D:\Global\".into(),
        ..test_volume()
    };
    db.upsert_global_volume(&other).unwrap();
    let mut file = test_entry(r"C:\Global\one.txt", "one.txt", false);
    let unrelated = test_entry(r"C:\Global\two.txt", "two.txt", false);
    db.upsert_global_entries_batch(&[file.clone(), unrelated.clone()])
        .unwrap();
    let scope = db
        .add_managed_scope(AddManagedScopeRequest {
            path: r"C:\Global".into(),
            global_entry_id: None,
            enabled: true,
            allow_local_ai: true,
            allow_cloud_ai: false,
        })
        .unwrap();
    let claim = |source, operation| {
        db.claim_global_index_operation(
            source,
            operation,
            SourceOperationKind::Rebuild,
            SourceOperationRoute::Service,
        )
        .unwrap()
        .unwrap()
    };
    let owner = claim(&volume, "current");
    let wrong = claim(&other, "other");
    let id = file.entry_id();
    let mut conn = db.conn().unwrap();
    let vm_blocks = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&vm_blocks);
    conn.progress_handler(
        1000,
        Some(move || {
            counter.fetch_add(1, Ordering::Relaxed);
            false
        }),
    )
    .unwrap();
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    tx.execute(
        "WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<8192)
         INSERT INTO ai_jobs(id, global_entry_id, managed_scope_id, input_fingerprint, provider, created_at)
         SELECT 'other-'||x, ?1, ?2, 'old-'||x, 'local', 1 FROM n",
        params![unrelated.entry_id(), scope.id],
    ).unwrap();
    tx.execute(
        "INSERT INTO ai_job_items(id, job_id, global_entry_id, status, created_at, updated_at)
         SELECT 'item-'||id, id, global_entry_id, status, 1, 1 FROM ai_jobs WHERE id LIKE 'other-%'",
        [],
    ).unwrap();
    let current_status = || {
        tx.query_row(
            "SELECT i.status FROM ai_job_items i JOIN ai_jobs j ON j.id = i.job_id
             WHERE j.global_entry_id = ?1 AND j.status = i.status AND i.status = 'pending'",
            [&id],
            |r| r.get::<_, String>(0),
        )
    };
    assert!(!Database::mark_global_entry_stale_tx(&tx, &id, Some(&wrong)).unwrap());
    assert_eq!(current_status().unwrap(), "pending");

    tx.execute_batch("SAVEPOINT check_directory").unwrap();
    vm_blocks.store(0, Ordering::Relaxed);
    let directory = GlobalEntryInput {
        is_directory: true,
        ..file.clone()
    };
    assert!(!enqueue_ai_jobs_for_entry(&tx, &id, &directory).unwrap());
    let directory_blocks = vm_blocks.load(Ordering::Relaxed);
    println!("directory VM blocks: {directory_blocks}");
    let reason: String = tx
        .query_row(
            "SELECT i.last_error FROM ai_job_items i JOIN ai_jobs j ON j.id = i.job_id
         WHERE j.global_entry_id = ?1 AND i.status = 'stale' AND j.status = i.status",
            [&id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(reason, "global_entry_is_directory");
    tx.execute_batch("ROLLBACK TO check_directory; RELEASE check_directory")
        .unwrap();

    // Count blocks of SQLite VM instructions, not time. Even a single scan of
    // the unrelated jobs exceeds the budget for all four operations together.
    vm_blocks.store(0, Ordering::Relaxed);
    file.size += 1;
    assert!(enqueue_ai_jobs_for_entry(&tx, &id, &file).unwrap());
    assert!(!enqueue_ai_jobs_for_entry(&tx, &id, &file).unwrap());
    assert!(Database::mark_global_entry_stale_tx(&tx, &id, Some(&owner)).unwrap());
    assert!(!Database::mark_global_entry_stale_tx(&tx, &id, Some(&owner)).unwrap());
    let blocks = vm_blocks.load(Ordering::Relaxed);
    println!("invalidation VM blocks: {blocks}");
    let count = |entry: &str, reason: &str| {
        tx.query_row(
            "SELECT count(*) FROM ai_job_items i JOIN ai_jobs j ON j.id = i.job_id
         WHERE i.global_entry_id = ?1 AND j.global_entry_id = ?1
           AND i.status = j.status AND i.last_error IS j.last_error
           AND coalesce(i.last_error, i.status) = ?2",
            params![entry, reason],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    };
    assert_eq!(count(&id, "input_fingerprint_changed"), 1);
    assert_eq!(count(&id, "global_entry_stale"), 1);
    assert_eq!(count(&unrelated.entry_id(), "pending"), 8193);
    tx.rollback().unwrap();
    conn.progress_handler(0, None::<fn() -> bool>).unwrap();
    assert!(
        directory_blocks < 8,
        "directory update took {directory_blocks}k SQLite steps"
    );
    assert!(
        blocks < 8,
        "single entry update took {blocks}k SQLite steps"
    );
    db.forget_local_global_index_operation(&owner);
    db.forget_local_global_index_operation(&wrong);
    drop(conn);
    drop(db);
    let _ = std::fs::remove_file(path);
}
