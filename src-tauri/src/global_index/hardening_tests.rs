use super::models::*;
use crate::db::Database;
use rusqlite::{params, OptionalExtension};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

fn test_db_path() -> PathBuf {
    let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "zen-canvas-managed-ai-hardening-{}-{id}.db",
        std::process::id()
    ))
}

fn volume() -> GlobalVolume {
    GlobalVolume {
        id: "gv_hardening".to_string(),
        platform: "windows".to_string(),
        stable_volume_id: "hardening-volume".to_string(),
        display_name: "Hardening".to_string(),
        mount_path: r"C:\Managed".to_string(),
        filesystem_type: "ntfs".to_string(),
        drive_kind: "fixed".to_string(),
        enabled: true,
        scope_authorization_state: "authorized".to_string(),
        provider: PROVIDER_WINDOWS_MFT_USN.to_string(),
        index_status: INDEX_STATUS_READY.to_string(),
        last_error: None,
        journal_id: Some("1".to_string()),
        journal_cursor: Some("1".to_string()),
        last_full_index_at: Some(1),
        last_incremental_sync_at: Some(1),
        entry_count: 0,
        created_at: 1,
        updated_at: 1,
    }
}

fn entry(path: &str) -> GlobalEntryInput {
    GlobalEntryInput {
        volume_id: "gv_hardening".to_string(),
        platform_file_id: format!("frn:{path}"),
        parent_platform_file_id: "frn:parent".to_string(),
        name: path.rsplit('\\').next().unwrap_or(path).to_string(),
        path: path.to_string(),
        extension: "txt".to_string(),
        is_directory: false,
        size: 42,
        created_at_fs: Some(1),
        modified_at_fs: Some(2),
        file_attributes: 0,
        is_hidden: false,
        is_system: false,
        source_provider: PROVIDER_WINDOWS_MFT_USN.to_string(),
        last_seen_at: 2,
    }
}

fn setup(entry_path: &str) -> (PathBuf, Database, GlobalEntryInput) {
    let path = test_db_path();
    let db = Database::open(&path).expect("open database");
    db.upsert_global_volume(&volume()).expect("insert volume");
    let input = entry(entry_path);
    db.upsert_global_entries_batch(std::slice::from_ref(&input))
        .expect("insert entry");
    (path, db, input)
}

fn job_status(db: &Database) -> String {
    db.conn()
        .expect("connection")
        .query_row(
            "SELECT status FROM ai_jobs ORDER BY created_at LIMIT 1",
            [],
            |row| row.get(0),
        )
        .expect("job status")
}

#[test]
fn canceled_jobs_do_not_revive_when_the_entry_is_reindexed() {
    let (path, db, input) = setup(r"C:\Managed\Canceled\note.txt");
    db.add_managed_scope(AddManagedScopeRequest {
        path: r"C:\Managed\Canceled".to_string(),
        global_entry_id: None,
        enabled: true,
        allow_local_ai: true,
        allow_cloud_ai: false,
    })
    .expect("add scope");
    assert_eq!(db.cancel_managed_ai_queue().expect("cancel jobs"), 1);
    db.conn().unwrap().execute_batch("CREATE TRIGGER protect_history BEFORE UPDATE ON ai_job_items WHEN OLD.status='canceled' BEGIN SELECT RAISE(ABORT,'cancel history rewrite'); END;").unwrap();
    assert_eq!(db.cancel_managed_ai_queue().unwrap(), 0);
    assert_eq!(job_status(&db), AI_JOB_CANCELED);

    db.upsert_global_entries_batch(std::slice::from_ref(&input))
        .expect("reindex entry");
    assert_eq!(job_status(&db), AI_JOB_CANCELED);

    drop(db);
    let _ = std::fs::remove_file(path);
}

#[test]
fn provider_policy_switch_requeues_for_the_current_provider() {
    let (path, db, _) = setup(r"C:\Managed\Provider\note.txt");
    let scope = db
        .add_managed_scope(AddManagedScopeRequest {
            path: r"C:\Managed\Provider".to_string(),
            global_entry_id: None,
            enabled: true,
            allow_local_ai: true,
            allow_cloud_ai: false,
        })
        .expect("add scope");
    db.update_managed_scope_policy(UpdateManagedScopePolicyRequest {
        id: scope.id,
        enabled: None,
        allow_local_ai: Some(false),
        allow_cloud_ai: Some(true),
    })
    .expect("switch provider policy");

    let job = db
        .claim_next_managed_ai_job("cloud")
        .expect("claim cloud job")
        .expect("cloud job available");
    assert_eq!(job.provider, "cloud");

    drop(db);
    let _ = std::fs::remove_file(path);
}

#[test]
fn overlapping_scopes_claim_only_the_most_specific_policy() {
    let (path, db, _) = setup(r"C:\Managed\Shared\note.txt");
    let broad = db
        .add_managed_scope(AddManagedScopeRequest {
            path: r"C:\Managed".to_string(),
            global_entry_id: None,
            enabled: true,
            allow_local_ai: true,
            allow_cloud_ai: false,
        })
        .expect("add broad scope");
    let narrow = db
        .add_managed_scope(AddManagedScopeRequest {
            path: r"C:\Managed\Shared".to_string(),
            global_entry_id: None,
            enabled: true,
            allow_local_ai: true,
            allow_cloud_ai: false,
        })
        .expect("add narrow scope");

    let job = db
        .claim_next_managed_ai_job("local")
        .expect("claim job")
        .expect("job available");
    assert_eq!(job.managed_scope_id, narrow.id);
    assert_ne!(job.managed_scope_id, broad.id);

    drop(db);
    let _ = std::fs::remove_file(path);
}

#[test]
fn disabling_scope_prevents_an_inflight_job_from_completing() {
    let (path, db, _) = setup(r"C:\Managed\Race\note.txt");
    let scope = db
        .add_managed_scope(AddManagedScopeRequest {
            path: r"C:\Managed\Race".to_string(),
            global_entry_id: None,
            enabled: true,
            allow_local_ai: true,
            allow_cloud_ai: false,
        })
        .expect("add scope");
    let job = db
        .claim_next_managed_ai_job("local")
        .expect("claim job")
        .expect("job available");
    db.update_managed_scope_policy(UpdateManagedScopePolicyRequest {
        id: scope.id,
        enabled: Some(false),
        allow_local_ai: None,
        allow_cloud_ai: None,
    })
    .expect("disable scope");

    let result = serde_json::json!({
        "refId": format!("managed:{}", job.global_entry_id),
        "fileType": "document",
        "purpose": "work",
        "lifecycle": "active",
        "riskLevel": "low",
        "suggestedAction": "keep",
        "confidence": 0.9,
        "reason": "test"
    })
    .to_string();
    db.complete_managed_ai_job(&job, "test-model", &result)
        .expect("completion is ignored safely");

    let conn = db.conn().expect("connection");
    let status: String = conn
        .query_row(
            "SELECT status FROM ai_jobs WHERE id = ?1",
            params![job.id],
            |row| row.get(0),
        )
        .expect("job status");
    assert_eq!(status, AI_JOB_BLOCKED_BY_POLICY);
    let analysis: Option<String> = conn
        .query_row(
            "SELECT classification_json FROM ai_analysis_state WHERE global_entry_id = ?1",
            params![job.global_entry_id],
            |row| row.get(0),
        )
        .optional()
        .expect("analysis state")
        .flatten();
    assert!(analysis.is_none());

    drop(conn);
    drop(db);
    let _ = std::fs::remove_file(path);
}

#[test]
fn initial_scope_backfill_caps_jobs_but_manages_every_entry() {
    let path = test_db_path();
    let db = Database::open(&path).expect("open database");
    db.upsert_global_volume(&volume()).expect("insert volume");
    let entries = (0..120)
        .map(|index| entry(&format!(r"C:\Managed\Bulk\file-{index:03}.txt")))
        .collect::<Vec<_>>();
    for batch in entries.chunks(40) {
        db.upsert_global_entries_batch(batch).expect("insert batch");
    }

    db.add_managed_scope(AddManagedScopeRequest {
        path: r"C:\Managed\Bulk".to_string(),
        global_entry_id: None,
        enabled: true,
        allow_local_ai: true,
        allow_cloud_ai: false,
    })
    .expect("add scope");

    let conn = db.conn().expect("connection");
    let managed_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM managed_entries WHERE enabled = 1",
            [],
            |row| row.get(0),
        )
        .expect("managed count");
    let job_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM ai_jobs", [], |row| row.get(0))
        .expect("job count");
    assert_eq!(managed_count, 120);
    assert_eq!(job_count, 100);

    drop(conn);
    drop(db);
    let _ = std::fs::remove_file(path);
}

struct TestDbFile(PathBuf);

impl Drop for TestDbFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn local_scope(path: &str) -> AddManagedScopeRequest {
    AddManagedScopeRequest {
        path: path.into(),
        global_entry_id: None,
        enabled: true,
        allow_local_ai: true,
        allow_cloud_ai: false,
    }
}

#[test]
fn indexed_scope_backfill_paginates_equal_paths_and_literal_wildcards() {
    let file = TestDbFile(test_db_path());
    let db = Database::open(&file.0).unwrap();
    db.upsert_global_volume(&volume()).unwrap();
    let base = r"C:\Managed\预算%_~";
    let mut entries = (0..515)
        .map(|i| {
            let mut item = entry(&format!(r"{base}\tie.txt"));
            item.platform_file_id = format!("mac:dev:1:ino:{i}");
            item
        })
        .collect::<Vec<_>>();
    entries.push(entry(base));
    entries.push(entry(&format!(r"{base}-other\outside.txt")));
    entries.push(entry(r"C:\Managed\预算abc_~\outside.txt"));
    db.upsert_global_entries_batch(&entries).unwrap();
    let conn = db.conn().unwrap();
    let plan: String = conn
        .query_row(
            &format!("EXPLAIN QUERY PLAN {}", super::managed_scope::BACKFILL_SQL),
            params!["a", "a0", "a/", "a", 0, 512],
            |row| row.get(3),
        )
        .unwrap();
    assert!(
        plan.contains("SEARCH") && plan.contains("idx_global_entries_path_normalized"),
        "{plan}"
    );
    drop(conn);
    db.add_managed_scope(local_scope(base)).unwrap();
    let state = db.ai_management_status().unwrap();
    assert_eq!(state.managed_entry_count, 516);
    assert_eq!(state.pending_job_count, 100);
}

#[test]
fn moving_an_unchanged_inode_outside_its_scope_retires_the_claim() {
    let file = TestDbFile(test_db_path());
    let db = Database::open(&file.0).unwrap();
    db.upsert_global_volume(&volume()).unwrap();
    let mut item = entry(r"C:\Managed\Allowed\note.txt");
    item.platform_file_id = "mac:dev:1:ino:1".into();
    db.upsert_global_entries_batch(&[item.clone()]).unwrap();
    db.add_managed_scope(local_scope(r"C:\Managed\Allowed"))
        .unwrap();
    let job = db.claim_next_managed_ai_job("local").unwrap().unwrap();
    item.path = r"C:\Managed\Elsewhere\note.txt".into();
    db.upsert_global_entries_batch(&[item]).unwrap();
    assert_eq!(db.ai_management_status().unwrap().managed_entry_count, 0);
    assert_eq!(job_status(&db), AI_JOB_STALE);
    let result = serde_json::json!({
        "refId": format!("managed:{}", job.global_entry_id),
        "fileType": "document",
        "purpose": "work",
        "lifecycle": "active",
        "riskLevel": "low",
        "suggestedAction": "keep",
        "confidence": 0.9,
        "reason": "test"
    })
    .to_string();
    db.complete_managed_ai_job(&job, "late", &result).unwrap();
    assert_eq!(job_status(&db), AI_JOB_STALE);
    let current: String = db
        .conn()
        .unwrap()
        .query_row("SELECT status FROM ai_job_items", [], |row| row.get(0))
        .unwrap();
    assert_eq!(current, AI_JOB_STALE);
}

#[test]
fn removing_scope_preserves_user_corrections_and_unrelated_disabled_history() {
    let file = TestDbFile(test_db_path());
    let db = Database::open(&file.0).unwrap();
    db.upsert_global_volume(&volume()).unwrap();
    db.upsert_global_entries_batch(&[
        entry(r"C:\Managed\Keep\one.txt"),
        entry(r"C:\Managed\Other\two.txt"),
    ])
    .unwrap();
    let keep = db
        .add_managed_scope(local_scope(r"C:\Managed\Keep"))
        .unwrap();
    let other = db
        .add_managed_scope(local_scope(r"C:\Managed\Other"))
        .unwrap();
    db.conn().unwrap().execute("UPDATE ai_analysis_state SET user_corrected = 1, classification_json = 'manual' WHERE global_entry_id IN (SELECT global_entry_id FROM managed_entries WHERE managed_scope_id = ?1)",params![keep.id]).unwrap();
    db.update_managed_scope_policy(UpdateManagedScopePolicyRequest {
        id: other.id,
        enabled: Some(false),
        allow_local_ai: None,
        allow_cloud_ai: None,
    })
    .unwrap();
    assert!(!db.remove_managed_scope("unknown").unwrap());
    assert!(db.remove_managed_scope(&keep.id).unwrap());
    let counts: (i64,i64) = db.conn().unwrap().query_row(
        "SELECT count(*), sum(user_corrected = 1 AND classification_json = 'manual') FROM ai_analysis_state",[],|r| Ok((r.get(0)?,r.get(1)?))).unwrap();
    assert_eq!(counts, (2, 1));
}

#[test]
fn a_claim_does_not_rewrite_unrelated_jobs_and_restart_recovers_only_running() {
    let file = TestDbFile(test_db_path());
    let db = Database::open(&file.0).unwrap();
    db.upsert_global_volume(&volume()).unwrap();
    db.upsert_global_entries_batch(&[entry(r"C:\Managed\one.txt"), entry(r"C:\Managed\two.txt")])
        .unwrap();
    db.add_managed_scope(local_scope(r"C:\Managed")).unwrap();
    db.conn()
        .unwrap()
        .execute_batch(
            "UPDATE ai_job_items SET updated_at = 1; UPDATE ai_analysis_state SET updated_at = 1;",
        )
        .unwrap();
    db.claim_next_managed_ai_job("local").unwrap().unwrap();
    db.reset_running_managed_ai_jobs().unwrap();
    for table in ["ai_job_items", "ai_analysis_state"] {
        let counts: (i64, i64) = db
            .conn()
            .unwrap()
            .query_row(
                &format!(
                    "SELECT count(*), sum(updated_at = 1) FROM {table} WHERE status = 'pending'"
                ),
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(counts, (2, 1));
    }
}

#[test]
fn reopening_existing_jobs_keeps_consent_boundaries_and_recovers_only_interrupted_work() {
    let file = TestDbFile(test_db_path());
    {
        let db = Database::open(&file.0).unwrap();
        db.upsert_global_volume(&volume()).unwrap();
        for folder in ["Running", "Pending", "Granted"] {
            let root = format!(r"C:\Managed\{folder}");
            db.upsert_global_entries_batch(&[entry(&format!(r"{root}\note.txt"))])
                .unwrap();
            db.add_managed_scope(local_scope(&root)).unwrap();
        }
        let conn = db.conn().unwrap();
        conn.execute_batch(
            r"
            UPDATE ai_jobs SET status='running' WHERE managed_scope_id IN
                (SELECT id FROM managed_scopes WHERE path LIKE '%Running');
            UPDATE managed_entries SET enabled=0 WHERE managed_scope_id IN
                (SELECT id FROM managed_scopes WHERE path NOT LIKE '%Granted');
        ",
        )
        .unwrap();
    }
    let db = Database::open(&file.0).unwrap();
    db.reset_running_managed_ai_jobs().unwrap();
    let active = db.claim_next_managed_ai_job("local").unwrap().unwrap();
    assert!(active.path.contains("Granted"));
    assert!(db.claim_next_managed_ai_job("local").unwrap().is_none());
    let conn = db.conn().unwrap();
    let counts: (i64, i64, i64) = conn
        .query_row(
            "SELECT count(*), sum(status='blocked_by_policy'),sum(status='pending') FROM ai_jobs",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(counts, (3, 1, 1));
}
