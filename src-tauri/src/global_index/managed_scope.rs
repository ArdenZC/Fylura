use super::models::*;
use super::repository::{
    enqueue_ai_jobs_for_entry_with_scopes, global_entry_input_from_row, load_enabled_scope_policies,
};
use crate::db::{Database, DbError};
use rusqlite::{params, OptionalExtension, Transaction};

const INITIAL_MANAGED_AI_JOB_LIMIT: usize = 100;

impl Database {
    pub fn list_managed_scopes(&self) -> Result<Vec<ManagedScope>, DbError> {
        let conn = self.conn()?;
        let mut statement = conn.prepare(
            r#"
            SELECT id, path, global_entry_id, enabled, allow_local_ai,
                   allow_cloud_ai, created_at, updated_at
            FROM managed_scopes
            ORDER BY path COLLATE NOCASE
            "#,
        )?;
        let rows = statement.query_map([], map_managed_scope)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(DbError::from)
    }

    pub fn add_managed_scope(
        &self,
        request: AddManagedScopeRequest,
    ) -> Result<ManagedScope, DbError> {
        let path = normalize_path(request.path.trim());
        if path.is_empty() {
            return Err(DbError::Validation(
                "managed scope path cannot be empty".to_string(),
            ));
        }
        let now = unix_now();
        let scope_id = format!("ms_{}", blake3::hash(path.as_bytes()).to_hex());
        let mut conn = self.conn()?;
        let transaction = conn.transaction()?;
        let resolved_global_entry_id = match request.global_entry_id {
            Some(global_entry_id) => Some(global_entry_id),
            None => transaction
                .query_row(
                    "SELECT id FROM global_entries WHERE path_normalized = ?1 AND is_stale = 0 LIMIT 1",
                    params![path],
                    |row| row.get(0),
                )
                .optional()?,
        };
        transaction.execute(
            r#"
            INSERT INTO managed_scopes (
                id, path, global_entry_id, enabled, allow_local_ai,
                allow_cloud_ai, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
            ON CONFLICT(path) DO UPDATE SET
                global_entry_id = COALESCE(excluded.global_entry_id, managed_scopes.global_entry_id),
                enabled = excluded.enabled,
                allow_local_ai = excluded.allow_local_ai,
                allow_cloud_ai = excluded.allow_cloud_ai,
                updated_at = excluded.updated_at
            "#,
            params![
                scope_id,
                path,
                resolved_global_entry_id,
                bool_to_i64(request.enabled),
                bool_to_i64(request.allow_local_ai),
                bool_to_i64(request.allow_cloud_ai),
                now,
            ],
        )?;
        let scope: ManagedScope = transaction.query_row(
            r#"
            SELECT id, path, global_entry_id, enabled, allow_local_ai,
                   allow_cloud_ai, created_at, updated_at
            FROM managed_scopes WHERE path = ?1
            "#,
            params![path],
            map_managed_scope,
        )?;
        super::managed_worker::retire_changed_scope_claims(&transaction)?;
        crate::db::bump_library_query_revision_in_transaction(&transaction)?;
        transaction.commit()?;
        drop(conn);
        let backfill_result = backfill_managed_scope(self, &scope);
        self.notify_managed_ai_control_wake();
        backfill_result?;
        Ok(scope)
    }

    pub fn remove_managed_scope(&self, id: &str) -> Result<bool, DbError> {
        let mut conn = self.conn()?;
        let transaction = conn.transaction()?;
        // Resolve the affected IDs before the membership cascade. A disabled
        // sibling can still own history, and user corrections are never cache.
        transaction.execute(
            r#"
            DELETE FROM ai_analysis_state
            WHERE user_corrected = 0
              AND global_entry_id IN (
                  SELECT owned.global_entry_id FROM managed_entries owned
                  WHERE owned.managed_scope_id = ?1
                    AND NOT EXISTS (
                        SELECT 1 FROM managed_entries other
                        WHERE other.global_entry_id = owned.global_entry_id
                          AND other.managed_scope_id <> ?1
                    )
              )
            "#,
            params![id],
        )?;
        // The existing foreign keys remove only this scope's jobs and items.
        let removed =
            transaction.execute("DELETE FROM managed_scopes WHERE id = ?1", params![id])?;
        if removed > 0 {
            crate::db::bump_library_query_revision_in_transaction(&transaction)?;
        }
        transaction.commit()?;
        self.notify_managed_ai_control_wake();
        Ok(removed > 0)
    }

    pub fn update_managed_scope_policy(
        &self,
        request: UpdateManagedScopePolicyRequest,
    ) -> Result<ManagedScope, DbError> {
        let mut conn = self.conn()?;
        let transaction = conn.transaction()?;
        let current: ManagedScope = transaction
            .query_row(
                r#"
                SELECT id, path, global_entry_id, enabled, allow_local_ai,
                       allow_cloud_ai, created_at, updated_at
                FROM managed_scopes WHERE id = ?1
                "#,
                params![request.id],
                map_managed_scope,
            )
            .optional()?
            .ok_or_else(|| DbError::Validation("managed scope not found".to_string()))?;
        let enabled = request.enabled.unwrap_or(current.enabled);
        let allow_local_ai = request.allow_local_ai.unwrap_or(current.allow_local_ai);
        let allow_cloud_ai = request.allow_cloud_ai.unwrap_or(current.allow_cloud_ai);
        if (enabled, allow_local_ai, allow_cloud_ai)
            == (
                current.enabled,
                current.allow_local_ai,
                current.allow_cloud_ai,
            )
        {
            return Ok(current);
        }
        let now = unix_now();
        transaction.execute(
            r#"
            UPDATE managed_scopes
            SET enabled = ?2, allow_local_ai = ?3, allow_cloud_ai = ?4, updated_at = ?5
            WHERE id = ?1
            "#,
            params![
                request.id,
                bool_to_i64(enabled),
                bool_to_i64(allow_local_ai),
                bool_to_i64(allow_cloud_ai),
                now
            ],
        )?;
        transaction.execute(
            "UPDATE managed_entries SET enabled = ?2, updated_at = ?3 WHERE managed_scope_id = ?1 AND enabled<>?2",
            params![request.id, bool_to_i64(enabled), now],
        )?;
        super::managed_worker::retire_changed_scope_claims(&transaction)?;
        if !enabled || (!allow_local_ai && !allow_cloud_ai) {
            transaction.execute(
                "UPDATE ai_jobs SET status = 'blocked_by_policy', started_at = NULL, completed_at = ?2, last_error = 'managed_scope_policy_disabled' WHERE managed_scope_id = ?1 AND status IN ('pending', 'running')",
                params![request.id, now],
            )?;
            transaction.execute(
                "UPDATE ai_job_items SET status = 'blocked_by_policy', last_error = 'managed_scope_policy_disabled', updated_at = ?2
                 WHERE status IN ('pending','running') AND job_id IN (SELECT id FROM ai_jobs WHERE managed_scope_id = ?1 AND status = 'blocked_by_policy')",
                params![request.id, now],
            )?;
            transaction.execute(
                r#"
                UPDATE ai_analysis_state
                SET status = 'blocked_by_policy', last_error = 'managed_scope_policy_disabled', updated_at = ?2
                WHERE user_corrected = 0 AND status IN ('pending','running')
                  AND global_entry_id IN (SELECT global_entry_id FROM ai_jobs WHERE managed_scope_id = ?1 AND status = 'blocked_by_policy')
                  AND NOT EXISTS (
                      SELECT 1 FROM ai_jobs job
                      WHERE job.global_entry_id = ai_analysis_state.global_entry_id
                        AND job.status IN ('pending', 'running')
                  )
                "#,
                params![request.id, now],
            )?;
        } else {
            let provider = if allow_local_ai { "local" } else { "cloud" };
            transaction.execute(
                "UPDATE ai_jobs SET status = 'pending', provider = ?2, last_error = NULL WHERE managed_scope_id = ?1 AND status = 'blocked_by_policy'",
                params![request.id, provider],
            )?;
            transaction.execute(
                "UPDATE ai_job_items SET status = 'pending', last_error = NULL, updated_at = ?2 WHERE job_id IN (SELECT id FROM ai_jobs WHERE managed_scope_id = ?1) AND status = 'blocked_by_policy'",
                params![request.id, now],
            )?;
            transaction.execute(
                "UPDATE ai_analysis_state SET status = 'pending', last_error = NULL, updated_at = ?2 WHERE global_entry_id IN (SELECT global_entry_id FROM ai_jobs WHERE managed_scope_id = ?1) AND status = 'blocked_by_policy' AND user_corrected = 0",
                params![request.id, now],
            )?;
        }
        let updated = transaction.query_row(
            r#"
            SELECT id, path, global_entry_id, enabled, allow_local_ai,
                   allow_cloud_ai, created_at, updated_at
            FROM managed_scopes WHERE id = ?1
            "#,
            params![request.id],
            map_managed_scope,
        )?;
        crate::db::bump_library_query_revision_in_transaction(&transaction)?;
        transaction.commit()?;
        self.notify_managed_ai_control_wake();
        Ok(updated)
    }

    pub fn ai_management_status(&self) -> Result<AiManagementStatus, DbError> {
        let conn = self.conn()?;
        let (
            enabled_scope_count,
            managed_entry_count,
            pending_job_count,
            running_job_count,
            cloud_scope_count,
        ): (i64, i64, i64, i64, i64) = conn.query_row(
            r#"
            SELECT
                (SELECT COUNT(*) FROM managed_scopes WHERE enabled = 1),
                (SELECT COUNT(*) FROM managed_entries WHERE enabled = 1),
                (SELECT COUNT(*) FROM ai_jobs WHERE status = 'pending'),
                (SELECT COUNT(*) FROM ai_jobs WHERE status = 'running'),
                (SELECT COUNT(*) FROM managed_scopes WHERE enabled = 1 AND allow_cloud_ai = 1)
            "#,
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )?;
        Ok(AiManagementStatus {
            worker_state: None,
            enabled_scope_count,
            managed_entry_count,
            pending_job_count,
            running_job_count,
            cloud_scope_count,
            policy_summary: if cloud_scope_count > 0 {
                "managed_scope_only_cloud_enabled".to_string()
            } else {
                "managed_scope_only_cloud_disabled".to_string()
            },
        })
    }
}

// In BINARY order all descendants are in [dir/, dir0). The range and
// the (path, rowid) cursor use the existing path index, including ties
// from different volumes. Exact matches cover a single-file scope too.
pub(super) const BACKFILL_SQL: &str = r#"
    SELECT volume_id, platform_file_id, parent_platform_file_id, name, path,
           extension, is_directory, size, created_at_fs, modified_at_fs,
           file_attributes, is_hidden, is_system, source_provider, last_seen_at,
           id, path_normalized, rowid
    FROM global_entries INDEXED BY idx_global_entries_path_normalized
    WHERE is_stale = 0
      AND path_normalized >= ?4 AND path_normalized < ?2
      AND (path_normalized = ?1 OR path_normalized >= ?3)
      AND (path_normalized, rowid) > (?4, ?5)
    ORDER BY path_normalized, rowid
    LIMIT ?6
"#;

fn backfill_managed_scope(db: &Database, scope: &ManagedScope) -> Result<(), DbError> {
    const BATCH_SIZE: i64 = 512;
    let base = scope.path.trim_end_matches('/');
    let children = format!("{base}/");
    let upper = format!("{base}0");
    let mut cursor = (scope.path.clone(), i64::MIN);
    let mut remaining_initial_jobs =
        if scope.enabled && (scope.allow_local_ai || scope.allow_cloud_ai) {
            INITIAL_MANAGED_AI_JOB_LIMIT
        } else {
            0
        };
    loop {
        // Read and bind each page in the same short write transaction.
        // A concurrent revocation or move must not be undone by a stale page.
        let mut conn = db.conn()?;
        let transaction =
            conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let current = transaction
            .query_row(
                "SELECT id, path, global_entry_id, enabled, allow_local_ai, allow_cloud_ai,
                    created_at, updated_at FROM managed_scopes WHERE id = ?1",
                params![scope.id],
                map_managed_scope,
            )
            .optional()?;
        if current.as_ref() != Some(scope) {
            return Err(DbError::Validation(
                "managed scope changed during backfill".into(),
            ));
        }
        let entries = {
            let mut statement = transaction.prepare_cached(BACKFILL_SQL)?;
            let rows = statement.query_map(
                params![scope.path, upper, children, cursor.0, cursor.1, BATCH_SIZE],
                |row| {
                    Ok((
                        global_entry_input_from_row(row)?,
                        row.get::<_, String>(15)?,
                        row.get::<_, String>(16)?,
                        row.get::<_, i64>(17)?,
                    ))
                },
            )?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let Some((_, _, path, rowid)) = entries.last() else {
            break;
        };
        cursor = (path.clone(), *rowid);
        let policies = load_enabled_scope_policies(&transaction)?;
        let now = unix_now();
        for (entry, entry_id, _, _) in &entries {
            if !super::repository::path_is_within(&normalize_path(&entry.path), &scope.path) {
                continue;
            }
            upsert_managed_entry(&transaction, &scope.id, entry_id, scope.enabled, now)?;
            if remaining_initial_jobs > 0 && !entry.is_directory {
                enqueue_ai_jobs_for_entry_with_scopes(&transaction, entry_id, entry, &policies)?;
                remaining_initial_jobs -= 1;
            }
        }
        transaction.commit()?;
        if entries.len() < BATCH_SIZE as usize {
            break;
        }
    }
    Ok(())
}

/// An inode can move out of its scope without changing its metadata
/// fingerprint. Retire only displaced links, including those in disabled
/// scopes, so re-enabling a scope cannot revive their jobs.
pub(super) fn retire_moved_memberships(
    tx: &Transaction<'_>,
    entry_id: &str,
    normalized_path: &str,
) -> Result<(), DbError> {
    let mut statement = tx.prepare_cached(
        "SELECT member.managed_scope_id, scope.path FROM managed_entries member
         JOIN managed_scopes scope ON scope.id = member.managed_scope_id
         WHERE member.global_entry_id = ?1",
    )?;
    let mut rows = statement.query(params![entry_id])?;
    let mut displaced = Vec::new();
    while let Some(row) = rows.next()? {
        if !super::repository::path_is_within(normalized_path, &row.get::<_, String>(1)?) {
            displaced.push(row.get::<_, String>(0)?);
        }
    }
    drop(rows);
    if displaced.is_empty() {
        return Ok(());
    }
    let now = unix_now();
    for id in displaced {
        tx.execute(
            "DELETE FROM managed_entries WHERE global_entry_id = ?1 AND managed_scope_id = ?2",
            params![entry_id, id],
        )?;
        tx.execute(
            "UPDATE ai_job_items SET status = 'stale', updated_at = ?3, last_error = 'managed_scope_moved'
             WHERE job_id IN (SELECT id FROM ai_jobs WHERE global_entry_id = ?1 AND managed_scope_id = ?2)
               AND status IN ('pending','running','completed','blocked_by_policy')",
            params![entry_id, id, now],
        )?;
        tx.execute(
            "UPDATE ai_jobs SET status = 'stale', completed_at = ?3, last_error = 'managed_scope_moved'
             WHERE global_entry_id = ?1 AND managed_scope_id = ?2
               AND status IN ('pending','running','completed','blocked_by_policy')",
            params![entry_id, id, now],
        )?;
    }
    tx.execute(
        "UPDATE ai_analysis_state SET status = 'stale', updated_at = ?2, last_error = 'managed_scope_moved'
         WHERE global_entry_id = ?1 AND user_corrected = 0 AND NOT EXISTS (
             SELECT 1 FROM managed_entries WHERE global_entry_id = ?1 AND enabled = 1
         )",
        params![entry_id, now],
    )?;
    Ok(())
}

fn upsert_managed_entry(
    transaction: &Transaction<'_>,
    scope_id: &str,
    global_entry_id: &str,
    enabled: bool,
    now: i64,
) -> Result<(), DbError> {
    let id = format!(
        "me_{}",
        blake3::hash(format!("{scope_id}\0{global_entry_id}").as_bytes()).to_hex()
    );
    transaction.execute(
        r#"
        INSERT INTO managed_entries (id, global_entry_id, managed_scope_id, enabled, created_at, updated_at)
        VALUES (?1, ?2, ?3, ?4, ?5, ?5)
        ON CONFLICT(global_entry_id, managed_scope_id) DO UPDATE SET enabled = excluded.enabled, updated_at = excluded.updated_at
        "#,
        params![id, global_entry_id, scope_id, bool_to_i64(enabled), now],
    )?;
    Ok(())
}

fn map_managed_scope(row: &rusqlite::Row<'_>) -> rusqlite::Result<ManagedScope> {
    Ok(ManagedScope {
        id: row.get(0)?,
        path: row.get(1)?,
        global_entry_id: row.get(2)?,
        enabled: row.get::<_, i64>(3)? != 0,
        allow_local_ai: row.get::<_, i64>(4)? != 0,
        allow_cloud_ai: row.get::<_, i64>(5)? != 0,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

fn bool_to_i64(value: bool) -> i64 {
    i64::from(value)
}
