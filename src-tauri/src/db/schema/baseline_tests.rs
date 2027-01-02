//! Schema 53 tests exercise the real historical conversions and the current baseline.
use super::*;
use crate::db::upgrade;
use std::sync::{atomic::AtomicBool, Arc};
use std::time::Duration;

fn schema52(conn: &Connection) {
    conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL;")
        .unwrap();
    let guard = upgrade::UpgradeGuard::new(conn, Arc::new(AtomicBool::new(false)), false).unwrap();
    with_migration_transaction(conn, |c| {
        history::upgrade_to_52(c, 0, &guard)?;
        retired::install(c)
    })
    .unwrap();
    assert_eq!(schema_version(conn).unwrap(), 52);
}
fn facts(conn: &Connection) {
    retired::tests::populate_business_rows(conn);
    conn.execute_batch(r#"
UPDATE app_settings SET revision=7,value=json_set(value,
    '$.defaultScanFolders',json('[{"path":"C:/fixture","enabled":true,"physicalRoot":{"volume":"v","object":"obj","birth":10}}]'))
    WHERE key='app_settings_v1';
INSERT INTO app_settings VALUES('synthetic-provider-link','{"credentialRef":"fixture-only"}',1);
INSERT INTO scan_roots(id,normalized_path,display_name,created_at,updated_at) VALUES('root','C:/fixture','隔离',1,1);
INSERT INTO library_root_epoch_state VALUES('root',9,'watcher',4,1);
INSERT INTO library_source_incarnations VALUES('source','verified','windows','v','obj','digest',3,1,1);
INSERT INTO library_legacy_attributions VALUES('claim','f','C:/tagged.txt','source','verified','digest',2,1,1);
INSERT INTO app_settings VALUES('file_personal_metadata:v1:source','{"version":1,"note":"用户笔记","favorite":true,"revision":2}',2);
INSERT INTO library_saved_views(id,display_name,normalized_name,query_spec_version,query_spec_json,created_at,updated_at)
    VALUES('view','My View','my view',2,'{}',1,1);
INSERT INTO scan_sessions(id,status,created_at,updated_at,dedupe_requested,dedupe_dispatch_state)
    VALUES('session','completed',1,2,1,'pending');
INSERT INTO dedupe_runs(id,request_key,parent_scan_session_id,scope_json,scope_hash,status,phase,created_at,updated_at)
    VALUES('run','request','session','{}','hash','queued','collecting',1,1);
INSERT INTO rules(id,name) VALUES('rule','保留');
INSERT INTO organization_plans(id,title,status,source_kind,source_snapshot_revision,requested_count,materialized_count,planner_version,revision,created_at,updated_at)
    VALUES('plan','Retain','draft','explicit',1,1,0,1,1,1,1);
INSERT INTO analysis_runs(id,request_key,scope_json,scope_hash,source_snapshot_json,source_snapshot_hash,detector_set_json,detector_set_hash,status,phase,created_at,updated_at)
    VALUES('analysis','req','{}','h','{}','h','[]','h','completed','completed',1,1);
INSERT INTO analysis_findings(id,finding_key,run_id,detector_id,detector_version,scope_hash,status,tier,category,action_kind,title,reason,confidence,primary_subject_kind,primary_subject_id,created_at,updated_at)
    VALUES('finding','key','analysis','test',1,'h','active','review','size','reveal','test','reason','exact','file','f',1,1);
INSERT INTO operation_batches(id,created_at,status,item_count,is_complete) VALUES ('batch',1,'pending',1,1);
INSERT INTO operation_logs(id,batch_id,operation_type,source_path,target_path,old_name,new_name,status,created_at,path_before,path_after,name_before,name_after,restore_status,restore_phase)
    VALUES ('journal','batch','move','C:/from','C:/to','from','to','success',1,'C:/from','C:/to','from','to','pending','source_claimed');
INSERT INTO cleanup_trash_batches(id,created_at,total_items,total_size,status) VALUES('trash',1,1,8,'pending');
INSERT INTO cleanup_trash_items(id,batch_id,original_path,trash_path,name,size,moved_at,status)
    VALUES('safe','trash','C:/from','C:/fixture/trash','from',8,1,'moved');
INSERT INTO file_workspace_sync_baselines VALUES('pair','a.txt','{}','{}','batch',1);
UPDATE global_volumes SET enabled=1,scope_authorization_state='authorized' WHERE id='v';
INSERT INTO ai_jobs(id,global_entry_id,managed_scope_id,input_fingerprint,provider,status,created_at)
    VALUES('pending','entry','scope','other','local','running',2);
INSERT INTO global_index_generation_heads(volume_id) VALUES('v');
"#).unwrap();
}

fn rows(c: &Connection, sql: &str) -> Vec<Vec<String>> {
    let mut s = c.prepare(sql).unwrap();
    let n = s.column_count();
    s.query_map([], |r| {
        Ok((0..n)
            .map(|i| format!("{:?}", r.get::<_, rusqlite::types::Value>(i).unwrap()))
            .collect())
    })
    .unwrap()
    .collect::<Result<Vec<_>, _>>()
    .unwrap()
}
fn snapshot(c: &Connection) -> Vec<(String, Vec<Vec<String>>)> {
    let mut s=c.prepare("SELECT name FROM pragma_table_list WHERE schema='main' AND type='table' AND name NOT GLOB 'sqlite_*' AND name NOT GLOB 'global_index_generation*' ORDER BY name").unwrap();
    s.query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|name| {
            let name = name.unwrap();
            let data = rows(c, &format!("SELECT * FROM {name} ORDER BY 1"));
            (name, data)
        })
        .collect()
}

fn contract(c: &Connection) -> std::collections::BTreeMap<String, String> {
    let mut stmt = c
        .prepare("SELECT name,sql FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*' ORDER BY name")
        .unwrap();
    stmt.query_map([], |r| {
        let sql: String = r.get(1)?;
        // SQLite quotes names on the historical automation RENAME path.
        Ok((
            r.get(0)?,
            schema_sql_signature(
                &sql.replace("\"automation_runs\"", "automation_runs")
                    .replace("\"automation_intents\"", "automation_intents"),
            ),
        ))
    })
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

fn verify(c: &Connection) {
    assert_eq!(schema_version(c).unwrap(), CURRENT_SCHEMA_VERSION);
    assert_eq!(
        c.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
    assert!(rows(c, "PRAGMA foreign_key_check").is_empty());
    for table in ["files_fts", "global_entries_fts", "content_artifact_fts"] {
        c.execute_batch(&format!(
            "INSERT INTO {table}({table},rank) VALUES('integrity-check',1)"
        ))
        .unwrap();
    }
    retired::require_absent(c).unwrap();
}
#[test]
fn fresh_and_52_converge_on_all_business_ddl_and_seed_keys() {
    let db = Connection::open_in_memory().unwrap();
    let fresh = Connection::open_in_memory().unwrap();
    schema52(&db);
    migrate(&db).unwrap();
    migrate(&fresh).unwrap();
    let actual = contract(&db);
    let expected = contract(&fresh);
    assert_eq!(
        actual.keys().collect::<Vec<_>>(),
        expected.keys().collect::<Vec<_>>()
    );
    for (k, v) in expected {
        assert_eq!(actual[&k], v, "{k}");
    }
    for ((name, a), (_, b)) in snapshot(&fresh).into_iter().zip(snapshot(&db)) {
        assert_eq!(a.len(), b.len(), "{name}");
        if let Some(first) = a.first() {
            assert_eq!(first[0], b[0][0], "{name}");
            if name == "app_settings" {
                assert_eq!(a, b);
            }
        }
    }
    for c in [&fresh, &db] {
        verify(c);
        let schema_cookie = rows(c, "PRAGMA schema_version");
        let changes = c.total_changes();
        migrate(c).unwrap();
        assert_eq!(schema_cookie, rows(c, "PRAGMA schema_version"));
        assert_eq!(changes, c.total_changes());
    }
}

#[test]
fn all_child_keys_have_full_prefixes_and_indexed_lookups() {
    let c = Connection::open_in_memory().unwrap();
    migrate(&c).unwrap();
    let mut stmt=c.prepare("SELECT s.name,k.id,group_concat(k.[from],',' ORDER BY k.seq)
        FROM sqlite_schema s,pragma_foreign_key_list(s.name) k WHERE s.type='table' GROUP BY s.name,k.id").unwrap();
    let fks = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(2)?)))
        .unwrap();
    let mut count = 0;
    for fk in fks {
        let (table, key) = fk.unwrap();
        let cols = key.split(',').collect::<Vec<_>>();
        let prefix:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM pragma_index_list(?1) i WHERE i.partial=0
             AND (SELECT group_concat(name,',' ORDER BY seqno) FROM pragma_index_xinfo(i.name) WHERE key AND seqno<?2)=?3)",
            params![table,cols.len() as i64,key],|r|r.get(0)).unwrap();
        assert!(prefix, "{table}({key})");
        let filters = cols
            .iter()
            .map(|k| format!("{k}='fixture'"))
            .collect::<Vec<_>>()
            .join(" AND ");
        let plan = rows(
            &c,
            &format!("EXPLAIN QUERY PLAN SELECT 1 FROM {table} WHERE {filters}"),
        );
        assert!(
            format!("{plan:?}").contains("SEARCH"),
            "{table}({key}): {plan:?}"
        );
        count += 1;
    }
    assert!(count >= 40);
}
#[test]
fn wal_backup_restores_52_and_preserves_business_rows_and_search() {
    let path = std::env::temp_dir().join(format!("schema53-{}.sqlite", uuid::Uuid::new_v4()));
    let db = Connection::open(&path).unwrap();
    schema52(&db);
    db.execute_batch("PRAGMA wal_autocheckpoint=0").unwrap();
    facts(&db);
    let before = snapshot(&db);
    let mut backup = Connection::open_in_memory().unwrap();
    rusqlite::backup::Backup::new(&db, &mut backup)
        .unwrap()
        .run_to_completion(64, Duration::from_millis(1), None)
        .unwrap();
    let mut restored = Connection::open_in_memory().unwrap();
    rusqlite::backup::Backup::new(&backup, &mut restored)
        .unwrap()
        .run_to_completion(64, Duration::from_millis(1), None)
        .unwrap();
    restored.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    let other = Connection::open(&path).unwrap();
    other.busy_timeout(Duration::ZERO).unwrap();
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(migrate(&other).is_err());
    db.execute_batch("ROLLBACK").unwrap();
    let no_space = upgrade::with_test_capacity(0, || migrate(&db));
    assert!(no_space.unwrap_err().to_string().contains("free space"));
    assert!(open_schema(&db, Arc::new(AtomicBool::new(false)), false).is_err());
    assert!(migrate_with_cancellation(&db, Arc::new(AtomicBool::new(true))).is_err());
    for c in [&db, &restored] {
        assert_eq!(schema_version(c).unwrap(), 52);
        assert_eq!(snapshot(c), before);
        migrate(c).unwrap();
        verify(c);
        assert_eq!(snapshot(c), before);
        assert_eq!(
            rows(
                c,
                "SELECT rowid FROM global_entries_fts WHERE global_entries_fts MATCH 'legacytoken'"
            )
            .len(),
            1
        );
        assert_eq!(
            rows(
                c,
                "SELECT rowid FROM files_fts WHERE files_fts MATCH 'tagged'"
            )
            .len(),
            1
        );
    }
    assert_eq!(schema_version(&other).unwrap(), 53);
    drop(other);
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn conflict_experiment_or_late_failure_keeps_52_and_all_dependencies() {
    for conflict in [
        "CREATE TABLE external_history(ref TEXT REFERENCES global_index_generations(generation_id))",
        "CREATE VIEW external_reader AS SELECT * FROM global_index_generation_heads",
        "INSERT INTO global_index_generations(generation_id,volume_id,stable_volume_id,source_provider,operation_revision,operation_owner_id,rebuild_intent_revision,capture_kind,created_at)
        VALUES('draft','v','stable','test',1,'owner',0,'rebuild',1)",
        "DROP TRIGGER global_index_generation_entries_no_delete",
        "CREATE INDEX idx_duplicate_groups_last_built_run_id ON duplicate_groups(id)",
        "DROP INDEX idx_files_path; CREATE UNIQUE INDEX idx_files_path ON files(name)",
    ]{
        let db=Connection::open_in_memory().unwrap();
        schema52(&db);
        facts(&db);
        db.execute_batch(conflict).unwrap();
        let ddl=contract(&db);
        let before=snapshot(&db);
        let experiment=rows(&db,"SELECT * FROM global_index_generations");
        assert!(migrate(&db).is_err(),"{conflict}");
        assert_eq!(schema_version(&db).unwrap(),52);
        assert_eq!(contract(&db),ddl);
        assert_eq!(snapshot(&db),before);
        assert_eq!(rows(&db,"SELECT * FROM global_index_generations"),experiment);
    }
}

#[test]
fn files_fts_tracks_case_moves_and_deletes_without_observation_rewrite() {
    let c = Connection::open_in_memory().unwrap();
    migrate(&c).unwrap();
    c.execute_batch("INSERT INTO files(id,path,name) VALUES('f','F:/甲/Alpha.txt','Alpha.txt')")
        .unwrap();
    let before = c.total_changes();
    c.execute_batch("UPDATE files SET last_seen_at=1,name=name,path=path,is_stale=1; UPDATE files SET is_stale=0").unwrap();
    assert_eq!(c.total_changes() - before, 2);
    c.execute_batch("UPDATE files SET name='ALPHA.txt',path='F:/甲/ALPHA.txt'")
        .unwrap();
    verify(&c);
    c.execute_batch("UPDATE files SET name='新文件.pdf',path='F:/乙/新文件.pdf',extension='pdf'")
        .unwrap();
    assert!(rows(
        &c,
        "SELECT rowid FROM files_fts WHERE files_fts MATCH 'alpha'"
    )
    .is_empty());
    assert_eq!(
        rows(
            &c,
            "SELECT rowid FROM files_fts WHERE files_fts MATCH '新文件'"
        )
        .len(),
        1
    );
    c.execute_batch("DELETE FROM files").unwrap();
    verify(&c);
}

#[test]
fn unversioned_objects_negative_version_and_corruption_are_not_reinitialized() {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE sqliteX_unknown(original TEXT)")
        .unwrap();
    assert!(migrate(&c).is_err());
    assert_eq!(schema_version(&c).unwrap(), 0);
    c.execute_batch("PRAGMA user_version=-1").unwrap();
    assert!(migrate(&c).is_err());
    assert_eq!(schema_version(&c).unwrap(), -1);
    let path = std::env::temp_dir().join(format!("bad-{}.sqlite", uuid::Uuid::new_v4()));
    let data = [0x41u8; 512];
    std::fs::write(&path, data).unwrap();
    assert!(migrate(&Connection::open(&path).unwrap()).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), data);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn current_schema_rejects_redefined_columns_constraints_indexes_and_triggers() {
    for (name, change) in [
        ("rules", "ALTER TABLE rules RENAME COLUMN name TO unexpected_name"),
        ("operation_batches", "DROP TABLE operation_batches;
            CREATE TABLE operation_batches(id TEXT PRIMARY KEY, created_at INTEGER NOT NULL,
             status TEXT NOT NULL, item_count INTEGER NOT NULL DEFAULT 0 CHECK(item_count>=0),
             is_complete INTEGER NOT NULL DEFAULT 0 CHECK(is_complete IN(0,1,2)))"),
        ("idx_files_name", "DROP INDEX idx_files_name; CREATE INDEX idx_files_name ON files(extension)"),
        ("files_ai", "DROP TRIGGER files_ai; CREATE TRIGGER files_ai AFTER INSERT ON files BEGIN SELECT 1; END"),
    ] {
        let db = Connection::open_in_memory().unwrap();
        migrate(&db).unwrap();
        db.execute_batch(change).unwrap();
        let before = contract(&db);
        let error = migrate(&db).unwrap_err();
        assert!(error.to_string().contains(name), "{name}: {error}");
        assert_eq!(contract(&db), before);
        assert_eq!(schema_version(&db).unwrap(), 53);
    }
}

#[test]
fn authentic_35_preserves_history_and_retention_does_not_discard_pending_recovery() {
    let path = std::env::temp_dir().join(format!("batch35-{}.sqlite3", uuid::Uuid::new_v4()));
    let old = historical_fixture::open35(&path);
    old.execute_batch("
        INSERT INTO operation_batches(id,created_at,status)
          VALUES ('normal',4102444800000,'success'),('earlier',1,'success'),('pending',1,'pending');
        INSERT INTO operation_logs(id,batch_id,operation_type,source_path,target_path,old_name,new_name,
          status,created_at,path_before,path_after,name_before,name_after,operation_phase)
          VALUES ('a','normal','move','C:/a','C:/b','a','b','success',4102444800000,'C:/a','C:/b','a','b','completed'),
                 ('b','earlier','move','C:/b','C:/c','b','c','success',4102444800000,'C:/b','C:/c','b','c','completed'),
                 ('c','pending','move','C:/c','C:/d','c','d','pending',1,'C:/c','C:/d','c','d','source_claimed');
    ").unwrap();
    let before = snapshot(&old);
    let mut backup = Connection::open_in_memory().unwrap();
    rusqlite::backup::Backup::new(&old, &mut backup)
        .unwrap()
        .run_to_completion(64, Duration::from_millis(1), None)
        .unwrap();
    assert_eq!(schema_version(&backup).unwrap(), 35);
    assert_eq!(snapshot(&backup), before);
    backup
        .execute_batch("CREATE TABLE file_workspace_sync_baselines(unexpected INTEGER)")
        .unwrap();
    assert!(migrate(&backup).is_err());
    assert_eq!(schema_version(&backup).unwrap(), 35);
    backup
        .execute_batch("DROP TABLE file_workspace_sync_baselines")
        .unwrap();
    assert_eq!(snapshot(&backup), before);
    migrate(&backup).unwrap();
    verify(&backup);
    let db = Database::open(&path).unwrap();
    drop(old);
    for _ in 0..2 {
        let normal = db.get_operation_batch("normal").unwrap().unwrap();
        assert!(normal.is_complete);
        assert_eq!(normal.actual_count, 1);
        assert!(
            !db.get_operation_batch("earlier")
                .unwrap()
                .unwrap()
                .is_complete
        );
        assert_eq!(
            db.get_operation_batch("pending")
                .unwrap()
                .unwrap()
                .actual_count,
            1
        );
        db.prune_operation_logs(30).unwrap();
    }
    drop(db);
    let reopened = Connection::open(&path).unwrap();
    verify(&reopened);
    assert_eq!(rows(&reopened, "SELECT * FROM operation_logs").len(), 3);
    drop(reopened);
    std::fs::remove_file(path).unwrap();
}
