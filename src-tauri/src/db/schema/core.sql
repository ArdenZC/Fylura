-- Direct-install definitions for the pre-ledger core. Keep historical ALTERs
-- and data conversions in history.rs. Later domains share their Rust builders.

CREATE TABLE files (
    id TEXT PRIMARY KEY,
    path TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    extension TEXT NOT NULL DEFAULT '',
    size INTEGER NOT NULL DEFAULT 0,
    mtime INTEGER NOT NULL DEFAULT 0,
    is_dir INTEGER NOT NULL DEFAULT 0 CHECK (is_dir IN (0, 1)),
    state_code INTEGER NOT NULL DEFAULT 0,
    file_type TEXT NOT NULL DEFAULT 'Other',
    purpose TEXT NOT NULL DEFAULT 'Unknown',
    lifecycle TEXT NOT NULL DEFAULT 'Inbox',
    context TEXT NOT NULL DEFAULT '',
    risk_level TEXT NOT NULL DEFAULT 'Normal',
    suggested_action TEXT NOT NULL DEFAULT 'Keep',
    suggested_target_path TEXT NOT NULL DEFAULT '',
    suggested_name TEXT NOT NULL DEFAULT '',
    confidence REAL NOT NULL DEFAULT 0.5,
    classification_reason TEXT NOT NULL DEFAULT 'Indexed by Fylura Tauri backend.',
    matched_rules TEXT NOT NULL DEFAULT '[]',
    requires_confirmation INTEGER NOT NULL DEFAULT 0,
    ctime INTEGER NOT NULL DEFAULT 0,
    is_stale INTEGER NOT NULL DEFAULT 0,
    last_seen_at INTEGER NOT NULL DEFAULT 0,
    last_classified_at INTEGER NOT NULL DEFAULT 0,
    classified_rule_version TEXT NOT NULL DEFAULT '',
    last_classified_mtime INTEGER NOT NULL DEFAULT 0,
    last_classified_size INTEGER NOT NULL DEFAULT 0,
    content_hash TEXT NOT NULL DEFAULT '',
    classification_status TEXT NOT NULL DEFAULT 'unclassified' CHECK (classification_status IN ('unclassified', 'classified')), filesystem_observation_key TEXT CHECK(filesystem_observation_key IS NULL OR length(filesystem_observation_key)=64));
CREATE INDEX idx_files_name ON files(name);
CREATE INDEX idx_files_extension ON files(extension);
CREATE INDEX idx_files_mtime ON files(mtime DESC);
CREATE INDEX idx_files_file_type ON files(file_type);
CREATE INDEX idx_files_purpose ON files(purpose);
CREATE INDEX idx_files_lifecycle ON files(lifecycle);
CREATE INDEX idx_files_risk_level ON files(risk_level);
CREATE INDEX idx_files_requires_confirmation ON files(requires_confirmation);
CREATE INDEX idx_files_is_stale ON files(is_stale);
CREATE INDEX idx_files_last_seen_at ON files(last_seen_at DESC);
CREATE INDEX idx_files_classified_version ON files(classified_rule_version);
CREATE INDEX idx_files_last_classified_at ON files(last_classified_at DESC);
CREATE INDEX idx_files_classification_fingerprint ON files(last_classified_mtime, last_classified_size);
CREATE INDEX idx_files_dedupe
ON files(size, content_hash)
WHERE is_dir = 0 AND size > 0;
CREATE INDEX idx_files_active_mtime
ON files(is_stale, mtime DESC);
CREATE INDEX idx_files_lifecycle_mtime
ON files(is_stale, lifecycle, mtime DESC);
CREATE INDEX idx_files_action_mtime
ON files(is_stale, suggested_action, mtime DESC);
CREATE INDEX idx_files_review_mtime
ON files(is_stale, requires_confirmation, suggested_action, mtime DESC);
CREATE INDEX idx_files_risk_mtime
ON files(is_stale, risk_level, mtime DESC);
CREATE INDEX idx_files_scope_path
ON files(is_stale, path);

CREATE TABLE operation_batches (
    id TEXT PRIMARY KEY,
    created_at INTEGER NOT NULL,
    status TEXT NOT NULL,
    item_count INTEGER NOT NULL DEFAULT 0 CHECK (item_count >= 0),
    is_complete INTEGER NOT NULL DEFAULT 0 CHECK (is_complete IN (0, 1))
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
    restore_error TEXT,
    source_size INTEGER,
    source_modified_ns TEXT,
    source_platform_file_id TEXT,
    source_quick_hash TEXT,
    target_platform_file_id TEXT,
    source_full_hash TEXT,
    target_full_hash TEXT,
    source_claim_path TEXT,
    operation_phase TEXT NOT NULL DEFAULT 'completed',
    claim_created_at TEXT,
    claim_platform_file_id TEXT,
    claim_full_hash TEXT,
    restore_claim_path TEXT,
    restore_phase TEXT NOT NULL DEFAULT 'idle',
    restore_claim_created_at TEXT,
    restore_claim_platform_file_id TEXT,
    restore_claim_full_hash TEXT,
    source_platform_volume_id TEXT,
    target_platform_volume_id TEXT,
    claim_platform_volume_id TEXT,
    restore_claim_platform_volume_id TEXT
);
CREATE INDEX idx_operation_logs_batch_id ON operation_logs(batch_id);
CREATE INDEX idx_operation_logs_created_at ON operation_logs(created_at DESC);
CREATE INDEX idx_operation_logs_restore_status ON operation_logs(restore_status);
CREATE TRIGGER operation_logs_batch_guard_insert
BEFORE INSERT ON operation_logs
WHEN NOT EXISTS (SELECT 1 FROM operation_batches WHERE id = NEW.batch_id)
BEGIN SELECT RAISE(ABORT, 'operation log batch does not exist'); END;
CREATE INDEX idx_operation_logs_restore_phase ON operation_logs(restore_phase);

CREATE TABLE cleanup_trash_batches (
    id TEXT PRIMARY KEY,
    created_at TEXT NOT NULL,
    root TEXT,
    total_items INTEGER NOT NULL,
    total_size INTEGER NOT NULL,
    status TEXT NOT NULL
);
CREATE INDEX idx_cleanup_trash_batches_created_at
ON cleanup_trash_batches(created_at DESC);

CREATE TABLE cleanup_trash_items (
    id TEXT PRIMARY KEY,
    batch_id TEXT NOT NULL,
    original_path TEXT NOT NULL,
    trash_path TEXT NOT NULL,
    name TEXT NOT NULL,
    size INTEGER NOT NULL,
    moved_at TEXT NOT NULL,
    restored_at TEXT,
    status TEXT NOT NULL,
    message TEXT,
    source_modified_ns TEXT,
    source_platform_file_id TEXT,
    source_quick_hash TEXT,
    trash_modified_ns TEXT,
    trash_platform_volume_id TEXT,
    trash_platform_file_id TEXT,
    trash_quick_hash TEXT,
    identity_status TEXT NOT NULL DEFAULT 'legacy_unverified',
    source_full_hash TEXT,
    trash_full_hash TEXT,
    source_claim_path TEXT,
    operation_phase TEXT NOT NULL DEFAULT 'completed',
    claim_created_at TEXT,
    claim_platform_file_id TEXT,
    claim_full_hash TEXT,
    source_platform_volume_id TEXT
);
CREATE INDEX idx_cleanup_trash_items_batch_id
ON cleanup_trash_items(batch_id);
CREATE TRIGGER cleanup_items_batch_guard_insert
BEFORE INSERT ON cleanup_trash_items
WHEN NOT EXISTS (SELECT 1 FROM cleanup_trash_batches WHERE id = NEW.batch_id)
BEGIN SELECT RAISE(ABORT, 'cleanup item batch does not exist'); END;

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
    updated_at TEXT NOT NULL DEFAULT '',
    ast_version INTEGER NOT NULL DEFAULT 1,
    revision INTEGER NOT NULL DEFAULT 1,
    origin_proposal_id TEXT
);
CREATE INDEX idx_rules_source ON rules(source);
CREATE INDEX idx_rules_enabled ON rules(enabled);
CREATE INDEX idx_rules_priority ON rules(priority DESC);

CREATE TABLE app_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    revision INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE classification_history (
    id TEXT PRIMARY KEY,
    file_id TEXT NOT NULL,
    file_name TEXT NOT NULL,
    file_path TEXT NOT NULL,
    extension TEXT NOT NULL DEFAULT '',
    source TEXT NOT NULL,
    file_type TEXT NOT NULL,
    purpose TEXT NOT NULL,
    lifecycle TEXT NOT NULL,
    context TEXT NOT NULL DEFAULT '',
    risk_level TEXT NOT NULL,
    suggested_action TEXT NOT NULL,
    suggested_target_path TEXT NOT NULL DEFAULT '',
    suggested_name TEXT NOT NULL DEFAULT '',
    confidence REAL NOT NULL DEFAULT 0.5,
    reason TEXT NOT NULL DEFAULT '',
    keywords_json TEXT NOT NULL DEFAULT '[]',
    user_confirmed INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);
CREATE INDEX idx_classification_history_file_id
ON classification_history(file_id);
CREATE INDEX idx_classification_history_name
ON classification_history(file_name);
CREATE INDEX idx_classification_history_confirmed
ON classification_history(user_confirmed);
CREATE INDEX idx_classification_history_source
ON classification_history(source);

CREATE TABLE classification_feedback (
    id TEXT PRIMARY KEY,
    file_id TEXT NOT NULL,
    file_name TEXT NOT NULL,
    original_json TEXT NOT NULL,
    corrected_json TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX idx_classification_feedback_file_id
ON classification_feedback(file_id);

CREATE VIRTUAL TABLE files_fts USING fts5(
    name,
    path,
    content='files',
    content_rowid='rowid',
    tokenize='trigram'
);
