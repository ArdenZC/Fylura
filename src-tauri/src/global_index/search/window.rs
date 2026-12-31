//! Bounded recency windows for matches that have no usable FTS posting.
//! The modification index has an implicit rowid tie-breaker, but search
//! orders equal timestamps by binary entry ID. Never sort an entire tie
//! (including all NULL times) in SQLite just to return the next few rows.
use rusqlite::{params, Connection, Params};

pub(super) struct Key {
    pub time: Option<i64>,
    pub id: String,
    // A large tie is visited in bounded primary-key order. Entries with
    // another time only advance that seek, never become result candidates.
    pub rowid: Option<i64>,
}

fn read_keys(conn: &Connection, suffix: &str, params: impl Params) -> rusqlite::Result<Vec<Key>> {
    // Older databases can contain rows without a stable ID. They still
    // count in source facts but cannot be emitted or used as a seek token.
    let sql =
        format!("SELECT rowid,id,modified_at_fs FROM global_entries WHERE id IS NOT NULL {suffix}");
    let mut statement = conn.prepare_cached(&sql)?;
    let keys = statement.query_map(params, |row| {
        Ok(Key {
            rowid: Some(row.get(0)?),
            id: row.get(1)?,
            time: row.get(2)?,
        })
    })?;
    keys.collect()
}

fn large_tie(
    conn: &Connection,
    time: Option<i64>,
    after: Option<&str>,
    count: usize,
) -> rusqlite::Result<Vec<Key>> {
    let count = count as i64;
    let mut keys = if let Some(id) = after {
        read_keys(conn, "AND id>?1 ORDER BY id LIMIT ?2", params![id, count])?
    } else {
        read_keys(conn, "ORDER BY id LIMIT ?1", [count])?
    };
    for key in &mut keys {
        if key.time != time {
            key.time = time;
            key.rowid = None;
        }
    }
    Ok(keys)
}

/// Returns keys in seek order and whether the entire durable stream ended.
/// Only keys are read before the normal SQL source and scope predicates.
pub(super) fn next(
    conn: &Connection,
    after: Option<(Option<i64>, &str)>,
    count: usize,
) -> rusqlite::Result<(Vec<Key>, bool)> {
    let probe = count as i64 + 1;
    let mut keys = if let Some((time, id)) = after {
        let mut tied = read_keys(
            conn,
            "AND modified_at_fs IS ?1 LIMIT ?2",
            params![time, probe],
        )?;
        if tied.len() > count {
            tied = large_tie(conn, time, Some(id), count)?;
        } else {
            tied.retain(|key| key.id.as_str() > id);
            tied.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        }
        if !tied.is_empty() || time.is_none() {
            let done = time.is_none() && tied.len() < count;
            return Ok((tied, done));
        }
        let mut older = read_keys(
            conn,
            "AND modified_at_fs<?1 ORDER BY modified_at_fs DESC LIMIT ?2",
            params![time, probe],
        )?;
        if (older.len() as i64) < probe {
            older.extend(read_keys(
                conn,
                "AND modified_at_fs IS NULL LIMIT ?1",
                [probe - older.len() as i64],
            )?);
        }
        older
    } else {
        read_keys(conn, "ORDER BY modified_at_fs DESC LIMIT ?1", [probe])?
    };
    let done = keys.len() <= count;
    if !done {
        // An incomplete last timestamp cannot be emitted in rowid order.
        // Defer that group until it is first in the next probe.
        let boundary = keys[count].time;
        keys.truncate(keys.partition_point(|k| k.time != boundary));
        if keys.is_empty() {
            return Ok((large_tie(conn, boundary, None, count)?, false));
        }
    }
    keys.sort_unstable_by(|a, b| b.time.cmp(&a.time).then_with(|| a.id.cmp(&b.id)));
    Ok((keys, done))
}
