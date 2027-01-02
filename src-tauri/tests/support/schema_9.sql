-- Schema 9 DDL from 524d4e29, src-tauri/src/db.rs, before classification_status.
-- Keep this independent of the current schema. The test supplies its own rows.
CREATE TABLE files (
    id TEXT PRIMARY KEY,
    path TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    extension TEXT NOT NULL DEFAULT '',
    size INTEGER NOT NULL DEFAULT 0,
    mtime INTEGER NOT NULL DEFAULT 0,
    is_dir INTEGER NOT NULL DEFAULT 0 CHECK (is_dir IN (0, 1)),
    state_code INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_files_path ON files(path);
CREATE INDEX idx_files_name ON files(name);
CREATE INDEX idx_files_extension ON files(extension);
CREATE INDEX idx_files_mtime ON files(mtime DESC);
ALTER TABLE files ADD COLUMN file_type TEXT NOT NULL DEFAULT 'Other';
ALTER TABLE files ADD COLUMN purpose TEXT NOT NULL DEFAULT 'Unknown';
ALTER TABLE files ADD COLUMN lifecycle TEXT NOT NULL DEFAULT 'Inbox';
ALTER TABLE files ADD COLUMN context TEXT NOT NULL DEFAULT '';
ALTER TABLE files ADD COLUMN risk_level TEXT NOT NULL DEFAULT 'Normal';
ALTER TABLE files ADD COLUMN suggested_action TEXT NOT NULL DEFAULT 'Keep';
ALTER TABLE files ADD COLUMN suggested_target_path TEXT NOT NULL DEFAULT '';
ALTER TABLE files ADD COLUMN suggested_name TEXT NOT NULL DEFAULT '';
ALTER TABLE files ADD COLUMN confidence REAL NOT NULL DEFAULT 0.5;
ALTER TABLE files ADD COLUMN classification_reason TEXT NOT NULL DEFAULT 'Indexed by Zen Canvas Tauri backend.';
ALTER TABLE files ADD COLUMN matched_rules TEXT NOT NULL DEFAULT '[]';
ALTER TABLE files ADD COLUMN requires_confirmation INTEGER NOT NULL DEFAULT 0;
CREATE INDEX idx_files_file_type ON files(file_type);
CREATE INDEX idx_files_purpose ON files(purpose);
CREATE INDEX idx_files_lifecycle ON files(lifecycle);
CREATE INDEX idx_files_risk_level ON files(risk_level);
CREATE INDEX idx_files_requires_confirmation ON files(requires_confirmation);
CREATE VIRTUAL TABLE files_fts USING fts5(
    name,
    path,
    content='files',
    content_rowid='rowid',
    tokenize='trigram'
);

INSERT INTO files_fts(files_fts) VALUES('rebuild');
CREATE TRIGGER files_ai AFTER INSERT ON files BEGIN
    INSERT INTO files_fts(rowid, name, path) VALUES (new.rowid, new.name, new.path);
END;
CREATE TRIGGER files_ad AFTER DELETE ON files BEGIN
    INSERT INTO files_fts(files_fts, rowid, name, path)
    VALUES('delete', old.rowid, old.name, old.path);
END;
CREATE TRIGGER files_au AFTER UPDATE ON files BEGIN
    INSERT INTO files_fts(files_fts, rowid, name, path)
    VALUES('delete', old.rowid, old.name, old.path);
    INSERT INTO files_fts(rowid, name, path) VALUES (new.rowid, new.name, new.path);
END;
ALTER TABLE files ADD COLUMN ctime INTEGER NOT NULL DEFAULT 0;
CREATE TABLE operation_batches (
    id TEXT PRIMARY KEY,
    created_at INTEGER NOT NULL,
    status TEXT NOT NULL
);
CREATE TABLE operation_logs (
    id TEXT PRIMARY KEY,
    batch_id TEXT NOT NULL,
    operation_type TEXT NOT NULL,
    source_path TEXT NOT NULL,
    target_path TEXT NOT NULL,
    old_name TEXT NOT NULL,
    new_name TEXT NOT NULL,
    status TEXT NOT NULL,
    error_message TEXT,
    created_at INTEGER NOT NULL,
    can_undo INTEGER NOT NULL DEFAULT 0,
    path_before TEXT NOT NULL,
    path_after TEXT NOT NULL,
    name_before TEXT NOT NULL,
    name_after TEXT NOT NULL,
    can_restore INTEGER NOT NULL DEFAULT 0,
    restored_at INTEGER,
    restore_status TEXT NOT NULL DEFAULT 'not_restored',
    restore_error TEXT
);
CREATE INDEX idx_operation_logs_batch_id ON operation_logs(batch_id);
CREATE INDEX idx_operation_logs_created_at ON operation_logs(created_at DESC);
CREATE INDEX idx_operation_logs_restore_status ON operation_logs(restore_status);
ALTER TABLE files ADD COLUMN is_stale INTEGER NOT NULL DEFAULT 0;
ALTER TABLE files ADD COLUMN last_seen_at INTEGER NOT NULL DEFAULT 0;
CREATE INDEX idx_files_is_stale ON files(is_stale);
CREATE INDEX idx_files_last_seen_at ON files(last_seen_at DESC);
ALTER TABLE files ADD COLUMN last_classified_at INTEGER NOT NULL DEFAULT 0;
ALTER TABLE files ADD COLUMN classified_rule_version TEXT NOT NULL DEFAULT '';
ALTER TABLE files ADD COLUMN last_classified_mtime INTEGER NOT NULL DEFAULT 0;
ALTER TABLE files ADD COLUMN last_classified_size INTEGER NOT NULL DEFAULT 0;
CREATE INDEX idx_files_classified_version ON files(classified_rule_version);
CREATE INDEX idx_files_last_classified_at ON files(last_classified_at DESC);
CREATE INDEX idx_files_classification_fingerprint ON files(last_classified_mtime, last_classified_size);
CREATE TABLE rules (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    source TEXT NOT NULL DEFAULT 'user',
    enabled INTEGER NOT NULL DEFAULT 1,
    priority REAL NOT NULL DEFAULT 0,
    weight REAL NOT NULL DEFAULT 0,
    root_operator TEXT NOT NULL DEFAULT 'AND',
    groups_json TEXT NOT NULL DEFAULT '[]',
    action_json TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL DEFAULT '',
    updated_at TEXT NOT NULL DEFAULT ''
);
CREATE INDEX idx_rules_source ON rules(source);
CREATE INDEX idx_rules_enabled ON rules(enabled);
CREATE INDEX idx_rules_priority ON rules(priority DESC);
CREATE TABLE app_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
ALTER TABLE files ADD COLUMN content_hash TEXT NOT NULL DEFAULT '';
CREATE INDEX idx_files_dedupe
ON files(size, content_hash)
WHERE is_dir = 0 AND size > 0;
PRAGMA user_version = 9;
