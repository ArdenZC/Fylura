-- Apply after schema_7.sql. Versions 8 and 9 from 524d4e29, before classification_status.
CREATE TABLE app_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
ALTER TABLE files ADD COLUMN content_hash TEXT NOT NULL DEFAULT '';
CREATE INDEX idx_files_dedupe
ON files(size, content_hash)
WHERE is_dir = 0 AND size > 0;
PRAGMA user_version = 9;
