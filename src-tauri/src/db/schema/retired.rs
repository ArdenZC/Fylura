//! Read the exact retired signature only when upgrading an existing candidate family.
use super::DbError;
use rusqlite::Connection;

pub(super) const DDL: &str = include_str!("retired.sql");

#[cfg(test)]
pub(super) fn install(conn: &Connection) -> Result<(), DbError> {
    // No IF NOT EXISTS: a partial or foreign installation must roll back.
    conn.execute_batch(DDL)?;
    conn.execute(
        "INSERT INTO global_index_generation_heads(volume_id) SELECT id FROM global_volumes",
        [],
    )?;
    validate(conn)
}

pub(super) fn validate(conn: &Connection) -> Result<(), DbError> {
    // Compare the complete owned namespace, including FTS shadow tables and
    // triggers. This validates constraints/index definitions, not just columns.
    // No corpus read, backfill, FTS rebuild or application wake occurs here.
    fn signature(conn: &Connection) -> Result<Vec<(String, String, String)>, DbError> {
        let mut stmt = conn.prepare(
            "SELECT type, name, COALESCE(sql, '') FROM sqlite_schema
             WHERE lower(name) GLOB 'global_index_generation*'
                OR lower(tbl_name) GLOB 'global_index_generation*' ORDER BY type, name",
        )?;
        // SQLite preserves the line endings of the include_str! DDL from the
        // installing checkout. Compare both sides with LF, without rewriting
        // stored definitions or relaxing any other part of the signature.
        let rows = stmt.query_map([], |r| {
            let sql: String = r.get(2)?;
            Ok((r.get(0)?, r.get(1)?, sql.replace("\r\n", "\n")))
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(DbError::from)
    }
    let expected = Connection::open_in_memory()?;
    expected.execute_batch(DDL)?;
    if signature(conn)? != signature(&expected)? {
        return Err(DbError::Validation(
            "global_index_schema42_generation_signature_conflict".into(),
        ));
    }
    Ok(())
}

fn present(conn: &Connection) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema
        WHERE lower(name) GLOB 'global_index_generation*'
           OR lower(tbl_name) GLOB 'global_index_generation*'
           OR instr(lower(sql),'global_index_generation')>0)",
        [],
        |r| r.get(0),
    )?)
}

pub(super) fn require_absent(conn: &Connection) -> Result<(), DbError> {
    if present(conn)? {
        return Err(DbError::Validation(
            "global_index_schema42_generation_signature_conflict".into(),
        ));
    }
    Ok(())
}

pub(super) fn remove(conn: &Connection, source: i32) -> Result<(), DbError> {
    if !present(conn)? && source < 52 {
        return Ok(());
    }
    validate(conn)?;
    // Reject outside dependencies even if their owning table has no rows.
    // Only synthetic, non-publishing heads created by the historical DDL are disposable.
    let unsafe_to_drop: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema
            WHERE instr(lower(sql),'global_index_generation')>0
              AND name NOT GLOB 'global_index_generation*'
              AND tbl_name NOT GLOB 'global_index_generation*')
          OR EXISTS(SELECT 1 FROM global_index_generations)
          OR EXISTS(SELECT 1 FROM global_index_generation_entries)
          OR EXISTS(SELECT 1 FROM global_index_generation_fts_docsize)
          OR EXISTS(SELECT 1 FROM global_index_generation_heads h
            WHERE legacy_state IS NOT 'LEGACY_UNVERIFIED'
               OR published_generation_id IS NOT NULL OR candidate_generation_id IS NOT NULL
               OR NOT EXISTS(SELECT 1 FROM global_volumes v WHERE v.id=h.volume_id))",
        [],
        |r| r.get(0),
    )?;
    if unsafe_to_drop {
        return Err(DbError::Validation(
            "generation_data_or_dependency_present".into(),
        ));
    }
    conn.execute_batch(
        "INSERT INTO global_index_generation_fts(global_index_generation_fts, rank)
            VALUES('integrity-check',1);
         DROP TRIGGER global_index_generation_entries_ai;
         DROP TRIGGER global_index_generation_entries_insert_guard;
         DROP TRIGGER global_index_generation_entries_no_update;
         DROP TRIGGER global_index_generation_entries_no_delete;
         DROP TABLE global_index_generation_fts;
         DROP TABLE global_index_generation_entries;
         DROP TABLE global_index_generation_heads;
         DROP TABLE global_index_generations;",
    )?;
    require_absent(conn)
}

#[cfg(test)]
#[path = "retired_tests.rs"]
pub(super) mod tests;
