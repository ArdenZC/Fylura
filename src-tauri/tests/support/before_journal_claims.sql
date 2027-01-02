-- Synthetic pre-22 fixtures must also remove later claim and volume columns.
-- Otherwise SQLite appends earlier columns after fields from a future schema.
DROP TRIGGER IF EXISTS operation_logs_phase_guard_insert;
DROP TRIGGER IF EXISTS operation_logs_phase_guard_update;
DROP TRIGGER IF EXISTS operation_logs_restore_phase_guard_insert;
DROP TRIGGER IF EXISTS operation_logs_restore_phase_guard_update;
DROP INDEX IF EXISTS idx_operation_logs_restore_phase;
DROP TRIGGER IF EXISTS cleanup_items_phase_guard_insert;
DROP TRIGGER IF EXISTS cleanup_items_phase_guard_update;
ALTER TABLE operation_logs DROP COLUMN source_platform_volume_id;
ALTER TABLE operation_logs DROP COLUMN target_platform_volume_id;
ALTER TABLE operation_logs DROP COLUMN source_claim_path;
ALTER TABLE operation_logs DROP COLUMN operation_phase;
ALTER TABLE operation_logs DROP COLUMN claim_created_at;
ALTER TABLE operation_logs DROP COLUMN claim_platform_file_id;
ALTER TABLE operation_logs DROP COLUMN claim_platform_volume_id;
ALTER TABLE operation_logs DROP COLUMN claim_full_hash;
ALTER TABLE operation_logs DROP COLUMN restore_claim_path;
ALTER TABLE operation_logs DROP COLUMN restore_phase;
ALTER TABLE operation_logs DROP COLUMN restore_claim_created_at;
ALTER TABLE operation_logs DROP COLUMN restore_claim_platform_file_id;
ALTER TABLE operation_logs DROP COLUMN restore_claim_platform_volume_id;
ALTER TABLE operation_logs DROP COLUMN restore_claim_full_hash;
ALTER TABLE cleanup_trash_items DROP COLUMN source_claim_path;
ALTER TABLE cleanup_trash_items DROP COLUMN operation_phase;
ALTER TABLE cleanup_trash_items DROP COLUMN claim_created_at;
ALTER TABLE cleanup_trash_items DROP COLUMN claim_platform_file_id;
ALTER TABLE cleanup_trash_items DROP COLUMN claim_full_hash;
ALTER TABLE cleanup_trash_items DROP COLUMN source_platform_volume_id;
