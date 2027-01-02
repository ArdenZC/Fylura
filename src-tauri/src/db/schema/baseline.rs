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
    validate_definitions(conn)
}

type Definitions = std::collections::BTreeMap<(String, String), String>;

// Retain token boundaries. Removing all whitespace would, for example,
// accept a column named "nameTEXT" in place of "name TEXT".
fn ddl_signature(sql: &str) -> String {
    let mut output = String::with_capacity(sql.len());
    let mut literal = false;
    let mut ends_word = false;
    let mut separated = false;
    for ch in sql.chars() {
        if ch == '\'' {
            literal = !literal;
        }
        if !literal && ch.is_ascii_whitespace() {
            separated = true;
            continue;
        }
        let word = ch.is_alphanumeric() || ch == '_';
        if !literal && word && separated && ends_word {
            output.push(' ');
        }
        output.push(if literal { ch } else { ch.to_ascii_lowercase() });
        separated = false;
        ends_word = word;
    }
    output
}

// Versions 45 and 51 appended these exact definitions via ALTER TABLE.
// They occur inline on new installs. Older installations also retain the
// pre-45 enabled default, gated by explicit scope authorization since 45.
fn volume_signature(mut sql: String) -> String {
    let scope = ddl_signature(",scope_authorization_state text not null default 'not_authorized' check(scope_authorization_state in('not_required','not_authorized','legacy_confirmation_required','authorized'))");
    if sql.contains(
        ",enabled integer not null default 1 check(enabled in(0,1)),provider text not null,",
    ) && sql.contains(&scope)
    {
        sql = sql.replacen(
            ",enabled integer not null default 1 ",
            ",enabled integer not null default 0 ",
            1,
        );
    }
    for column in [
        scope.as_str(),
        ",fts_bulk_build integer not null default 0 check(fts_bulk_build in(0,1))",
        ",fts_bulk_cursor integer not null default 0",
    ] {
        if let Some(start) = sql.find(column) {
            let end = start + column.len();
            if matches!(sql.as_bytes().get(end), Some(b',' | b')')) {
                sql.replace_range(start..end, "");
                sql.push_str(column);
            }
        }
    }
    sql
}

fn definitions(conn: &Connection) -> Result<Definitions, DbError> {
    let mut stmt = conn.prepare(
        "SELECT type, name, sql FROM main.sqlite_schema
         WHERE sql IS NOT NULL AND name NOT GLOB 'sqlite_*'",
    )?;
    let rows = stmt.query_map([], |r| {
        let kind: String = r.get(0)?;
        let name: String = r.get(1)?;
        let mut sql: String = r.get(2)?;
        // SQLite quotes these identifiers on the historical RENAME path.
        if name.starts_with("automation_") || name.starts_with("idx_automation_") {
            sql = sql
                .replace("\"automation_runs\"", "automation_runs")
                .replace("\"automation_intents\"", "automation_intents");
        }
        if name == "files" {
            // This exact default predates the product rename. Preserve the
            // original stored text without rewriting or loosening other literals.
            sql = sql.replace(
                "DEFAULT 'Indexed by Zen Canvas Tauri backend.'",
                "DEFAULT 'Indexed by Fylura Tauri backend.'",
            );
        }
        let mut signature = ddl_signature(&sql);
        if name == "global_volumes" {
            signature = volume_signature(signature);
        }
        Ok(((kind, name), signature))
    })?;
    Ok(rows.collect::<Result<Definitions, _>>()?)
}

// Derive the required objects from the actual installation DDL once per
// process. Comparing only object names missed replacement triggers, missing
// constraints, changed defaults and same-name indexes on other columns.
fn validate_definitions(conn: &Connection) -> Result<(), DbError> {
    static CONTRACT: OnceLock<Definitions> = OnceLock::new();
    if CONTRACT.get().is_none() {
        let reference = Connection::open_in_memory()?;
        install(&reference)?;
        let _ = CONTRACT.set(definitions(&reference)?);
    }
    let actual = definitions(conn)?;
    let mut conflicts = Vec::new();
    for (key, expected) in CONTRACT.get().expect("installed definition contract") {
        match actual.get(key) {
            None => {
                return Err(DbError::Validation(format!(
                    "schema_object_missing:{}",
                    key.1
                )))
            }
            Some(sql) if sql != expected => conflicts.push(key.1.as_str()),
            _ => {}
        }
    }
    if !conflicts.is_empty() {
        return Err(DbError::Validation(format!(
            "schema_definition_conflict:{}",
            conflicts.join(",")
        )));
    }
    Ok(())
}

#[test]
fn schema_signatures_preserve_token_boundaries_defaults_and_literal_case() {
    assert_ne!(ddl_signature("a TEXT"), ddl_signature("aTEXT"));
    assert_eq!(ddl_signature("a\r\n Text"), ddl_signature("a TEXT"));
    assert_ne!(
        ddl_signature("a TEXT DEFAULT 'A'"),
        ddl_signature("a TEXT DEFAULT 'a'")
    );
    assert_ne!(
        volume_signature(ddl_signature(
            "CREATE TABLE x(a, enabled INTEGER NOT NULL DEFAULT 1)"
        )),
        volume_signature(ddl_signature(
            "CREATE TABLE x(a, enabled INTEGER NOT NULL DEFAULT 0)"
        ))
    );
}
