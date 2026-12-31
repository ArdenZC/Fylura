//! A cursor never pins a WAL reader between requests. Its scope is a hard
//! fence. A change to the indexed candidates instead requires proving that
//! the already consumed prefix still leads to the same continuation.
use super::{Candidate, Overlay, Plan, Position, STALE};
use crate::db::DbError;
use crate::global_index::{coverage, models::GlobalSearchResult};
use rusqlite::Connection;
use std::time::{Duration, Instant};

/// Read in the same transaction as the results. Do not bind the cursor to
/// heartbeat timestamps, incremental operation IDs or estimated totals.
pub(in crate::global_index) fn cursor_scope(
    conn: &Connection,
    source: Option<&str>,
) -> Result<String, DbError> {
    let mut hash = blake3::Hasher::new();
    hash.update(&coverage::load_policy(conn)?.revision.to_le_bytes());
    let mut stmt = conn.prepare_cached(
        "SELECT json_array(id,platform,stable_volume_id,mount_path,filesystem_type,
                drive_kind,provider,scope_authorization_state,coverage_pending,
                fts_bulk_build,rebuild_intent_revision,rebuild_completed_revision,
                index_status='permission_required')
         FROM global_volumes WHERE enabled=1 AND (?1 IS NULL OR id=?1) ORDER BY id",
    )?;
    let mut rows = stmt.query([source])?;
    while let Some(row) = rows.next()? {
        hash.update(row.get::<_, String>(0)?.as_bytes());
    }
    Ok(hash.finalize().to_hex().to_string())
}

#[derive(Clone, Default)]
pub(super) struct Prefix {
    snapshot: Option<(u64, String)>,
    pub(super) changed: bool,
    offset_only: bool,
    count: u64,
    digest: [u8; 32],
}

impl Prefix {
    // Include identities in backend order, before live ACL filtering. Neither
    // paths nor suppressed IDs nor an unbounded list of results are retained.
    pub(super) fn include(&mut self, row: &GlobalSearchResult) {
        let mut hash = blake3::Hasher::new();
        hash.update(&self.digest);
        hash.update(row.id.as_bytes());
        self.digest = *hash.finalize().as_bytes();
        self.count += 1;
    }
}

impl Position {
    pub(in crate::global_index) fn bind_snapshot(
        &mut self,
        entry_revision: u64,
        source_revision: &str,
        offset: u32,
    ) {
        let snapshot = (entry_revision, source_revision.to_owned());
        self.prefix.changed = self
            .prefix
            .snapshot
            .as_ref()
            .is_some_and(|old| old != &snapshot);
        if self.prefix.snapshot.is_none() {
            // A legacy numeric request did not witness its earlier candidates.
            self.prefix.offset_only = offset > 0;
        }
        self.prefix.snapshot = Some(snapshot);
    }
}

#[derive(Clone, Copy)]
pub(super) enum Bound<'a> {
    Page(usize),
    Verify(&'a Position),
}

impl Bound<'_> {
    pub(super) fn reached(&self, current: &Position, candidate: Option<&Candidate>) -> bool {
        let Self::Verify(saved) = self else {
            return false;
        };
        if current.tier != saved.tier {
            return current.tier > saved.tier;
        }
        let Some((time, id)) = saved.seek() else {
            return true;
        };
        // BM25 scores depend on the entire corpus. Recompute the boundary
        // from its ordinal, then compare the ordered prefix before using it.
        if saved.bm25 && saved.tier >= 4 {
            return current.prefix.count >= saved.prefix.count;
        }
        // Sparse scans can end on a rejected or deleted key. Validate through
        // that seek tuple, including matches newly inserted ahead of it.
        current.seek() == saved.seek()
            || candidate.is_some_and(|row| {
                let (t, key, _) = row.order();
                (t, key) > (std::cmp::Reverse(time), id)
            })
    }
}

impl Plan<'_> {
    pub(super) fn revalidate_prefix(
        &self,
        conn: &Connection,
        saved: &mut Position,
        cancelled: &dyn Fn() -> bool,
        overlay: Option<&dyn Overlay>,
    ) -> Result<(), String> {
        if saved.prefix.offset_only {
            return Err(STALE.into());
        }
        let mut current = Position {
            bm25: saved.bm25,
            ..Default::default()
        };
        let start = Instant::now();
        loop {
            let (_, more) = self.scan(
                conn,
                &mut current,
                Bound::Verify(saved),
                |_| false,
                cancelled,
                overlay,
            )?;
            if !more {
                break;
            }
            if start.elapsed() > Duration::from_millis(500) {
                return Err(STALE.into());
            }
        }
        if current.prefix.count != saved.prefix.count
            || current.prefix.digest != saved.prefix.digest
        {
            return Err(STALE.into());
        }
        if saved.bm25 && saved.tier >= 4 && saved.after.is_some() {
            if current.tier != saved.tier || current.after.is_none() {
                return Err(STALE.into());
            }
            saved.after = current.after;
        }
        saved.prefix.changed = false;
        Ok(())
    }
}
