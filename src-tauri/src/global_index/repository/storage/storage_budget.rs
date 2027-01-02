use super::*;
use crate::global_index::{
    models::{GlobalEntryInput, INDEX_STATUS_READY},
    tests::test_volume,
    SourceOperationKind, SourceOperationRoute,
};
use std::path::{Path, PathBuf};

struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        for suffix in ["-wal", "-shm", ""] {
            let mut name = self.0.as_os_str().to_owned();
            name.push(suffix);
            let _ = std::fs::remove_file(name);
        }
    }
}

fn fixture(rows: usize) -> (Cleanup, Database, SourceOperationOwner) {
    fixture_with_rows(0..=rows)
}

fn fixture_with_rows(
    rows: impl Iterator<Item = usize>,
) -> (Cleanup, Database, SourceOperationOwner) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(".tmp-tests")
        .join(format!("index-storage-{}.sqlite", uuid::Uuid::new_v4()));
    let cleanup = Cleanup(path.clone());
    let db = Database::open(path).unwrap();
    let mut v = test_volume();
    v.id = format!("gv_{}", "a".repeat(64));
    v.index_status = INDEX_STATUS_READY.to_owned();
    v.last_full_index_at = Some(10);
    db.upsert_global_volume(&v).unwrap();
    let entries = rows
        .map(|i| {
            let name = if i == 0 {
                "currentdocument.txt".into()
            } else {
                format!("retireddocument-{i:06}.txt")
            };
            GlobalEntryInput {
                volume_id: v.id.clone(),
                platform_file_id: format!("frn:{i}"),
                parent_platform_file_id: "frn:parent".into(),
                path: format!("C:/Global/Archive/Synthetic/Reports/{name}"),
                name,
                extension: "txt".into(),
                is_directory: false,
                size: i as i64,
                created_at_fs: Some(1),
                modified_at_fs: Some(2),
                file_attributes: 0,
                is_hidden: false,
                is_system: false,
                source_provider: v.provider.clone(),
                last_seen_at: 5,
            }
        })
        .collect::<Vec<_>>();
    db.upsert_global_entries_batch(&entries).unwrap();
    db.conn()
        .unwrap()
        .execute(
            "UPDATE global_entries SET is_stale=1, scope_decision='deleted' WHERE size>0",
            [],
        )
        .unwrap();
    (
        cleanup,
        db,
        SourceOperationOwner {
            volume_id: v.id,
            revision: 0,
            operation_id: String::new(),
        },
    )
}

fn scalar(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn assert_consistent(conn: &Connection) {
    conn.execute(
        "INSERT INTO global_entries_fts(global_entries_fts,rank) VALUES('integrity-check',1)",
        [],
    )
    .unwrap();
    assert_eq!(
        scalar(conn, "SELECT COUNT(*) FROM pragma_foreign_key_check"),
        0
    );
    assert_eq!(scalar(conn, "SELECT entry_count FROM global_volumes"), 1);
    assert_eq!(
        scalar(conn, "SELECT active_rows FROM global_entry_source_facts"),
        1
    );
    assert_eq!(scalar(conn, "SELECT COUNT(*) FROM global_entries_fts WHERE global_entries_fts MATCH 'currentdocument'"), 1);
}

#[test]
fn ready_publication_preserves_all_business_references_and_recovery_rows() {
    check_ready_publication(false);
}

#[test]
fn ready_publication_resumes_after_the_first_maintenance_window() {
    check_ready_publication(true);
}

fn check_ready_publication(force_yield: bool) {
    // Require a real deletion in the first window, even on a descheduled
    // worker. Keep the original final candidate behind every protected row.
    let (_cleanup, db, owner) = fixture_with_rows([0, 12].into_iter().chain(1..=11));
    let mut conn = db.conn().unwrap();
    conn.execute_batch("
        INSERT INTO managed_scopes(id,path,global_entry_id,enabled,created_at,updated_at)
            SELECT 'scope','C:/Global',id,0,1,1 FROM global_entries WHERE size=1;
        INSERT INTO managed_entries(id,global_entry_id,managed_scope_id,enabled,created_at,updated_at)
            SELECT 'link',id,'scope',0,1,1 FROM global_entries WHERE size=2;
        INSERT INTO ai_analysis_state(global_entry_id,user_corrected,updated_at)
            SELECT id,1,1 FROM global_entries WHERE size=3;
        INSERT INTO ai_jobs(id,global_entry_id,managed_scope_id,input_fingerprint,provider,status,created_at)
            SELECT 'job',id,'scope','fingerprint','local','completed',1 FROM global_entries WHERE size=4;
        INSERT INTO ai_job_items(id,job_id,global_entry_id,status,created_at,updated_at)
            SELECT 'item','job',id,'stale',1,1 FROM global_entries WHERE size=5;
        UPDATE global_entries SET scope_decision='unseen',last_seen_at=10 WHERE size=6;
        UPDATE global_entries SET scope_decision='minimal_ancestor',is_directory=1 WHERE size=7;
        UPDATE global_entries SET scope_decision='undetermined' WHERE size=8;
        UPDATE global_entries SET last_seen_at=unixepoch() WHERE size=9;
        UPDATE global_entries SET is_directory=1 WHERE size=10;
    ").unwrap();
    let v = db.get_global_volume(&owner.volume_id).unwrap().unwrap();
    let owner = db
        .claim_global_index_operation(
            &v,
            &uuid::Uuid::new_v4().to_string(),
            SourceOperationKind::Incremental,
            SourceOperationRoute::Coordinator,
        )
        .unwrap()
        .unwrap();
    let first = scalar(&conn, "SELECT rowid FROM global_entries WHERE size=12");
    let checks = std::cell::Cell::new(0);
    assert!(db
        .finish_global_index_operation_with_cancel(
            &owner,
            INDEX_STATUS_READY,
            None,
            (None, Some(20)),
            false,
            &|| {
                checks.set(checks.get() + 1);
                // Simulate a descheduled worker after the timer starts.
                if force_yield && checks.get() == 2 {
                    std::thread::sleep(Duration::from_millis(25));
                }
                false
            },
        )
        .unwrap());
    assert_eq!(
        scalar(&conn, "SELECT COUNT(*) FROM global_entries WHERE size=12"),
        0
    );
    let position = || {
        db.stale_index_scan_positions
            .lock()
            .unwrap()
            .get(&owner.volume_id)
            .copied()
    };
    if force_yield {
        assert_eq!(position(), Some(first));
        assert_eq!(
            scalar(&conn, "SELECT COUNT(*) FROM global_entries WHERE size=11"),
            1
        );
    }
    // The production 20 ms budget can split this tiny fixture. Follow only
    // committed, strictly advancing hints, at most one pass per remaining row.
    let mut previous = 0;
    for _ in 0..11 {
        let Some(next) = position() else { break };
        assert!(next > previous);
        previous = next;
        assert_eq!(
            scalar(&conn, "SELECT COUNT(*) FROM global_entries WHERE size<=10"),
            11
        );
        db.maintain_index_storage(&mut conn, &owner);
    }
    assert_eq!(position(), None);
    assert_eq!(
        scalar(&conn, "SELECT COUNT(*) FROM global_entries WHERE size<=10"),
        11
    );
    assert_eq!(
        scalar(&conn, "SELECT COUNT(*) FROM global_entries WHERE size=11"),
        0
    );
    assert_eq!(
        scalar(&conn, "SELECT user_corrected FROM ai_analysis_state"),
        1
    );
    assert_eq!(
        scalar(&conn, "SELECT COUNT(global_entry_id) FROM managed_scopes"),
        1
    );
    assert_consistent(&conn);
}

#[test]
fn live_unknown_rows_and_ai_history_do_not_block_unreferenced_stale_files() {
    let (_cleanup, db, owner) = fixture(263);
    let mut conn = db.conn().unwrap();
    conn.execute_batch("
        UPDATE global_entries SET scope_decision='undetermined' WHERE size=0;
        UPDATE global_entries SET scope_decision='unseen' WHERE size=262;
        INSERT INTO managed_scopes(id,path,enabled,created_at,updated_at)
            SELECT 'scope'||size,path,0,1,1 FROM global_entries WHERE size BETWEEN 2 AND 261;
        INSERT INTO ai_jobs(id,global_entry_id,managed_scope_id,input_fingerprint,provider,status,created_at)
            SELECT 'job',id,'scope2','fingerprint','local','completed',1 FROM global_entries WHERE size=0;
        INSERT INTO ai_job_items(id,job_id,global_entry_id,status,created_at,updated_at)
            SELECT 'item'||size,'job',id,'stale',1,1 FROM global_entries WHERE size BETWEEN 2 AND 261;
    ").unwrap();
    db.maintain_index_storage(&mut conn, &owner);
    assert_eq!(
        scalar(&conn, "SELECT COUNT(*) FROM global_entries WHERE size=1"),
        0
    );
    assert_eq!(
        scalar(&conn, "SELECT COUNT(*) FROM global_entries WHERE size=262"),
        1
    );
    conn.execute(
        "UPDATE global_entries SET scope_decision='include' WHERE size=0",
        [],
    )
    .unwrap();
    for _ in 0..12 {
        db.maintain_index_storage(&mut conn, &owner);
    }
    assert_eq!(
        scalar(&conn, "SELECT COUNT(*) FROM global_entries WHERE size>=262"),
        0
    );
    assert_eq!(
        scalar(&conn, "SELECT COUNT(*) FROM global_entries WHERE size<262"),
        261
    );
    assert_eq!(scalar(&conn, "SELECT COUNT(*) FROM ai_job_items"), 260);
    assert_consistent(&conn);
}

#[test]
fn unseen_only_baseline_is_not_collected() {
    let (_cleanup, db, owner) = fixture(4);
    let mut conn = db.conn().unwrap();
    conn.execute_batch("UPDATE global_entries SET is_stale=1,scope_decision='unseen'")
        .unwrap();
    db.maintain_index_storage(&mut conn, &owner);
    assert_eq!(scalar(&conn, "SELECT COUNT(*) FROM global_entries"), 5);
    assert!(db.has_retired_mft_baseline(&owner.volume_id).unwrap());
}

#[test]
fn protected_or_busy_sources_defer_without_losing_work_or_connection_policy() {
    let (_cleanup, db, owner) = fixture(1);
    let mut conn = db.conn().unwrap();
    conn.busy_timeout(Duration::from_millis(173)).unwrap();
    for (block, release) in [
        ("coverage_pending=1", "coverage_pending=0"),
        ("fts_bulk_build=1", "fts_bulk_build=0"),
        ("enabled=0", "enabled=1"),
        (
            "scope_authorization_state='not_authorized'",
            "scope_authorization_state='authorized'",
        ),
        ("index_status='paused'", "index_status='ready'"),
        ("rebuild_intent_revision=1", "rebuild_intent_revision=0"),
        ("operation_revision=1", "operation_revision=0"),
        ("operation_owner_id='new-owner'", "operation_owner_id=NULL"),
    ] {
        conn.execute(&format!("UPDATE global_volumes SET {block}"), [])
            .unwrap();
        db.maintain_index_storage(&mut conn, &owner);
        assert_eq!(
            scalar(&conn, "SELECT COUNT(*) FROM global_entries"),
            2,
            "{block}"
        );
        conn.execute(&format!("UPDATE global_volumes SET {release}"), [])
            .unwrap();
    }
    let mut writer = db.conn().unwrap();
    let held = writer
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    db.maintain_index_storage(&mut conn, &owner);
    assert_eq!(scalar(&conn, "SELECT COUNT(*) FROM global_entries"), 2);
    assert_eq!(scalar(&conn, "PRAGMA busy_timeout"), 173);
    held.rollback().unwrap();
    // Even a newly introduced cascading child must not lose an association.
    conn.execute_batch(
        "CREATE TABLE unknown_history(entry TEXT REFERENCES global_entries(id) ON DELETE CASCADE);
        INSERT INTO unknown_history SELECT id FROM global_entries WHERE size=1",
    )
    .unwrap();
    db.maintain_index_storage(&mut conn, &owner);
    assert_eq!(scalar(&conn, "SELECT COUNT(*) FROM unknown_history"), 1);
    conn.execute_batch("DROP TABLE unknown_history").unwrap();
    db.maintain_index_storage(&mut conn, &owner);
    assert_eq!(scalar(&conn, "SELECT COUNT(*) FROM global_entries"), 1);
    assert_eq!(scalar(&conn, "PRAGMA busy_timeout"), 173);
    assert_consistent(&conn);
}

#[test]
fn pinned_wal_allows_bounded_collection_without_changing_reader_snapshot() {
    let (_cleanup, db, owner) = fixture(1);
    let mut reader = db.conn().unwrap();
    let mut writer = db.conn().unwrap();
    writer.busy_timeout(Duration::ZERO).unwrap();
    let snapshot = reader.transaction().unwrap();
    let count = "SELECT COUNT(*) FROM global_entries";
    assert_eq!(scalar(&snapshot, count), 2);
    writer
        .execute("UPDATE global_entries SET last_seen_at=15 WHERE size=0", [])
        .unwrap();
    assert!(!db.trim_recyclable_wal(&writer, 1).unwrap());
    db.maintain_index_without_wait(&mut writer, &owner, 1, &|| false)
        .unwrap();
    assert_eq!(scalar(&writer, count), 1);
    assert_eq!(scalar(&snapshot, count), 2);
    snapshot.commit().unwrap();
    assert_consistent(&writer);
}

#[test]
fn wal_reclamation_preserves_a_pinned_snapshot_and_retries_without_a_new_write() {
    let (_cleanup, db, _) = fixture(1);
    // Checkout can start an asynchronous min_idle replacement. Its
    // journal_mode probe is another SQLite reader, so releasing the test
    // snapshot alone would not establish an idle checkpoint boundary.
    // Finish configuring every handle before pinning either read mark.
    db.for_each_test_connection(|conn| {
        assert!(conn.is_autocommit());
        assert_eq!(scalar(conn, "PRAGMA foreign_keys"), 1);
        Ok(())
    })
    .unwrap();
    let mut later_reader = db.conn().unwrap();
    let mut reader = db.conn().unwrap();
    let writer = db.conn().unwrap();
    writer.busy_timeout(Duration::ZERO).unwrap();
    let snapshot = reader.transaction().unwrap();
    assert_eq!(
        scalar(
            &snapshot,
            "SELECT last_seen_at FROM global_entries WHERE size=0"
        ),
        5
    );
    writer
        .execute("UPDATE global_entries SET last_seen_at=15 WHERE size=0", [])
        .unwrap();
    let before = sqlite_wal_file_bytes(db.path());
    assert!(before > 0);
    assert!(db.trim_recyclable_wal(&writer, before).unwrap());
    assert_eq!(sqlite_wal_file_bytes(db.path()), before);
    assert!(!db.trim_recyclable_wal(&writer, 1).unwrap());
    assert_eq!(
        scalar(
            &snapshot,
            "SELECT last_seen_at FROM global_entries WHERE size=0"
        ),
        5
    );
    // A second reader at the newer end mark can still prevent TRUNCATE
    // after the older reader releases. Prove both cases without sleeps,
    // retry loops, changing the busy timeout or performing another write.
    let later = later_reader.transaction().unwrap();
    let observed = "SELECT last_seen_at FROM global_entries WHERE size=0";
    assert_eq!(scalar(&later, observed), 15);
    snapshot.commit().unwrap();
    assert!(!db.trim_recyclable_wal(&writer, 1).unwrap());
    assert_eq!(scalar(&later, observed), 15);
    assert!(sqlite_wal_file_bytes(db.path()) > 0);
    later.commit().unwrap();
    assert_eq!(scalar(&writer, "PRAGMA busy_timeout"), 0);
    assert!(db.trim_recyclable_wal(&writer, 1).unwrap());
    let after = sqlite_wal_file_bytes(db.path());
    eprintln!("storage_budget pinned_wal_bytes={before} released_wal_bytes={after}");
    assert_eq!(after, 0);
    assert_eq!(
        scalar(
            &writer,
            "SELECT last_seen_at FROM global_entries WHERE size=0"
        ),
        15
    );
    assert_consistent(&writer);
}

fn measure(conn: &Connection, db: &Database, stage: &str) -> i64 {
    let entries = scalar(
        conn,
        "SELECT sum(pgsize) FROM dbstat WHERE name='global_entries'",
    );
    let indexes = scalar(conn, "SELECT sum(pgsize) FROM dbstat WHERE name GLOB 'idx_global_entries_*' OR name GLOB 'sqlite_autoindex_global_entries_*'");
    let fts = scalar(
        conn,
        "SELECT sum(pgsize) FROM dbstat WHERE name GLOB 'global_entries_fts_*'",
    );
    eprintln!("storage_budget {stage} entries={entries} secondary_and_primary_indexes={indexes} fts={fts} pages={} free_pages={} page_size={} wal={}",
        scalar(conn,"PRAGMA page_count"),scalar(conn,"PRAGMA freelist_count"),scalar(conn,"PRAGMA page_size"),sqlite_wal_file_bytes(db.path()));
    entries + indexes
}

#[test]
fn bounded_windows_pass_protected_rows_and_free_pages_for_reuse() {
    let (_cleanup, db, owner) = fixture(2_048);
    let mut conn = db.conn().unwrap();
    conn.execute(
        "UPDATE global_entries SET scope_decision='undetermined' WHERE size BETWEEN 1 AND ?1",
        [SCAN_ROWS],
    )
    .unwrap();
    let plan = conn
        .query_row(
            &format!("EXPLAIN QUERY PLAN {SCAN}"),
            params![owner.volume_id, 0, 10, SCAN_ROWS, 0],
            |r| r.get::<_, String>(3),
        )
        .unwrap();
    assert!(
        plan.contains("idx_global_entries_volume") && plan.contains("rowid>"),
        "{plan}"
    );
    eprintln!("storage_budget fixture_rows=2049 plan={plan}");
    let initial_bytes = measure(&conn, &db, "before");
    let mut stale = 2_048;
    for pass in 0..256 {
        db.maintain_index_storage(&mut conn, &owner);
        let remaining = scalar(
            &conn,
            "SELECT COUNT(*) FROM global_entries WHERE is_stale=1",
        );
        assert!((0..=MAX_DELETIONS as i64).contains(&(stale - remaining)));
        if pass == 0 {
            assert_eq!(remaining, stale, "first scan window is fully protected");
        }
        stale = remaining;
        if stale == SCAN_ROWS {
            break;
        }
    }
    assert_eq!(stale, SCAN_ROWS);
    assert_eq!(scalar(&conn, "SELECT COUNT(*) FROM global_entries_fts WHERE global_entries_fts MATCH 'retireddocument'"), SCAN_ROWS);
    assert!(measure(&conn, &db, "after") < initial_bytes);
    assert_consistent(&conn);
}

#[test]
fn large_children_and_cancellation_preserve_references_and_retry_the_same_window() {
    let (_cleanup, db, owner) = fixture(70);
    let mut conn = db.conn().unwrap();
    conn.execute_batch(
        "WITH RECURSIVE ids(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM ids WHERE i<65537)
        INSERT INTO managed_scopes(id,path,global_entry_id,created_at,updated_at)
        SELECT 's'||i,'F:/isolated/'||i,(SELECT id FROM global_entries WHERE size=1),1,1 FROM ids;",
    )
    .unwrap();
    let checks = std::cell::Cell::new(0usize);
    db.maintain_index_storage_cancellable(&mut conn, &owner, &|| {
        checks.set(checks.get() + 1);
        checks.get() >= 10
    });
    assert!(checks.get() >= 10);
    assert_eq!(scalar(&conn, "SELECT COUNT(*) FROM global_entries"), 71);
    assert!(db.stale_index_scan_positions.lock().unwrap().is_empty());
    db.maintain_index_storage(&mut conn, &owner);
    let remaining = scalar(&conn, "SELECT COUNT(*) FROM global_entries");
    assert!((7..71).contains(&remaining));
    for _ in 0..70 {
        if scalar(&conn, "SELECT COUNT(*) FROM global_entries") == 2 {
            break;
        }
        db.maintain_index_storage(&mut conn, &owner);
    }
    assert_eq!(scalar(&conn, "SELECT COUNT(*) FROM global_entries"), 2);
    assert_eq!(
        scalar(
            &conn,
            "SELECT COUNT(*) FROM managed_scopes WHERE global_entry_id IS NOT NULL"
        ),
        65537
    );
    assert_consistent(&conn);
}

#[test]
fn scan_hints_are_bounded_and_disabling_a_volume_preserves_all_history() {
    let (_cleanup, db, owner) = fixture(SCAN_ROWS as usize + 1);
    let mut conn = db.conn().unwrap();
    conn.execute(
        "UPDATE global_entries SET is_directory=1 WHERE is_stale=1",
        [],
    )
    .unwrap();
    {
        let mut hints = db.stale_index_scan_positions.lock().unwrap();
        for i in 0..MAX_SCAN_HINTS {
            hints.insert(format!("inactive-{i}"), 1);
        }
    }
    db.maintain_index_storage(&mut conn, &owner);
    {
        let hints = db.stale_index_scan_positions.lock().unwrap();
        assert!(hints.contains_key(&owner.volume_id));
        assert_eq!(hints.len(), MAX_SCAN_HINTS);
    }
    drop(conn);
    db.set_global_volume_enabled(&owner.volume_id, false)
        .unwrap();
    let mut conn = db.conn().unwrap();
    db.maintain_index_storage(&mut conn, &owner);
    assert!(!db
        .stale_index_scan_positions
        .lock()
        .unwrap()
        .contains_key(&owner.volume_id));
    assert_eq!(
        scalar(&conn, "SELECT count(*) FROM global_entries"),
        SCAN_ROWS + 2
    );
    assert_consistent(&conn);
}
