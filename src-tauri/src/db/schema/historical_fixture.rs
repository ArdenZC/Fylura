//! Database created by schema::migrate, not by modifying a current database.
//! Source d7c96c1481caf5105ce82702ca95c2998d83b6cf, src-tauri/src/db/schema.rs
//! (blob b62bb0510dc6fc19ba9ea689b2d3f620805ae991). Compile that module
//! unchanged with rusqlite, bundled FTS5, serde_json and blake3. The isolated
//! harness provides DbError conversions and app_settings_v1 with an empty
//! defaultScanFolders array. Run migrate on an empty file with foreign keys
//! enabled, close the connection and gzip the resulting SQLite file (mtime 0).
//! All business data used by tests is inserted into disposable copies.
use rusqlite::Connection;
use std::path::Path;

pub(in crate::db) fn open35(path: &Path) -> Connection {
    let data = include_bytes!("../../../tests/fixtures/schema35.sqlite3.gz");
    let mut output = std::fs::File::create_new(path).unwrap();
    std::io::copy(
        &mut flate2::read::GzDecoder::new(data.as_slice()),
        &mut output,
    )
    .unwrap();
    drop(output);
    let conn = Connection::open(path).unwrap();
    assert_eq!(super::schema_version(&conn).unwrap(), 35);
    assert_eq!(conn.query_row("SELECT count(*) FROM sqlite_schema WHERE name IN ('automation_runs','automation_intents','file_workspace_basket')", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    conn.execute_batch(
        "PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0",
    )
    .unwrap();
    conn
}
