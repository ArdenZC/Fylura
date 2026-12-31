//! Current installation and the common 52 → 53 boundary.
use super::*;
use crate::db::{
    queries::organization, schema_automation_triggers, schema_global_source_facts,
    schema_index_coverage,
};

pub(in crate::db) const CHILD_KEYS: &[(&str, &str)] = &[
    ("ai_job_items", "global_entry_id"),
    ("managed_scopes", "global_entry_id"),
    ("ai_jobs", "managed_scope_id"),
    ("scan_session_roots", "effective_root_id"),
    ("duplicate_groups", "last_built_run_id"),
    ("dedupe_authority_state", "last_authoritative_run_id"),
];

const OLD_FILES_UPDATE: &str = r#"CREATE TRIGGER files_au AFTER UPDATE ON files BEGIN
            INSERT INTO files_fts(files_fts, rowid, name, path)
            VALUES('delete', old.rowid, old.name, old.path);
            INSERT INTO files_fts(rowid, name, path) VALUES (new.rowid, new.name, new.path);
        END"#;
const FILES_UPDATE: &str = r#"CREATE TRIGGER files_au AFTER UPDATE ON files
        WHEN old.rowid IS NOT new.rowid
          OR old.name COLLATE BINARY IS NOT new.name
          OR old.path COLLATE BINARY IS NOT new.path
        BEGIN
            INSERT INTO files_fts(files_fts, rowid, name, path)
            VALUES('delete', old.rowid, old.name, old.path);
            INSERT INTO files_fts(rowid, name, path) VALUES (new.rowid, new.name, new.path);
        END"#;

pub(super) fn install(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(include_str!("core.sql"))?;
    conn.execute(
        "INSERT INTO app_settings(key,value,revision) VALUES(?1,?2,0)",
        params![
            crate::settings::APP_SETTINGS_KEY,
            crate::settings::default_settings_json()?
        ],
    )?;
    conn.execute_batch(FILES_UPDATE)?;
    ensure_fts_triggers(conn)?;
    ensure_journal_state_triggers(conn)?;
    ensure_global_index_schema(conn)?;
    ensure_global_index_hardening(conn)?;
    conn.execute_batch(
        "CREATE INDEX idx_global_entries_active_source_facts
                 ON global_entries(volume_id,last_seen_at,id) WHERE is_stale=0",
    )?;
    conn.execute_batch(schema_global_source_facts::DDL)?;
    schema_index_coverage::install(conn)?;
    ensure_scan_ledger_schema(conn)?;
    ensure_watcher_reconciliation_schema(conn)?;
    ensure_dedupe_schema(conn)?;
    ensure_analysis_schema(conn)?;
    ensure_file_library_schema(conn)?;
    ensure_organization_plan_schema(conn)?;
    ensure_rule_proposal_schema(conn)?;
    ensure_content_schema(conn)?;
    schema_automation_triggers::install(conn)?;
    migrate_library_identity_foundation(conn)?;
    ensure_library_source_writer_schema(conn)?;
    conn.execute_batch(CREATE_LIBRARY_SOURCE_PHYSICAL_LOOKUP_INDEX)?;
    organization::install_one_off_sources(conn)?;
    ensure_file_workspace_basket_schema(conn)?;
    ensure_sync_baselines(conn, true)?;
    install_indexes(conn)
}

fn definition(conn: &Connection, name: &str) -> Result<Option<String>, DbError> {
    let sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM main.sqlite_schema WHERE name=?1 COLLATE NOCASE",
            [name],
            |r| r.get(0),
        )
        .optional()?;
    Ok(sql.as_deref().map(schema_sql_signature))
}

fn child_index(table: &str, column: &str) -> (String, String) {
    let name = format!("idx_{table}_{column}");
    // A scope-only index wins over the entry/fingerprint index on unanalyzed
    // stores and makes invalidating one file walk every job in that scope.
    let suffix = if table == "ai_jobs" {
        ",global_entry_id,input_fingerprint,created_at DESC"
    } else {
        ""
    };
    let sql = format!("CREATE INDEX {name} ON {table}({column}{suffix})");
    (name, sql)
}

fn install_indexes(conn: &Connection) -> Result<(), DbError> {
    for &(table, column) in CHILD_KEYS {
        let (name, sql) = child_index(table, column);
        if definition(conn, &name)?.is_none() {
            conn.execute_batch(&sql)?;
        }
    }
    Ok(())
}

pub(super) fn upgrade(conn: &Connection) -> Result<(), DbError> {
    if let Some(sql) = definition(conn, "idx_files_path")? {
        if sql != schema_sql_signature("CREATE INDEX idx_files_path ON files(path)") {
            return Err(DbError::Validation("files_path_index_conflict".into()));
        }
        validate_path_key(conn)?;
        conn.execute_batch("DROP INDEX idx_files_path")?;
    }
    let old = definition(conn, "files_au")?;
    if old.as_deref() == Some(&schema_sql_signature(OLD_FILES_UPDATE)) {
        conn.execute_batch("DROP TRIGGER files_au")?;
        conn.execute_batch(FILES_UPDATE)?;
    }
    install_indexes(conn)
}

fn validate_path_key(conn: &Connection) -> Result<(), DbError> {
    let unique: bool = conn.query_row(
        "SELECT EXISTS(
        SELECT 1 FROM pragma_index_list('files') i
        WHERE i.origin='u' AND i.partial=0 AND i.[unique]=1
        AND (SELECT COUNT(*) FROM pragma_index_xinfo(i.name) WHERE key=1)=1
        AND EXISTS(SELECT 1 FROM pragma_index_xinfo(i.name)
                   WHERE key=1 AND name='path' AND coll='BINARY' AND [desc]=0))",
        [],
        |r| r.get(0),
    )?;
    if !unique {
        return Err(DbError::Validation("files_path_key_missing".into()));
    }
    Ok(())
}

pub(super) fn validate(conn: &Connection) -> Result<(), DbError> {
    ensure_sync_baselines(conn, false)?;
    organization::validate_one_off_sources(conn)?;
    schema_global_source_facts::validate(conn)?;
    retired::require_absent(conn)?;
    validate_library_identity_schema(conn)?;
    validate_library_source_writer_schema(conn)?;
    validate_library_source_physical_lookup_index(conn)?;
    validate_global_search_covering_indexes(conn)?;
    validate_basket(conn)?;
    validate_path_key(conn)?;
    if definition(conn, "files_au")? != Some(schema_sql_signature(FILES_UPDATE)) {
        return Err(DbError::Validation("files_fts_trigger_conflict".into()));
    }
    for &(table, column) in CHILD_KEYS {
        let (name, sql) = child_index(table, column);
        if definition(conn, &name)? != Some(schema_sql_signature(&sql)) {
            return Err(DbError::Validation(format!("child_index_conflict:{name}")));
        }
    }
    // Maintain the existing missing-guard recovery contract. A conflicting
    // definition is never replaced silently, and intact guards cause no DDL.
    for &(name, sql) in JOURNAL_GUARDS {
        match definition(conn, name)? {
            None => conn.execute_batch(sql)?,
            Some(old) if old == schema_sql_signature(sql) => {}
            _ => {
                return Err(DbError::Validation(format!(
                    "journal_guard_conflict:{name}"
                )))
            }
        }
    }
    // Fail closed on incomplete installs without repairing tables, recreating
    // triggers, touching roots or writing counts at each desktop launch.
    let mut objects = conn
        .prepare("SELECT name FROM main.sqlite_schema WHERE type IN ('table','view','trigger')")?;
    let names = objects
        .query_map([], |r| r.get(0))?
        .collect::<Result<std::collections::HashSet<String>, _>>()?;
    for name in [
        "active_duplicate_membership",
        "ai_analysis_state",
        "ai_job_items",
        "ai_jobs",
        "analysis_finding_decisions",
        "analysis_finding_evidence",
        "analysis_findings",
        "analysis_run_detectors",
        "analysis_runs",
        "app_settings",
        "automation_intents",
        "automation_runs",
        "automation_trigger_state",
        "classification_feedback",
        "classification_history",
        "cleanup_trash_batches",
        "cleanup_trash_items",
        "content_artifact_fts",
        "content_artifacts",
        "content_catalog",
        "content_run_items",
        "content_runs",
        "content_scope_policies",
        "dedupe_authority_state",
        "dedupe_run_errors",
        "dedupe_runs",
        "duplicate_group_members",
        "duplicate_groups",
        "file_fingerprints",
        "file_user_tags",
        "file_workspace_basket",
        "file_workspace_sync_baselines",
        "files",
        "files_fts",
        "global_entries",
        "global_entries_fts",
        "global_entry_source_facts",
        "global_fts_bulk_delete_guard",
        "global_volumes",
        "library_generation_authority",
        "library_legacy_attributions",
        "library_query_state",
        "library_root_epoch_state",
        "library_saved_views",
        "library_source_incarnations",
        "library_source_observations",
        "library_source_root_claims",
        "managed_entries",
        "managed_scopes",
        "operation_batches",
        "operation_logs",
        "organization_plan_items",
        "organization_plan_sources",
        "organization_plans",
        "rule_catalog_state",
        "rule_proposals",
        "rules",
        "scan_roots",
        "scan_run_errors",
        "scan_runs",
        "scan_seen",
        "scan_session_roots",
        "scan_sessions",
        "user_tags",
        "ai_jobs_canceled_terminal",
        "cleanup_items_batch_guard_insert",
        "cleanup_items_phase_guard_insert",
        "cleanup_items_phase_guard_update",
        "cleanup_items_status_guard_insert",
        "cleanup_items_status_guard_update",
        "content_artifacts_file_changed",
        "content_catalog_artifact_delete",
        "content_catalog_artifact_insert",
        "content_catalog_artifact_update",
        "files_ad",
        "files_ai",
        "files_au",
        "global_entries_ad",
        "global_entries_ai",
        "global_entries_au",
        "global_entries_count_ad",
        "global_entries_count_ai",
        "global_entries_count_au",
        "global_entry_source_facts_ad",
        "global_entry_source_facts_ai",
        "global_entry_source_facts_au",
        "global_entry_source_facts_volume_ai",
        "global_entry_source_facts_volume_au",
        "global_volumes_fts_bulk_delete_guard_ad",
        "global_volumes_fts_bulk_delete_guard_bd",
        "operation_logs_batch_guard_insert",
        "operation_logs_phase_guard_insert",
        "operation_logs_phase_guard_update",
        "operation_logs_restore_phase_guard_insert",
        "operation_logs_restore_phase_guard_update",
        "operation_logs_status_guard_insert",
        "operation_logs_status_guard_update",
    ] {
        if !names.contains(name) {
            return Err(DbError::Validation(format!("schema_object_missing:{name}")));
        }
    }
    Ok(())
}
