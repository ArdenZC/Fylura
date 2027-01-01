use super::*;
use tokio::sync::mpsc;

pub(super) const RAW_TTL: i64 = 7 * 24 * 60 * 60;

// The caller's IMMEDIATE transaction owns both text and FTS. A successful
// local rebuild resets created_at. Provider updates never extend this clock.
pub(super) fn enforce(tx: &rusqlite::Transaction<'_>, now: i64) -> Result<(), DbError> {
    let cutoff = now.saturating_sub(RAW_TTL);
    tx.execute(
        "UPDATE content_artifacts SET raw_text=NULL, text_retained=0,
             revision=revision+1, updated_at=?1 WHERE id IN (
             SELECT id FROM (
                 SELECT id, created_at,
                     SUM(length(CAST(raw_text AS BLOB))) OVER (
                         ORDER BY created_at DESC, id DESC
                     ) AS retained_bytes
                 FROM content_artifacts WHERE text_retained=1
             ) WHERE created_at<=?2 OR retained_bytes>?3
         )",
        params![now, cutoff, MAX_RETAINED_TEXT_BYTES],
    )?;
    tx.execute(
        "UPDATE content_artifact_fts SET raw_text=NULL
         WHERE raw_text IS NOT NULL AND artifact_id IN
             (SELECT id FROM content_artifacts WHERE text_retained=0)",
        [],
    )?;
    Ok(())
}

fn delay_until_expiry(db: &Database) -> Result<Option<Duration>, DbError> {
    let conn = db.conn()?;
    let oldest: Option<i64> = conn.query_row(
        "SELECT min(deadline) FROM (
             SELECT min(created_at)+?1 AS deadline FROM content_artifacts WHERE text_retained=1
             UNION ALL
             SELECT min(updated_at)+?2 FROM content_artifacts WHERE status='stale'
             UNION ALL
             SELECT min(updated_at)+?2 FROM content_runs
                WHERE status IN ('completed','partially_completed','cancelled','failed','stale')
             UNION ALL
             SELECT unixepoch() WHERE EXISTS(
                SELECT 1 FROM content_runs
                WHERE status IN ('completed','partially_completed','cancelled','failed','stale')
                LIMIT 1 OFFSET 100)
         )",
        params![RAW_TTL, 30 * 24 * 60 * 60 + 1],
        |row| row.get(0),
    )?;
    Ok(oldest.map(|deadline| {
        let seconds = deadline.saturating_sub(crate::db::current_unix_seconds());
        Duration::from_secs(seconds.clamp(0, 30 * 24 * 60 * 60 + 1) as u64)
    }))
}

impl ContentRunManager {
    pub fn with_retention(db: Database) -> Self {
        let (sender, mut wake) = mpsc::channel(1);
        let manager = Self(Arc::new(Mutex::new(ContentRunRegistry {
            retention: Some(sender),
            ..Default::default()
        })));
        // No polling or open connection while idle. Recompute on a write,
        // lifecycle recovery or the earliest deadline. Dropping the last
        // manager closes the channel, including during a scheduled delay.
        tauri::async_runtime::spawn(async move {
            let mut prune = true;
            loop {
                let owner = db.clone();
                let work = tauri::async_runtime::spawn_blocking(move || {
                    if prune {
                        owner.prune_content_artifacts()?;
                    }
                    delay_until_expiry(&owner)
                })
                .await;
                let retry = !matches!(work, Ok(Ok(_)));
                let delay = match work {
                    Ok(Ok(value)) => value,
                    _ => {
                        log::warn!("Content retention cleanup failed; retry scheduled.");
                        Some(Duration::from_secs(60))
                    }
                };
                prune = match delay {
                    None if wake.recv().await.is_none() => break,
                    None => false,
                    Some(delay) => match tokio::time::timeout(delay, wake.recv()).await {
                        Ok(None) => break,
                        Ok(Some(())) => retry,
                        Err(_) => true,
                    },
                };
            }
        });
        manager
    }

    pub fn retention_changed(&self) {
        if let Ok(registry) = self.0.lock() {
            if let Some(sender) = registry.retention.as_ref() {
                let _ = sender.try_send(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_cap_expiry_and_failed_cleanup_roll_back_together() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE content_artifacts(id TEXT PRIMARY KEY, text_retained INTEGER, raw_text TEXT,
             revision INTEGER, created_at INTEGER, updated_at INTEGER);
             CREATE VIRTUAL TABLE content_artifact_fts USING fts5(artifact_id UNINDEXED, raw_text);
             INSERT INTO content_artifacts VALUES ('expired',1,'old',1,1,9999999),
               ('overflow',1,'中文',1,700000,700000),
               ('current',1,zeroblob(4194300),1,700001,700001);
             INSERT INTO content_artifact_fts SELECT id,raw_text FROM content_artifacts;
             CREATE TRIGGER stop_cleanup BEFORE UPDATE ON content_artifacts
                WHEN NEW.id='overflow' BEGIN SELECT RAISE(ABORT,'cleanup failed'); END;",
        ).unwrap();
        let retained = |db: &Connection| -> (i64, i64) {
            db.query_row("SELECT count(*), (SELECT count(*) FROM content_artifact_fts WHERE raw_text IS NOT NULL)
                FROM content_artifacts WHERE text_retained=1", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
        };
        assert!(enforce(&db.transaction().unwrap(), 700002).is_err());
        assert_eq!(retained(&db), (3, 3));
        db.execute_batch("DROP TRIGGER stop_cleanup").unwrap();
        let tx = db.transaction().unwrap();
        enforce(&tx, 700002).unwrap();
        tx.commit().unwrap();
        assert_eq!(retained(&db), (1, 1));
        let tx = db.transaction().unwrap();
        enforce(&tx, 700001 + RAW_TTL).unwrap();
        tx.commit().unwrap();
        assert_eq!(retained(&db), (0, 0));
    }
}
