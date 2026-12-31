//! Conversions for existing pre-52 development databases only.
//! Keep until all older data and recovery paths have an Owner-approved disposition.
use super::*;

pub(super) fn upgrade_to_52(
    conn: &Connection,
    version: i32,
    guard: &crate::db::upgrade::UpgradeGuard<'_>,
) -> Result<(), DbError> {
    let library_identity_schema_installed = if version < 38 {
        ensure_library_identity_schema_names_available(conn)?
    } else if version == 38 {
        // Schema 38 already required the complete Library identity
        // foundation. Keep validating it before the 38 -> 39 migration;
        // otherwise a version bump would silently admit malformed 38
        // databases that were rejected when 38 was current.
        validate_library_identity_schema(conn)?;
        true
    } else {
        false
    };
    if version < 1 {
        // 建表 + 基础索引
        conn.execute_batch(
            r#"
        CREATE TABLE IF NOT EXISTS files (
            id TEXT PRIMARY KEY,
            path TEXT NOT NULL UNIQUE,
            name TEXT NOT NULL,
            extension TEXT NOT NULL DEFAULT '',
            size INTEGER NOT NULL DEFAULT 0,
            mtime INTEGER NOT NULL DEFAULT 0,
            is_dir INTEGER NOT NULL DEFAULT 0 CHECK (is_dir IN (0, 1)),
            state_code INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_files_path ON files(path);
        CREATE INDEX IF NOT EXISTS idx_files_name ON files(name);
        CREATE INDEX IF NOT EXISTS idx_files_extension ON files(extension);
        CREATE INDEX IF NOT EXISTS idx_files_mtime ON files(mtime DESC);
        "#,
        )?;
        set_schema_version(conn, 1)?;
    }
    if version < 2 {
        // 分类字段 + FTS + 触发器
        execute_column_migrations(
        conn,
        &[
            "ALTER TABLE files ADD COLUMN file_type TEXT NOT NULL DEFAULT 'Other';",
            "ALTER TABLE files ADD COLUMN purpose TEXT NOT NULL DEFAULT 'Unknown';",
            "ALTER TABLE files ADD COLUMN lifecycle TEXT NOT NULL DEFAULT 'Inbox';",
            "ALTER TABLE files ADD COLUMN context TEXT NOT NULL DEFAULT '';",
            "ALTER TABLE files ADD COLUMN risk_level TEXT NOT NULL DEFAULT 'Normal';",
            "ALTER TABLE files ADD COLUMN suggested_action TEXT NOT NULL DEFAULT 'Keep';",
            "ALTER TABLE files ADD COLUMN suggested_target_path TEXT NOT NULL DEFAULT '';",
            "ALTER TABLE files ADD COLUMN suggested_name TEXT NOT NULL DEFAULT '';",
            "ALTER TABLE files ADD COLUMN confidence REAL NOT NULL DEFAULT 0.5;",
            "ALTER TABLE files ADD COLUMN classification_reason TEXT NOT NULL DEFAULT 'Indexed by Fylura Tauri backend.';",
            "ALTER TABLE files ADD COLUMN matched_rules TEXT NOT NULL DEFAULT '[]';",
            "ALTER TABLE files ADD COLUMN requires_confirmation INTEGER NOT NULL DEFAULT 0;",
        ],
    )?;
        conn.execute_batch(
            r#"
        CREATE INDEX IF NOT EXISTS idx_files_file_type ON files(file_type);
        CREATE INDEX IF NOT EXISTS idx_files_purpose ON files(purpose);
        CREATE INDEX IF NOT EXISTS idx_files_lifecycle ON files(lifecycle);
        CREATE INDEX IF NOT EXISTS idx_files_risk_level ON files(risk_level);
        CREATE INDEX IF NOT EXISTS idx_files_requires_confirmation ON files(requires_confirmation);
        "#,
        )?;
        ensure_trigram_fts(conn)?;
        ensure_fts_triggers(conn)?;
        set_schema_version(conn, 2)?;
    }
    if version < 3 {
        // 新增 ctime 字段（真实创建时间）
        execute_column_migrations(
            conn,
            &["ALTER TABLE files ADD COLUMN ctime INTEGER NOT NULL DEFAULT 0;"],
        )?;
        set_schema_version(conn, 3)?;
    }
    if version < 4 {
        conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS operation_batches (
            id TEXT PRIMARY KEY,
            created_at INTEGER NOT NULL,
            status TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS operation_logs (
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
        CREATE INDEX IF NOT EXISTS idx_operation_logs_batch_id ON operation_logs(batch_id);
        CREATE INDEX IF NOT EXISTS idx_operation_logs_created_at ON operation_logs(created_at DESC);
        CREATE INDEX IF NOT EXISTS idx_operation_logs_restore_status ON operation_logs(restore_status);
        "#,
    )?;
        set_schema_version(conn, 4)?;
    }
    if version < 5 {
        execute_column_migrations(
            conn,
            &[
                "ALTER TABLE files ADD COLUMN is_stale INTEGER NOT NULL DEFAULT 0;",
                "ALTER TABLE files ADD COLUMN last_seen_at INTEGER NOT NULL DEFAULT 0;",
            ],
        )?;
        conn.execute_batch(
            r#"
        CREATE INDEX IF NOT EXISTS idx_files_is_stale ON files(is_stale);
        CREATE INDEX IF NOT EXISTS idx_files_last_seen_at ON files(last_seen_at DESC);
        "#,
        )?;
        set_schema_version(conn, 5)?;
    }
    if version < 6 {
        execute_column_migrations(
            conn,
            &[
                "ALTER TABLE files ADD COLUMN last_classified_at INTEGER NOT NULL DEFAULT 0;",
                "ALTER TABLE files ADD COLUMN classified_rule_version TEXT NOT NULL DEFAULT '';",
                "ALTER TABLE files ADD COLUMN last_classified_mtime INTEGER NOT NULL DEFAULT 0;",
                "ALTER TABLE files ADD COLUMN last_classified_size INTEGER NOT NULL DEFAULT 0;",
            ],
        )?;
        conn.execute_batch(
        r#"
        CREATE INDEX IF NOT EXISTS idx_files_classified_version ON files(classified_rule_version);
        CREATE INDEX IF NOT EXISTS idx_files_last_classified_at ON files(last_classified_at DESC);
        CREATE INDEX IF NOT EXISTS idx_files_classification_fingerprint ON files(last_classified_mtime, last_classified_size);
        "#,
    )?;
        set_schema_version(conn, 6)?;
    }
    if version < 7 {
        conn.execute_batch(
            r#"
        CREATE TABLE IF NOT EXISTS rules (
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
        CREATE INDEX IF NOT EXISTS idx_rules_source ON rules(source);
        CREATE INDEX IF NOT EXISTS idx_rules_enabled ON rules(enabled);
        CREATE INDEX IF NOT EXISTS idx_rules_priority ON rules(priority DESC);
        "#,
        )?;
        set_schema_version(conn, 7)?;
    }
    if version < 8 {
        conn.execute_batch(
            r#"
        CREATE TABLE IF NOT EXISTS app_settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        "#,
        )?;
        conn.execute(
            r#"
        INSERT OR IGNORE INTO app_settings (key, value)
        VALUES (?1, ?2)
        "#,
            params![
                crate::settings::APP_SETTINGS_KEY,
                crate::settings::default_settings_json()?
            ],
        )?;
        set_schema_version(conn, 8)?;
    }
    if version < 9 {
        execute_column_migrations(
            conn,
            &["ALTER TABLE files ADD COLUMN content_hash TEXT NOT NULL DEFAULT '';"],
        )?;
        conn.execute_batch(
            r#"
        CREATE INDEX IF NOT EXISTS idx_files_dedupe
        ON files(size, content_hash)
        WHERE is_dir = 0 AND size > 0;
        "#,
        )?;
        set_schema_version(conn, 9)?;
    }
    if version < 10 {
        execute_column_migrations(
            conn,
            &[r#"
            ALTER TABLE files ADD COLUMN classification_status TEXT NOT NULL DEFAULT 'unclassified'
            CHECK (classification_status IN ('unclassified', 'classified'));
        "#],
        )?;
        conn.execute(
            r#"
        UPDATE files
        SET classification_status = 'classified'
        WHERE last_classified_at > 0
           OR matched_rules <> '[]'
           OR purpose <> 'Unknown'
        "#,
            [],
        )?;
        set_schema_version(conn, 10)?;
    }
    if version < 11 {
        conn.execute_batch(
            r#"
        CREATE INDEX IF NOT EXISTS idx_files_active_mtime
        ON files(is_stale, mtime DESC);

        CREATE INDEX IF NOT EXISTS idx_files_lifecycle_mtime
        ON files(is_stale, lifecycle, mtime DESC);

        CREATE INDEX IF NOT EXISTS idx_files_action_mtime
        ON files(is_stale, suggested_action, mtime DESC);

        CREATE INDEX IF NOT EXISTS idx_files_review_mtime
        ON files(is_stale, requires_confirmation, suggested_action, mtime DESC);

        CREATE INDEX IF NOT EXISTS idx_files_risk_mtime
        ON files(is_stale, risk_level, mtime DESC);

        CREATE INDEX IF NOT EXISTS idx_files_scope_path
        ON files(is_stale, path);
        "#,
        )?;
        set_schema_version(conn, 11)?;
    }
    if version < 12 {
        ensure_trigram_fts(conn)?;
        ensure_fts_triggers(conn)?;
        set_schema_version(conn, 12)?;
    }
    if version < 13 {
        conn.execute_batch(
            r#"
        CREATE TABLE IF NOT EXISTS cleanup_trash_batches (
            id TEXT PRIMARY KEY,
            created_at TEXT NOT NULL,
            root TEXT,
            total_items INTEGER NOT NULL,
            total_size INTEGER NOT NULL,
            status TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS cleanup_trash_items (
            id TEXT PRIMARY KEY,
            batch_id TEXT NOT NULL,
            original_path TEXT NOT NULL,
            trash_path TEXT NOT NULL,
            name TEXT NOT NULL,
            size INTEGER NOT NULL,
            moved_at TEXT NOT NULL,
            restored_at TEXT,
            status TEXT NOT NULL,
            message TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_cleanup_trash_items_batch_id
        ON cleanup_trash_items(batch_id);
        CREATE INDEX IF NOT EXISTS idx_cleanup_trash_batches_created_at
        ON cleanup_trash_batches(created_at DESC);
        "#,
        )?;
        set_schema_version(conn, 13)?;
    }
    if version < 14 {
        conn.execute_batch(
            r#"
        CREATE TABLE IF NOT EXISTS classification_history (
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
        CREATE INDEX IF NOT EXISTS idx_classification_history_file_id
        ON classification_history(file_id);
        CREATE INDEX IF NOT EXISTS idx_classification_history_name
        ON classification_history(file_name);
        CREATE INDEX IF NOT EXISTS idx_classification_history_confirmed
        ON classification_history(user_confirmed);
        CREATE INDEX IF NOT EXISTS idx_classification_history_source
        ON classification_history(source);

        CREATE TABLE IF NOT EXISTS classification_feedback (
            id TEXT PRIMARY KEY,
            file_id TEXT NOT NULL,
            file_name TEXT NOT NULL,
            original_json TEXT NOT NULL,
            corrected_json TEXT NOT NULL,
            created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_classification_feedback_file_id
        ON classification_feedback(file_id);
        "#,
        )?;
        set_schema_version(conn, 14)?;
    }
    if version < 15 {
        conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS operation_batches (
            id TEXT PRIMARY KEY, created_at INTEGER NOT NULL, status TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS operation_logs (
            id TEXT PRIMARY KEY, batch_id TEXT NOT NULL, operation_type TEXT NOT NULL,
            source_path TEXT NOT NULL, target_path TEXT NOT NULL, old_name TEXT NOT NULL,
            new_name TEXT NOT NULL, status TEXT NOT NULL, error_message TEXT,
            created_at INTEGER NOT NULL, can_undo INTEGER NOT NULL DEFAULT 0,
            path_before TEXT NOT NULL, path_after TEXT NOT NULL, name_before TEXT NOT NULL,
            name_after TEXT NOT NULL, can_restore INTEGER NOT NULL DEFAULT 0,
            restored_at INTEGER, restore_status TEXT NOT NULL DEFAULT 'not_restored',
            restore_error TEXT
        );
        CREATE TABLE IF NOT EXISTS cleanup_trash_batches (
            id TEXT PRIMARY KEY, created_at TEXT NOT NULL, root TEXT,
            total_items INTEGER NOT NULL, total_size INTEGER NOT NULL, status TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS cleanup_trash_items (
            id TEXT PRIMARY KEY, batch_id TEXT NOT NULL, original_path TEXT NOT NULL,
            trash_path TEXT NOT NULL, name TEXT NOT NULL, size INTEGER NOT NULL,
            moved_at TEXT NOT NULL, restored_at TEXT, status TEXT NOT NULL, message TEXT
        );

        CREATE TRIGGER IF NOT EXISTS operation_logs_batch_guard_insert
        BEFORE INSERT ON operation_logs
        WHEN NOT EXISTS (SELECT 1 FROM operation_batches WHERE id = NEW.batch_id)
        BEGIN SELECT RAISE(ABORT, 'operation log batch does not exist'); END;

        CREATE TRIGGER IF NOT EXISTS operation_logs_status_guard_insert
        BEFORE INSERT ON operation_logs
        WHEN NEW.status NOT IN ('pending', 'success', 'failed', 'skipped')
          OR NEW.restore_status NOT IN ('not_restored', 'pending', 'restored', 'failed', 'unavailable', 'canceled')
        BEGIN SELECT RAISE(ABORT, 'invalid operation log status'); END;

        CREATE TRIGGER IF NOT EXISTS operation_logs_status_guard_update
        BEFORE UPDATE OF status, restore_status ON operation_logs
        WHEN NEW.status NOT IN ('pending', 'success', 'failed', 'skipped')
          OR NEW.restore_status NOT IN ('not_restored', 'pending', 'restored', 'failed', 'unavailable', 'canceled')
        BEGIN SELECT RAISE(ABORT, 'invalid operation log status'); END;

        CREATE TRIGGER IF NOT EXISTS cleanup_items_batch_guard_insert
        BEFORE INSERT ON cleanup_trash_items
        WHEN NOT EXISTS (SELECT 1 FROM cleanup_trash_batches WHERE id = NEW.batch_id)
        BEGIN SELECT RAISE(ABORT, 'cleanup item batch does not exist'); END;

        CREATE TRIGGER IF NOT EXISTS cleanup_items_status_guard_insert
        BEFORE INSERT ON cleanup_trash_items
        WHEN NEW.status NOT IN ('pending', 'moved', 'restored', 'failed', 'missing')
        BEGIN SELECT RAISE(ABORT, 'invalid cleanup item status'); END;

        CREATE TRIGGER IF NOT EXISTS cleanup_items_status_guard_update
        BEFORE UPDATE OF status ON cleanup_trash_items
        WHEN NEW.status NOT IN ('pending', 'moved', 'restored', 'failed', 'missing')
        BEGIN SELECT RAISE(ABORT, 'invalid cleanup item status'); END;
        "#,
    )?;
        set_schema_version(conn, 15)?;
    }
    if version < 16 {
        conn.execute_batch(
        r#"
        DROP TRIGGER IF EXISTS operation_logs_status_guard_insert;
        DROP TRIGGER IF EXISTS operation_logs_status_guard_update;

        CREATE TRIGGER operation_logs_status_guard_insert
        BEFORE INSERT ON operation_logs
        WHEN NEW.status NOT IN ('pending', 'success', 'failed', 'skipped')
          OR NEW.restore_status NOT IN ('not_restored', 'pending', 'restored', 'failed', 'unavailable', 'canceled')
        BEGIN SELECT RAISE(ABORT, 'invalid operation log status'); END;

        CREATE TRIGGER operation_logs_status_guard_update
        BEFORE UPDATE OF status, restore_status ON operation_logs
        WHEN NEW.status NOT IN ('pending', 'success', 'failed', 'skipped')
          OR NEW.restore_status NOT IN ('not_restored', 'pending', 'restored', 'failed', 'unavailable', 'canceled')
        BEGIN SELECT RAISE(ABORT, 'invalid operation log status'); END;
        "#,
    )?;
        set_schema_version(conn, 16)?;
    }
    if version < 17 {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS app_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )?;
        execute_column_migrations(
            conn,
            &["ALTER TABLE app_settings ADD COLUMN revision INTEGER NOT NULL DEFAULT 0;"],
        )?;
        conn.execute(
            "INSERT OR IGNORE INTO app_settings (key, value, revision) VALUES (?1, ?2, 0)",
            params![
                crate::settings::APP_SETTINGS_KEY,
                crate::settings::default_settings_json()?
            ],
        )?;
        set_schema_version(conn, 17)?;
    }
    if version < 18 {
        execute_column_migrations(
            conn,
            &[
                "ALTER TABLE operation_logs ADD COLUMN source_size INTEGER;",
                "ALTER TABLE operation_logs ADD COLUMN source_modified_ns TEXT;",
                "ALTER TABLE operation_logs ADD COLUMN source_platform_file_id TEXT;",
                "ALTER TABLE operation_logs ADD COLUMN source_quick_hash TEXT;",
                "ALTER TABLE operation_logs ADD COLUMN target_platform_file_id TEXT;",
            ],
        )?;
        conn.execute_batch(
            r#"
            DROP TRIGGER IF EXISTS operation_logs_status_guard_insert;
            DROP TRIGGER IF EXISTS operation_logs_status_guard_update;
            CREATE TRIGGER operation_logs_status_guard_insert
            BEFORE INSERT ON operation_logs
            WHEN NEW.status NOT IN ('pending', 'success', 'failed', 'skipped', 'manual_review')
              OR NEW.restore_status NOT IN ('not_restored', 'pending', 'restored', 'failed', 'unavailable', 'canceled', 'manual_review')
            BEGIN SELECT RAISE(ABORT, 'invalid operation log status'); END;
            CREATE TRIGGER operation_logs_status_guard_update
            BEFORE UPDATE OF status, restore_status ON operation_logs
            WHEN NEW.status NOT IN ('pending', 'success', 'failed', 'skipped', 'manual_review')
              OR NEW.restore_status NOT IN ('not_restored', 'pending', 'restored', 'failed', 'unavailable', 'canceled', 'manual_review')
            BEGIN SELECT RAISE(ABORT, 'invalid operation log status'); END;
            "#,
        )?;
        set_schema_version(conn, 18)?;
    }
    if version < 19 {
        execute_column_migrations(
            conn,
            &[
                "ALTER TABLE cleanup_trash_items ADD COLUMN source_modified_ns TEXT;",
                "ALTER TABLE cleanup_trash_items ADD COLUMN source_platform_file_id TEXT;",
                "ALTER TABLE cleanup_trash_items ADD COLUMN source_quick_hash TEXT;",
                "ALTER TABLE cleanup_trash_items ADD COLUMN trash_modified_ns TEXT;",
                "ALTER TABLE cleanup_trash_items ADD COLUMN trash_platform_volume_id TEXT;",
                "ALTER TABLE cleanup_trash_items ADD COLUMN trash_platform_file_id TEXT;",
                "ALTER TABLE cleanup_trash_items ADD COLUMN trash_quick_hash TEXT;",
                "ALTER TABLE cleanup_trash_items ADD COLUMN identity_status TEXT NOT NULL DEFAULT 'legacy_unverified';",
            ],
        )?;
        set_schema_version(conn, 19)?;
    }
    if version < 20 {
        migrate_invalid_rule_domain_values(conn)?;
        conn.execute(
            r#"
            UPDATE operation_logs
            SET can_restore = 0,
                restore_status = 'manual_review',
                restore_error = 'manual_review: legacy identity unavailable'
            WHERE status = 'success'
              AND can_restore = 1
              AND (
                source_size IS NULL
                OR source_modified_ns IS NULL
                OR source_quick_hash IS NULL
                OR target_platform_file_id IS NULL
              )
            "#,
            [],
        )?;
        set_schema_version(conn, 20)?;
    }
    if version < 21 {
        execute_column_migrations(
            conn,
            &[
                "ALTER TABLE operation_logs ADD COLUMN source_full_hash TEXT;",
                "ALTER TABLE operation_logs ADD COLUMN target_full_hash TEXT;",
                "ALTER TABLE cleanup_trash_items ADD COLUMN source_full_hash TEXT;",
                "ALTER TABLE cleanup_trash_items ADD COLUMN trash_full_hash TEXT;",
            ],
        )?;
        conn.execute(
            r#"
            UPDATE operation_logs
            SET can_restore = 0,
                restore_status = 'manual_review',
                restore_error = 'manual_review: complete identity unavailable'
            WHERE status = 'success'
              AND can_restore = 1
              AND (source_full_hash IS NULL OR target_full_hash IS NULL)
            "#,
            [],
        )?;
        conn.execute(
            r#"
            UPDATE cleanup_trash_items
            SET identity_status = 'legacy_unverified',
                message = COALESCE(message, 'Complete identity is unavailable; manual review is required.')
            WHERE status = 'moved'
              AND (source_full_hash IS NULL OR trash_full_hash IS NULL)
            "#,
            [],
        )?;
        set_schema_version(conn, 21)?;
    }
    if version < 22 {
        execute_column_migrations(
            conn,
            &[
                "ALTER TABLE operation_logs ADD COLUMN source_claim_path TEXT;",
                "ALTER TABLE operation_logs ADD COLUMN operation_phase TEXT NOT NULL DEFAULT 'completed';",
                "ALTER TABLE operation_logs ADD COLUMN claim_created_at TEXT;",
                "ALTER TABLE operation_logs ADD COLUMN claim_platform_file_id TEXT;",
                "ALTER TABLE operation_logs ADD COLUMN claim_full_hash TEXT;",
                "ALTER TABLE cleanup_trash_items ADD COLUMN source_claim_path TEXT;",
                "ALTER TABLE cleanup_trash_items ADD COLUMN operation_phase TEXT NOT NULL DEFAULT 'completed';",
                "ALTER TABLE cleanup_trash_items ADD COLUMN claim_created_at TEXT;",
                "ALTER TABLE cleanup_trash_items ADD COLUMN claim_platform_file_id TEXT;",
                "ALTER TABLE cleanup_trash_items ADD COLUMN claim_full_hash TEXT;",
            ],
        )?;
        conn.execute_batch(
            r#"
            DROP TRIGGER IF EXISTS operation_logs_phase_guard_insert;
            DROP TRIGGER IF EXISTS operation_logs_phase_guard_update;
            CREATE TRIGGER operation_logs_phase_guard_insert
            BEFORE INSERT ON operation_logs
            WHEN NEW.operation_phase NOT IN ('prepared', 'source_claimed', 'copying',
                'target_committed', 'source_cleanup_pending', 'completed',
                'rolled_back', 'manual_review')
            BEGIN SELECT RAISE(ABORT, 'invalid operation phase'); END;
            CREATE TRIGGER operation_logs_phase_guard_update
            BEFORE UPDATE OF operation_phase ON operation_logs
            WHEN NEW.operation_phase NOT IN ('prepared', 'source_claimed', 'copying',
                'target_committed', 'source_cleanup_pending', 'completed',
                'rolled_back', 'manual_review')
            BEGIN SELECT RAISE(ABORT, 'invalid operation phase'); END;

            DROP TRIGGER IF EXISTS cleanup_items_phase_guard_insert;
            DROP TRIGGER IF EXISTS cleanup_items_phase_guard_update;
            CREATE TRIGGER cleanup_items_phase_guard_insert
            BEFORE INSERT ON cleanup_trash_items
            WHEN NEW.operation_phase NOT IN ('prepared', 'source_claimed', 'copying',
                'target_committed', 'source_cleanup_pending', 'completed',
                'rolled_back', 'manual_review')
            BEGIN SELECT RAISE(ABORT, 'invalid cleanup operation phase'); END;
            CREATE TRIGGER cleanup_items_phase_guard_update
            BEFORE UPDATE OF operation_phase ON cleanup_trash_items
            WHEN NEW.operation_phase NOT IN ('prepared', 'source_claimed', 'copying',
                'target_committed', 'source_cleanup_pending', 'completed',
                'rolled_back', 'manual_review')
            BEGIN SELECT RAISE(ABORT, 'invalid cleanup operation phase'); END;

            DROP TRIGGER IF EXISTS cleanup_items_status_guard_insert;
            DROP TRIGGER IF EXISTS cleanup_items_status_guard_update;
            CREATE TRIGGER cleanup_items_status_guard_insert
            BEFORE INSERT ON cleanup_trash_items
            WHEN NEW.status NOT IN ('pending', 'moved', 'restored', 'failed', 'missing',
                'manual_review', 'canceled')
            BEGIN SELECT RAISE(ABORT, 'invalid cleanup item status'); END;
            CREATE TRIGGER cleanup_items_status_guard_update
            BEFORE UPDATE OF status ON cleanup_trash_items
            WHEN NEW.status NOT IN ('pending', 'moved', 'restored', 'failed', 'missing',
                'manual_review', 'canceled')
            BEGIN SELECT RAISE(ABORT, 'invalid cleanup item status'); END;
            "#,
        )?;
        set_schema_version(conn, 22)?;
    }
    if version < 23 {
        execute_column_migrations(
            conn,
            &[
                "ALTER TABLE operation_logs ADD COLUMN restore_claim_path TEXT;",
                "ALTER TABLE operation_logs ADD COLUMN restore_phase TEXT NOT NULL DEFAULT 'idle';",
                "ALTER TABLE operation_logs ADD COLUMN restore_claim_created_at TEXT;",
                "ALTER TABLE operation_logs ADD COLUMN restore_claim_platform_file_id TEXT;",
                "ALTER TABLE operation_logs ADD COLUMN restore_claim_full_hash TEXT;",
            ],
        )?;
        conn.execute(
            r#"
            UPDATE operation_logs
            SET restore_phase = CASE
                WHEN restore_status = 'pending' THEN 'prepared'
                ELSE 'idle'
            END
            WHERE restore_phase IS NULL OR restore_phase = 'idle'
            "#,
            [],
        )?;
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_operation_logs_restore_phase ON operation_logs(restore_phase);",
        )?;
        ensure_journal_state_triggers(conn)?;
        set_schema_version(conn, 23)?;
    }
    if version < 24 {
        execute_column_migrations(
            conn,
            &[
                "ALTER TABLE operation_logs ADD COLUMN source_platform_volume_id TEXT;",
                "ALTER TABLE operation_logs ADD COLUMN target_platform_volume_id TEXT;",
                "ALTER TABLE operation_logs ADD COLUMN claim_platform_volume_id TEXT;",
                "ALTER TABLE operation_logs ADD COLUMN restore_claim_platform_volume_id TEXT;",
            ],
        )?;
        set_schema_version(conn, 24)?;
    }
    if version < 25 {
        ensure_global_index_schema(conn)?;
        set_schema_version(conn, 25)?;
    }
    if version < 26 {
        ensure_global_index_hardening(conn)?;
        set_schema_version(conn, 26)?;
    }
    if version < 27 {
        ensure_scan_ledger_schema(conn)?;
        backfill_scan_roots_from_settings(conn)?;
        set_schema_version(conn, 27)?;
    }
    if version < 28 {
        ensure_watcher_reconciliation_schema(conn)?;
        set_schema_version(conn, 28)?;
    }
    if version < 29 {
        ensure_dedupe_schema(conn)?;
        set_schema_version(conn, 29)?;
    }
    if version < 30 {
        ensure_analysis_schema(conn)?;
        set_schema_version(conn, 30)?;
    }
    if version < 31 {
        ensure_file_library_schema(conn)?;
        set_schema_version(conn, 31)?;
    }
    if version < 32 {
        ensure_organization_plan_schema(conn)?;
        set_schema_version(conn, 32)?;
    }
    if version < 33 {
        ensure_rule_proposal_schema(conn)?;
        set_schema_version(conn, 33)?;
    }
    if version < 34 {
        ensure_content_schema(conn)?;
        set_schema_version(conn, 34)?;
    }
    if version < 35 {
        migrate_cleanup_identity_encoding(conn)?;
        set_schema_version(conn, 35)?;
    }
    if version < 36 {
        crate::db::schema_automation::ensure_automation_schema(conn)?;
        set_schema_version(conn, 36)?;
    }
    if version < 37 {
        crate::db::schema_automation_triggers::migrate_automation_triggers(conn)?;
        set_schema_version(conn, 37)?;
    }
    if version < 38 {
        if !library_identity_schema_installed {
            migrate_library_identity_foundation(conn)?;
        }
        set_schema_version(conn, 38)?;
    }
    if version < 39 {
        execute_column_migrations(
            conn,
            &[
                "ALTER TABLE global_volumes ADD COLUMN operation_revision INTEGER NOT NULL DEFAULT 0 CHECK (operation_revision >= 0);",
                "ALTER TABLE global_volumes ADD COLUMN operation_owner_id TEXT;",
                "ALTER TABLE global_volumes ADD COLUMN operation_owner_pid INTEGER;",
                "ALTER TABLE global_volumes ADD COLUMN operation_owner_started_at INTEGER;",
                "ALTER TABLE global_volumes ADD COLUMN operation_owner_route TEXT CHECK (operation_owner_route IS NULL OR operation_owner_route IN ('coordinator', 'service', 'direct'));",
                "ALTER TABLE global_volumes ADD COLUMN operation_kind TEXT CHECK (operation_kind IS NULL OR operation_kind IN ('initial', 'incremental', 'rebuild'));",
                "ALTER TABLE global_volumes ADD COLUMN operation_state TEXT CHECK (operation_state IS NULL OR operation_state IN ('running', 'unknown'));",
                "ALTER TABLE global_volumes ADD COLUMN rebuild_intent_revision INTEGER NOT NULL DEFAULT 0 CHECK (rebuild_intent_revision >= 0);",
                "ALTER TABLE global_volumes ADD COLUMN rebuild_completed_revision INTEGER NOT NULL DEFAULT 0 CHECK (rebuild_completed_revision >= 0);",
            ],
        )?;
        set_schema_version(conn, 39)?;
    }
    if version < 40 {
        ensure_library_source_writer_schema(conn)?;
        set_schema_version(conn, 40)?;
    }
    if version < 41 {
        migrate_library_source_physical_lookup_index(conn)?;
    }
    if version < 42 {
        // Check the existing 41 contract before the additive migration.
        validate_library_identity_schema(conn)?;
        validate_library_source_writer_schema(conn)?;
        validate_library_source_physical_lookup_index(conn)?;
        retired::require_absent(conn)?;
        set_schema_version(conn, 42)?;
    }
    if version < 43 {
        guard.check_cancelled()?;
        migrate_global_search_covering_indexes(conn)?;
    }
    if version < 44 {
        guard.check_cancelled()?;
        crate::db::schema_global_source_facts::install(conn)?;
        set_schema_version(conn, 44)?;
    }
    if version < 45 {
        guard.check_cancelled()?;
        migrate_global_index_scope_authorization(conn)?;
        set_schema_version(conn, 45)?;
    }
    if version < 46 {
        guard.check_cancelled()?;
        crate::db::schema_index_coverage::install(conn)?;
        set_schema_version(conn, 46)?;
    }
    if version < 47 {
        guard.check_cancelled()?;
        crate::db::queries::organization::install_one_off_sources(conn)?;
        set_schema_version(conn, 47)?;
    }
    if version < 48 {
        guard.check_cancelled()?;
        execute_column_migrations(
            conn,
            &["ALTER TABLE operation_batches ADD COLUMN item_count INTEGER NOT NULL DEFAULT 0 CHECK (item_count >= 0);"],
        )?;
        // All existing operation-log writes were transactional, so the
        // retained row count is the best complete expected count for
        // historical batches. Future writes store the count explicitly.
        conn.execute(
            r#"
            UPDATE operation_batches
            SET item_count = (
                SELECT COUNT(*) FROM operation_logs
                WHERE operation_logs.batch_id = operation_batches.id
            )
            WHERE item_count = 0
            "#,
            [],
        )?;
        set_schema_version(conn, 48)?;
    }
    if version < 49 {
        guard.check_cancelled()?;
        ensure_file_workspace_basket_schema(conn)?;
        set_schema_version(conn, 49)?;
    }
    if version < 50 {
        guard.check_cancelled()?;
        execute_column_migrations(
            conn,
            &["ALTER TABLE operation_batches ADD COLUMN is_complete INTEGER NOT NULL DEFAULT 0 CHECK (is_complete IN (0, 1));"],
        )?;
        // Before schema 48, retention pruned individual operation log rows
        // but kept a batch while any rows remained. Its original size was
        // not stored. Schema 48 captures the retained count; compare the
        // first retained timestamp with the batch's original timestamp so
        // a pruned prefix cannot be mistaken for a complete batch.
        conn.execute(
            r#"
            UPDATE operation_batches
            SET is_complete = CASE
                WHEN item_count > 0
                 AND item_count = (
                     SELECT COUNT(*) FROM operation_logs
                     WHERE operation_logs.batch_id = operation_batches.id
                 )
                 AND (
                     SELECT MIN(created_at) FROM operation_logs
                     WHERE operation_logs.batch_id = operation_batches.id
                 ) = operation_batches.created_at
                THEN 1 ELSE 0
            END
            "#,
            [],
        )?;
        set_schema_version(conn, 50)?;
    }
    if version < 51 {
        guard.check_cancelled()?;
        ensure_global_index_hardening(conn)?;
        crate::db::schema_global_source_facts::refresh_filename_first_triggers(conn)?;
        set_schema_version(conn, 51)?;
    }
    if version < 52 {
        guard.check_cancelled()?;
        ensure_sync_baselines(conn, true)?;
        set_schema_version(conn, 52)?;
    }
    guard.check_cancelled()?;
    Ok(())
}
