use fylura_tauri::db::Database;
use rusqlite::Connection;
use std::path::{Path, PathBuf};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        // Concurrent tests can see the same clock tick on macOS. Exclusively
        // create the directory before any SQLite connection or sidecar.
        let dir = std::env::temp_dir().join(format!("fylura-schema9-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).expect("exclusive schema 9 directory");
        Self(dir)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn schema_migration_adds_classification_status_and_preserves_existing_state() {
    let fixture = Fixture::new();
    let path = fixture.0.join("valid.sqlite3");
    create_schema_9_database(&path);

    let db = Database::open(&path).expect("migrate schema 9 database");
    let conn = Connection::open(db.path()).expect("open migrated database");

    let version: i64 = conn
        .query_row("SELECT user_version FROM pragma_user_version", [], |row| {
            row.get(0)
        })
        .expect("schema version");
    let (status_type, status_notnull): (String, i64) = conn
        .query_row(
            "SELECT type, \"notnull\" FROM pragma_table_info('files') WHERE name = 'classification_status'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("classification_status column");
    let unclassified_status: String = conn
        .query_row(
            "SELECT classification_status FROM files WHERE id = 'file-unclassified'",
            [],
            |row| row.get(0),
        )
        .expect("unclassified status");
    let classified_status: String = conn
        .query_row(
            "SELECT classification_status FROM files WHERE id = 'file-classified'",
            [],
            |row| row.get(0),
        )
        .expect("classified status");

    let cleanup_table_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_schema WHERE type = 'table' AND name IN ('cleanup_trash_batches', 'cleanup_trash_items')",
            [],
            |row| row.get(0),
        )
        .expect("cleanup trash tables");

    assert_eq!(
        version,
        i64::from(fylura_tauri::db::SUPPORTED_SCHEMA_VERSION)
    );
    assert_eq!(cleanup_table_count, 2);
    assert_eq!(status_type, "TEXT");
    assert_eq!(status_notnull, 1);
    assert_eq!(unclassified_status, "unclassified");
    assert_eq!(classified_status, "classified");
    let indexed_id: String = conn
        .query_row(
            "SELECT files.id FROM files_fts JOIN files ON files.rowid = files_fts.rowid
             WHERE files_fts MATCH 'resume'",
            [],
            |row| row.get(0),
        )
        .expect("legacy row is still searchable");
    assert_eq!(indexed_id, "file-classified");
}

#[test]
fn schema_9_missing_classification_index_is_rejected_without_advancing_version() {
    let fixture = Fixture::new();
    let path = fixture.0.join("missing-index.sqlite3");
    create_schema_9_database(&path);
    Connection::open(&path)
        .unwrap()
        .execute_batch("DROP INDEX idx_files_classification_fingerprint")
        .unwrap();
    let Err(error) = Database::open(&path) else {
        panic!("accepted an incomplete schema 9 database");
    };
    assert!(
        error
            .to_string()
            .contains("schema_object_missing:idx_files_classification_fingerprint"),
        "{error}"
    );
    let conn = Connection::open(&path).unwrap();
    let snapshot: (i64, i64, i64) = conn
        .query_row(
            "SELECT user_version, (SELECT count(*) FROM files),
             (SELECT count(*) FROM pragma_table_info('files') WHERE name = 'classification_status')
             FROM pragma_user_version",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(snapshot, (9, 2, 0));
}

fn create_schema_9_database(path: &Path) {
    let conn = Connection::open(path).expect("open schema 9 database");
    conn.execute_batch(include_str!("support/schema_7.sql"))
        .expect("install historical schema 7");
    conn.execute_batch(include_str!("support/schema_9.sql"))
        .expect("install historical schema 9");
    conn.execute_batch(
        r#"
        INSERT INTO files (
            id, path, name, extension, size, purpose, lifecycle, matched_rules,
            last_classified_at, classified_rule_version, last_classified_mtime, last_classified_size
        )
        VALUES
            ('file-unclassified', '/legacy/unclassified.txt', 'unclassified.txt', 'txt', 128, 'Unknown', 'Inbox', '[]', 0, '', 0, 0),
            ('file-classified', '/legacy/resume.pdf', 'resume.pdf', 'pdf', 2048, 'Career', 'Reference', '["Career"]', 1900000000, 'legacy-rule-version', 1900000000, 2048);
        "#,
    )
    .expect("create schema 9 database");
}
