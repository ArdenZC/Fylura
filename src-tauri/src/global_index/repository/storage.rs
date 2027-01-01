//! Best-effort maintenance after a successful source publication. No timer,
//! new connection, durable cursor or change to the source operation outcome.
use super::{passive_wal_checkpoint, sqlite_wal_file_bytes, Database, SourceOperationOwner};
use crate::global_index::models::unix_now;
use rusqlite::{params, Connection};
use std::time::{Duration, Instant};

// Eviction merely restarts a later bounded scan. These hints grant no
// authorization and never represent rebuild or recovery progress.
const MAX_SCAN_HINTS: usize = 256;
const SCAN_ROWS: i64 = 256;
const MAX_DELETIONS: usize = 64;
const MAX_TEXT_BYTES: i64 = 64 * 1024;
const LAST_SEEN_GRACE_SECONDS: i64 = 7 * 24 * 60 * 60;

// idx_global_entries_volume ends in the implicit rowid. Scan a *window*
// before filtering so a million protected ancestors cannot force a full scan.
const SCAN: &str = "
    SELECT rowid, CASE WHEN is_directory=0 AND (scope_decision='deleted'
                    OR (scope_decision='unseen' AND last_seen_at < ?5))
                        AND last_seen_at BETWEEN 1 AND ?3
        THEN length(CAST(name AS BLOB)) + length(CAST(path AS BLOB))
             + length(CAST(extension AS BLOB)) ELSE 0 END
    FROM global_entries INDEXED BY idx_global_entries_volume
    WHERE volume_id=?1 AND is_stale=1 AND rowid>?2
    ORDER BY rowid LIMIT ?4";

// This list covers Schema 53's SET NULL and CASCADE children, including
// disabled memberships, finished jobs and user corrections. A new schema must
// review the list before collection resumes. The ordinary DELETE trigger
// maintains the external-content FTS index in this same transaction.
const DELETE_UNREFERENCED: &str = "
    DELETE FROM global_entries
    WHERE rowid=?1 AND volume_id=?2 AND is_stale=1 AND is_directory=0
      AND (scope_decision='deleted' OR (scope_decision='unseen' AND last_seen_at < ?3))
      AND NOT EXISTS (SELECT 1 FROM managed_scopes INDEXED BY idx_managed_scopes_global_entry_id WHERE global_entry_id=global_entries.id)
      AND NOT EXISTS (SELECT 1 FROM managed_entries WHERE global_entry_id=global_entries.id)
      AND NOT EXISTS (SELECT 1 FROM ai_analysis_state WHERE global_entry_id=global_entries.id)
      AND NOT EXISTS (SELECT 1 FROM ai_jobs WHERE global_entry_id=global_entries.id)
      AND NOT EXISTS (SELECT 1 FROM ai_job_items INDEXED BY idx_ai_job_items_global_entry_id WHERE global_entry_id=global_entries.id)";

impl Database {
    #[cfg(test)]
    fn maintain_index_storage(&self, conn: &mut Connection, owner: &SourceOperationOwner) {
        self.maintain_index_storage_cancellable(conn, owner, &|| false);
    }

    pub(super) fn maintain_index_storage_cancellable(
        &self,
        conn: &mut Connection,
        owner: &SourceOperationOwner,
        cancelled: &dyn Fn() -> bool,
    ) {
        if cancelled() {
            return;
        }
        // Preserve custom busy handlers (which report a timeout of zero) and
        // the existing large-initial-build checkpoint suppression session.
        let Ok(timeout @ 1..) =
            conn.pragma_query_value(None, "busy_timeout", |r| r.get::<_, u32>(0))
        else {
            return;
        };
        if !matches!(
            conn.pragma_query_value(None, "wal_autocheckpoint", |r| r.get::<_, i64>(0)),
            Ok(1..)
        ) || conn.busy_timeout(Duration::ZERO).is_err()
        {
            return;
        }
        let result = self.maintain_index_without_wait(
            conn,
            owner,
            Self::SQLITE_JOURNAL_RETAIN_BYTES as u64,
            cancelled,
        );
        if let Err(error) = conn.busy_timeout(Duration::from_millis(timeout.into())) {
            log::warn!(target: "global_index::repository", "restoring SQLite busy timeout failed: {error}");
        }
        if let Err(error) = result {
            log::debug!(target: "global_index::repository", "index maintenance deferred: {error}");
        }
    }

    fn maintain_index_without_wait(
        &self,
        conn: &mut Connection,
        owner: &SourceOperationOwner,
        wal_limit: u64,
        cancelled: &dyn Fn() -> bool,
    ) -> rusqlite::Result<()> {
        // A pinned WAL affects reclamation of the sidecar only. A separate
        // no-wait transaction can still reclaim a bounded set of stale rows.
        self.trim_recyclable_wal(conn, wal_limit)?;
        let cursor = self
            .stale_index_scan_positions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&owner.volume_id)
            .copied()
            .unwrap_or_default();
        let started = Instant::now();
        // Deferred acquisition keeps a no-op sweep read-only. If another
        // writer wins the race, SQLite rejects the snapshot upgrade and the
        // whole sweep rolls back without moving the scan hint.
        let tx = conn.transaction()?;
        let eligible = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM global_volumes
                WHERE id=?1 AND operation_revision=?2 AND enabled=1
                  AND index_status='ready' AND last_error IS NULL AND last_full_index_at>0
                  AND operation_owner_id IS NULL AND operation_state IS NULL
                  AND ((platform='windows' AND scope_authorization_state='authorized')
                    OR (platform='macos' AND scope_authorization_state='not_required'))
                  AND coverage_pending=0 AND rebuild_intent_revision=rebuild_completed_revision)
              AND (SELECT user_version FROM pragma_user_version)=?3
              AND (SELECT foreign_keys FROM pragma_foreign_keys)=1
              AND NOT EXISTS (SELECT 1 FROM global_volumes WHERE fts_bulk_build=1)
              AND NOT EXISTS (SELECT 1 FROM global_fts_bulk_delete_guard)
              AND NOT EXISTS (SELECT 1 FROM sqlite_schema
                 WHERE lower(name) GLOB 'global_index_generation*')
              AND NOT EXISTS (
                SELECT 1 FROM main.sqlite_schema s, pragma_foreign_key_list(s.name) k
                WHERE s.type='table' AND k.[table]='global_entries' COLLATE NOCASE
                  AND (s.name NOT IN ('managed_scopes','managed_entries','ai_analysis_state','ai_jobs','ai_job_items')
                      OR k.[from] IS NOT 'global_entry_id' OR k.[to] IS NOT 'id'))",
            params![owner.volume_id, owner.revision, 53],
            |r| r.get::<_, bool>(0),
        )?;
        if !eligible || cancelled() {
            return Ok(());
        }
        // Never retire the only evidence of an interrupted baseline. Unseen
        // files must predate a successful full rebuild with a live successor.
        // Unknown coverage and ancestor rows are not deletion candidates.
        let successor: i64 = tx.query_row(
            "SELECT CASE WHEN EXISTS(SELECT 1 FROM (
                SELECT scope_decision FROM global_entries INDEXED BY idx_global_entries_volume
                WHERE volume_id=?1 AND is_stale=0 LIMIT 256
             ) WHERE scope_decision='include') THEN last_full_index_at ELSE 0 END
             FROM global_volumes WHERE id=?1",
            [&owner.volume_id],
            |r| r.get(0),
        )?;
        let window = tx
            .prepare_cached(SCAN)?
            .query_map(
                params![
                    owner.volume_id,
                    cursor,
                    unix_now().saturating_sub(LAST_SEEN_GRACE_SECONDS),
                    SCAN_ROWS,
                    successor
                ],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut next = 0;
        let mut deleted = 0;
        let mut bytes_left = MAX_TEXT_BYTES;
        if !window.is_empty() {
            let mut delete = tx.prepare_cached(DELETE_UNREFERENCED)?;
            for &(rowid, bytes) in &window {
                // Drop the whole deferred transaction and leave its hint unchanged.
                if cancelled() {
                    return Ok(());
                }
                if deleted == MAX_DELETIONS
                    || (next != 0 && started.elapsed() >= Duration::from_millis(20))
                {
                    break;
                }
                if (1..=MAX_TEXT_BYTES).contains(&bytes) {
                    if bytes > bytes_left {
                        break;
                    }
                    deleted += delete.execute(params![rowid, owner.volume_id, successor])?;
                    bytes_left -= bytes;
                }
                next = rowid;
            }
        }
        if cancelled() {
            return Ok(());
        }
        tx.commit()?;
        let mut positions = self
            .stale_index_scan_positions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if next == 0
            || (window.len() < SCAN_ROWS as usize && window.last().is_some_and(|r| r.0 == next))
        {
            positions.remove(&owner.volume_id);
        } else {
            if positions.len() >= MAX_SCAN_HINTS && !positions.contains_key(&owner.volume_id) {
                if let Some(evicted) = positions.keys().next().cloned() {
                    positions.remove(&evicted);
                }
            }
            positions.insert(owner.volume_id.clone(), next);
        }
        drop(positions);
        if deleted > 0 {
            crate::global_index::qa_trace::record(&format!(
                "global_index_storage scanned={} deleted={deleted} elapsed_us={}",
                window.len(),
                started.elapsed().as_micros()
            ));
        }
        Ok(())
    }

    // Called in autocommit with no busy wait. The file length is a high-water
    // signal only. SQLite decides whether live frames can be checkpointed and
    // whether readers still require the WAL. Never unlink a sidecar.
    fn trim_recyclable_wal(&self, conn: &Connection, limit: u64) -> rusqlite::Result<bool> {
        let before = sqlite_wal_file_bytes(self.path());
        if before <= limit {
            return Ok(true);
        }
        let (busy, log, done) = conn.query_row("PRAGMA wal_checkpoint(NOOP)", [], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
        // Leave a large backlog to the normal writer checkpoint policy. A
        // maintenance pass must not take on a multi-gigabyte copy itself.
        if busy != 0 || log < 0 || done < 0 || log - done > 1_000 {
            return Ok(false);
        }
        if log != done {
            let (busy, log, done) = passive_wal_checkpoint(conn)?;
            if busy != 0 || log != done {
                return Ok(false);
            }
        }
        let busy = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            row.get::<_, i64>(0)
        })?;
        if crate::global_index::qa_trace::is_enabled() {
            crate::global_index::qa_trace::record(&format!(
                "global_index_wal_checkpoint mode=truncate busy={busy} log_frames={log} checkpointed_frames={done} wal_before_bytes={before} wal_after_bytes={} active_transactions_local={}",
                sqlite_wal_file_bytes(self.path()), crate::global_index::qa_trace::active_transaction_count()
            ));
        }
        Ok(busy == 0)
    }
}

#[cfg(test)]
mod storage_budget;
