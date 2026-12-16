use super::*;
use std::collections::VecDeque;

// At most one forward-only, 64 KiB numeric hint per database. Never hold a
// snapshot, query string, document body, grant, filename or live connection.
const WINDOW: usize = 8192;

#[derive(Default)]
pub(crate) struct SearchWindow {
    cursor_hash: String,
    library: i64,
    created: Option<Instant>,
    pub(super) ids: VecDeque<i64>,
    pub(super) exhausted: bool,
}

impl SearchWindow {
    pub(super) fn take(db: &Database, request: &ContentArtifactPageRequest) -> Self {
        let cached = db
            .content_window
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        let Some(cursor) = request.cursor.as_deref() else {
            return Self::default();
        };
        cached
            .filter(|w| {
                w.library == request.expected_library_revision
                    && w.cursor_hash == hash_bytes(cursor)
                    && w.created
                        .is_some_and(|time| time.elapsed() < Duration::from_secs(30))
            })
            .unwrap_or_default()
    }

    pub(super) fn load(
        conn: &Connection,
        where_clause: &str,
        seek: &str,
        bindings: &[SqlValue],
    ) -> Result<Self, DbError> {
        let sql = format!(
            "SELECT content_artifact_fts.rowid
              FROM content_artifacts ca JOIN files f ON f.id=ca.file_id
              JOIN content_scope_policies p ON p.scan_root_id=ca.scan_root_id
              JOIN content_artifact_fts ON content_artifact_fts.artifact_id=ca.id
              WHERE {where_clause}{seek}
              ORDER BY ca.updated_at DESC,ca.id DESC LIMIT {WINDOW}"
        );
        let mut stmt = conn.prepare(&sql)?;
        let ids = stmt
            .query_map(params_from_iter(bindings.iter()), |row| row.get(0))?
            .collect::<Result<VecDeque<i64>, _>>()?;
        Ok(Self {
            created: Some(Instant::now()),
            exhausted: ids.len() < WINDOW,
            ids,
            ..Self::default()
        })
    }

    pub(super) fn restrict(&self, bindings: &mut Vec<SqlValue>) -> String {
        let count = self.ids.len().min(128);
        bindings.extend(self.ids.iter().take(count).copied().map(SqlValue::Integer));
        let slots = std::iter::repeat_n("?", count)
            .collect::<Vec<_>>()
            .join(",");
        format!(" AND content_artifact_fts.rowid IN ({slots})")
    }
    pub(super) fn advance(&mut self, n: usize) {
        self.ids.drain(..n);
    }
    pub(super) fn after(&self, n: usize) -> Self {
        Self {
            ids: self.ids.range(n..).copied().collect(),
            created: self.created,
            exhausted: self.exhausted,
            ..Self::default()
        }
    }
    pub(super) fn publish(mut self, db: &Database, cursor: &str, library: i64) {
        if self.ids.is_empty() {
            return;
        }
        self.cursor_hash = hash_bytes(cursor);
        self.library = library;
        if let Ok(mut slot) = db.content_window.lock() {
            *slot = Some(self);
        }
    }
}
