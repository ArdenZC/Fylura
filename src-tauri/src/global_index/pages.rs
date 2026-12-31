//! Continuations are ephemeral seek positions, never result sets. The renderer
//! only gets a nonce, including when the last examined row failed its live ACL.
use super::{
    conditions::Matcher,
    models::*,
    search::{self, canonical},
};
use rusqlite::{functions::FunctionFlags, params_from_iter, types::Value, Connection};
use std::collections::VecDeque;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

#[path = "search/window.rs"]
mod window;

#[path = "pages/continuity.rs"]
mod continuity;
pub(super) use continuity::cursor_scope;
use continuity::{Bound, Prefix};

const STALE: &str = "global_search_cursor_stale";
const MAX_CURSORS: usize = 4096;
const SCAN_BUDGET: usize = 4096;
static CURSORS: LazyLock<Mutex<VecDeque<(String, Position)>>> = LazyLock::new(Mutex::default);

#[derive(Clone, Default)]
pub(super) struct Position {
    fingerprint: [u8; 32],
    prefix: Prefix,
    tier: u8,
    after: Option<(Option<i64>, String, f64)>,
    pub visible: u32,
    pub filtered: bool,
    pub offset: u32,
    // FTS fallback uses BM25. Filename-first uses word/substring/path tiers.
    bm25: bool,
    overlay_exhausted: bool,
}

impl Position {
    pub fn resume(
        cursor: Option<&str>,
        query: &str,
        filters: &SearchFilters,
        revision: &str,
        generation: u64,
    ) -> Result<Self, String> {
        let bytes =
            serde_json::to_vec(&(query, filters, revision, generation)).map_err(|_| STALE)?;
        let fingerprint = *blake3::hash(&bytes).as_bytes();
        if let Some(token) = cursor {
            return CURSORS
                .lock()
                .map_err(|_| STALE)?
                .iter()
                .rev()
                .find(|(id, p)| id == token && p.fingerprint == fingerprint)
                .map(|(_, p)| p.clone())
                .ok_or_else(|| STALE.to_owned());
        }
        Ok(Self {
            fingerprint,
            ..Default::default()
        })
    }

    pub fn save(self) -> Result<String, String> {
        let id = format!("s3-{}", uuid::Uuid::new_v4());
        let mut cursors = CURSORS.lock().map_err(|_| STALE)?;
        if cursors.len() >= MAX_CURSORS {
            cursors.pop_front();
        }
        cursors.push_back((id.clone(), self));
        Ok(id)
    }

    fn advance(&mut self, row: &GlobalSearchResult) {
        self.after = Some((row.modified_at_fs, row.id.clone(), row.rank));
    }

    fn seek(&self) -> Option<(Option<i64>, &str)> {
        self.after.as_ref().map(|(ts, id, _)| (*ts, id.as_str()))
    }

    pub fn following_fast_page(&mut self, row: &GlobalSearchResult, q: &str, filename_first: bool) {
        let short = search::short_literal(q);
        self.bm25 = !short && (!filename_first || row.rank < 0.0);
        let name = canonical::key(&row.name);
        let ext = canonical::key(&row.extension);
        let q = &canonical::key(q);
        self.tier = fast_tier(&name, &ext, q).unwrap_or_else(|| {
            if short || self.bm25 {
                4
            } else {
                fuzzy_tier(&name, &ext, q)
            }
        });
        self.advance(row);
        self.prefix.include(row);
    }
}

fn fast_tier(name: &str, ext: &str, q: &str) -> Option<u8> {
    if name == q {
        Some(0)
    } else if name.starts_with(q) {
        Some(1)
    } else if ext == search::extension_key(q) {
        Some(2)
    } else if ext.starts_with(q) {
        Some(3)
    } else {
        None
    }
}

fn location_key(path: &str) -> String {
    path.to_lowercase().replace('\\', "/")
}

fn location_matches(path: &str, needle: &str) -> bool {
    location_key(path).contains(needle)
}

fn fuzzy_tier(name: &str, extension: &str, q: &str) -> u8 {
    super::filename_search::filename_match_class(name, q).map_or_else(
        || if extension.contains(q) { 5 } else { 6 },
        |class| 4 + class,
    )
}

pub(super) trait Overlay {
    fn next_rows(
        &self,
        literal: Option<(&str, u8)>,
        after: Option<(Option<i64>, &str)>,
        count: usize,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<GlobalSearchResult>, String>;
}

pub(super) fn seek_order(a: &GlobalSearchResult, b: &GlobalSearchResult) -> std::cmp::Ordering {
    b.modified_at_fs
        .cmp(&a.modified_at_fs)
        .then_with(|| a.id.cmp(&b.id))
}

pub(super) struct Plan<'a> {
    pub query: &'a str,
    pub filters: &'a SearchFilters,
    pub matcher: Matcher,
}

enum Range<'a> {
    Ranked,
    Tied,
    Older,
    Unknown,
    Window(&'a [window::Key]),
}

// Even nonmatches have a seek position. Only approved rows ever contain
// filename, path or other result metadata.
enum Candidate {
    Stored(GlobalSearchResult),
    Transient(GlobalSearchResult),
    Examined(window::Key),
}

impl Candidate {
    fn order(&self) -> (std::cmp::Reverse<Option<i64>>, &str, u8) {
        match self {
            Self::Stored(r) => (std::cmp::Reverse(r.modified_at_fs), &r.id, 0),
            Self::Transient(r) => (std::cmp::Reverse(r.modified_at_fs), &r.id, 1),
            Self::Examined(k) => (std::cmp::Reverse(k.time), &k.id, 2),
        }
    }
}

/// Keep the numeric first page in the same order as a continuation even
/// when several indexed spellings contribute to each fast tier.
pub(super) fn canonical_fast_candidates(
    conn: &Connection,
    query: &str,
    limit: usize,
) -> rusqlite::Result<Vec<GlobalSearchResult>> {
    let plan = Plan {
        query,
        filters: &SearchFilters::default(),
        matcher: Matcher::Literal,
    };
    let mut rows = Vec::new();
    for tier in 0..=3 {
        let pos = Position {
            tier,
            ..Default::default()
        };
        rows.extend(plan.batch(conn, &pos, limit - rows.len())?);
        if rows.len() == limit {
            break;
        }
    }
    Ok(rows)
}

/// The legacy numeric entry point has no cursor for a partial scan. Keep
/// its candidate window deterministic and use the same matching rules.
pub(super) fn short_name_candidates(
    conn: &Connection,
    query: &str,
    limit: usize,
) -> rusqlite::Result<Vec<GlobalSearchResult>> {
    let plan = Plan {
        query,
        filters: &SearchFilters::default(),
        matcher: Matcher::Literal,
    };
    let mut pos = Position {
        tier: 4,
        ..Default::default()
    };
    let mut budget = SCAN_BUDGET;
    let mut hits = Vec::new();
    while budget > 0 && hits.len() < limit {
        let (keys, done) = window::next(conn, pos.seek(), budget.min(256))?;
        let Some(tail) = keys.last() else { break };
        budget -= keys.len();
        hits.extend(plan.range(conn, &pos, limit - hits.len(), Range::Window(&keys))?);
        if done {
            break;
        }
        pos.after = Some((tail.time, tail.id.clone(), 0.0));
    }
    Ok(hits)
}

impl Plan<'_> {
    fn ranked(&self) -> bool {
        matches!(self.matcher, Matcher::Literal) && !self.query.is_empty()
    }

    // Each tier excludes all higher tiers. The continuation seeks directly
    // by rank, nullable modification time and stable binary entry ID.
    fn batch(
        &self,
        conn: &Connection,
        pos: &Position,
        count: usize,
    ) -> rusqlite::Result<Vec<GlobalSearchResult>> {
        if pos.after.is_none() || (pos.tier >= 4 && pos.bm25) {
            return self.range(conn, pos, count, Range::Ranked);
        }
        // Split equal timestamps from older timestamps. A single OR causes
        // SQLite to walk the extension/name index from the beginning again.
        let mut rows = self.range(conn, pos, count, Range::Tied)?;
        if rows.len() < count
            && pos
                .after
                .as_ref()
                .is_some_and(|(time, _, _)| time.is_some())
        {
            rows.extend(self.range(conn, pos, count - rows.len(), Range::Older)?);
            if rows.len() < count {
                rows.extend(self.range(conn, pos, count - rows.len(), Range::Unknown)?);
            }
        }
        Ok(rows)
    }

    fn range(
        &self,
        conn: &Connection,
        pos: &Position,
        count: usize,
        range: Range<'_>,
    ) -> rusqlite::Result<Vec<GlobalSearchResult>> {
        let q = self.query.to_lowercase();
        let f = self.filters;
        let mut args = Vec::<Value>::new();
        fn slot(args: &mut Vec<Value>, value: Value) -> String {
            args.push(value);
            format!("?{}", args.len())
        }
        let mut bind = |value: Value| slot(&mut args, value);
        let mut clauses=vec!["gv.id=ge.volume_id AND gv.enabled=1 AND gv.coverage_pending=0 AND gv.fts_bulk_build=0 AND (gv.platform!='windows' OR gv.scope_authorization_state='authorized') AND ge.is_stale=0".to_string()];
        if let Some(name) = &f.name {
            let alternatives = canonical::forms(&name.to_lowercase())
                .into_iter()
                .map(|key| {
                    format!(
                        "instr(ge.name_normalized,{})>0",
                        bind(key.into_owned().into())
                    )
                })
                .collect::<Vec<_>>();
            clauses.push(format!("({})", alternatives.join(" OR ")))
        }
        if let Some(ext) = &f.extension {
            let slots = canonical::forms(&ext.trim_start_matches('.').to_lowercase())
                .into_iter()
                .map(|key| bind(key.into_owned().into()))
                .collect::<Vec<_>>();
            clauses.push(format!("ge.extension IN ({})", slots.join(",")))
        }
        if let Some(kind) = &f.kind {
            clauses.push(format!(
                "ge.is_directory={}",
                bind(i64::from(kind == "directory").into())
            ))
        }
        if let Some(path) = &f.path {
            clauses.push(format!(
                "fylura_location_matches(ge.path,{})",
                bind(location_key(path).into())
            ))
        }
        if let Some(source) = &f.source_id {
            clauses.push(format!("ge.volume_id={}", bind(source.clone().into())))
        }
        // Direct MFT and legacy USN rows can have stale lengths and change
        // timestamps. Let the verified handle decide their range membership.
        let mut ranges = Vec::new();
        if f.min_size.is_some() || f.max_size.is_some() {
            clauses.push("ge.is_directory=0".into());
        }
        for (key, bound) in [
            ("size>=", f.min_size),
            ("size<=", f.max_size),
            ("modified_at_fs>=", f.modified_from),
            ("modified_at_fs<=", f.modified_to),
            ("created_at_fs>=", f.created_from),
            ("created_at_fs<=", f.created_to),
        ] {
            if let Some(v) = bound {
                ranges.push(format!("ge.{key}{}", bind(v.into())))
            }
        }
        if !ranges.is_empty() {
            clauses.push(format!(
                "(ge.source_provider={} OR ({}))",
                bind(PROVIDER_WINDOWS_MFT_USN.to_owned().into()),
                ranges.join(" AND ")
            ));
        }
        let mut from = "global_entries ge CROSS JOIN global_volumes gv";
        let mut rank = "0.0";
        if self.ranked() {
            let forms = canonical::forms(&q);
            let prefixes: Vec<_> = forms
                .iter()
                .map(|key| bind(format!("{}*", search::escape_glob(key)).into()))
                .collect();
            let exact: Vec<_> = forms
                .iter()
                .map(|key| bind(key.to_string().into()))
                .collect();
            let prefix = |column: &str| {
                let parts = prefixes
                    .iter()
                    .map(|slot| format!("ge.{column} GLOB {slot}"))
                    .collect::<Vec<_>>();
                format!("({})", parts.join(" OR "))
            };
            let name_prefix = prefix("name_normalized");
            let names = exact.join(",");
            if pos.tier == 0 {
                clauses.push(format!("ge.name_normalized IN ({names}) AND {name_prefix}"))
            } else if pos.tier == 1 {
                clauses.push(format!(
                    "{name_prefix} AND ge.name_normalized NOT IN ({names})"
                ))
            } else {
                clauses.push(format!(
                    "NOT {name_prefix} AND ge.name_normalized NOT IN ({names})"
                ));
                let composed = canonical::nfc(&q);
                let strip_dot = search::extension_key(&composed).len() < composed.len();
                let extensions = forms
                    .iter()
                    .map(|key| {
                        let key = if strip_dot { &key[1..] } else { key.as_ref() };
                        bind(key.to_string().into())
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                if pos.tier == 2 {
                    clauses.push(format!("ge.extension IN ({extensions})"))
                } else if pos.tier == 3 {
                    clauses.push(format!(
                        "{} AND ge.extension NOT IN ({extensions})",
                        prefix("extension")
                    ))
                } else {
                    clauses.push(format!(
                        "NOT {} AND ge.extension NOT IN ({extensions})",
                        prefix("extension")
                    ));
                    if matches!(range, Range::Window(_)) {
                        let infix = exact
                            .iter()
                            .map(|key| format!("instr(ge.name_normalized,{key})>0"))
                            .collect::<Vec<_>>();
                        clauses.push(format!("({})", infix.join(" OR ")));
                    } else {
                        from="global_entries_fts CROSS JOIN global_entries ge CROSS JOIN global_volumes gv";
                        let phrase = search::fts_phrase(self.query);
                        clauses.push(format!(
                            "global_entries_fts MATCH {} AND ge.rowid=global_entries_fts.rowid",
                            bind(phrase.into())
                        ));
                        if pos.bm25 {
                            rank = "bm25(global_entries_fts,8.0,2.0,1.0)"
                        }
                    }
                }
            }
        }
        if let Range::Window(keys) = range {
            // Use primary-key probes, never a recency scan with an infix
            // predicate before LIMIT.
            from = "global_entries ge NOT INDEXED CROSS JOIN global_volumes gv";
            let slots: Vec<_> = keys
                .iter()
                .filter_map(|key| key.rowid)
                .map(|rowid| bind(rowid.into()))
                .collect();
            if slots.is_empty() {
                return Ok(Vec::new());
            }
            clauses.push(format!("ge.rowid IN ({})", slots.join(",")));
        } else if let Some((modified, id, last_rank)) = &pos.after {
            match range {
                Range::Window(_) => unreachable!(),
                Range::Tied => {
                    let id = bind(id.clone().into());
                    let t = bind((*modified).into());
                    clauses.push(format!("ge.modified_at_fs IS {t} AND ge.id>{id}"));
                }
                Range::Older => {
                    clauses.push(format!("ge.modified_at_fs<{}", bind((*modified).into())))
                }
                Range::Unknown => clauses.push("ge.modified_at_fs IS NULL".to_owned()),
                Range::Ranked => {
                    let id = bind(id.clone().into());
                    let seek = if let Some(t) = modified {
                        let t = bind((*t).into());
                        format!("(ge.modified_at_fs<{t} OR ge.modified_at_fs IS NULL OR (ge.modified_at_fs={t} AND ge.id>{id}))")
                    } else {
                        format!("(ge.modified_at_fs IS NULL AND ge.id>{id})")
                    };
                    let score = bind((*last_rank).into());
                    clauses.push(format!("({rank}>{score} OR ({rank}={score} AND {seek}))"));
                }
            }
        }
        if matches!(range, Range::Window(_)) && !matches!(self.matcher, Matcher::Literal) {
            // Apply source and metadata predicates first, then match only the
            // names in this bounded window. Do not hydrate full paths or run
            // the managed-scope subquery for every rejected name. All reads
            // use this same transaction, with live admission still to follow.
            let sql = format!(
                "SELECT ge.rowid,ge.name FROM {from} WHERE {}",
                clauses.join(" AND ")
            );
            let mut stmt = conn.prepare_cached(&sql)?;
            let mut rows = stmt.query(params_from_iter(&args))?;
            let mut hits = Vec::new();
            while let Some(row) = rows.next()? {
                if self.matcher.matches(row.get_ref(1)?.as_str()?) {
                    hits.push(row.get::<_, i64>(0)?);
                }
            }
            if hits.is_empty() {
                return Ok(Vec::new());
            }
            // Keep the original predicates in the hydration query too.
            let slots = hits
                .into_iter()
                .map(|id| slot(&mut args, id.into()))
                .collect::<Vec<_>>();
            clauses.push(format!("ge.rowid IN ({})", slots.join(",")));
        }
        let limit = slot(&mut args, (count as i64).into());
        let order = if matches!(range, Range::Tied | Range::Unknown) {
            "ge.id"
        } else if rank == "0.0" {
            "ge.modified_at_fs DESC,ge.id"
        } else {
            "candidate_rank,ge.modified_at_fs DESC,ge.id"
        };
        let sql = search::key_only_candidate_sql(
            from,
            &clauses.join(" AND "),
            order,
            rank,
            "candidates.candidate_rank,candidates.modified_at_fs DESC,candidates.entry_id",
            &limit,
        );
        let mut stmt = conn.prepare_cached(&sql)?;
        let mapped = stmt.query_map(params_from_iter(args), search::map_global_search_result)?;
        mapped.collect()
    }

    fn matches_metadata(&self, row: &GlobalSearchResult) -> bool {
        let f = self.filters;
        if f.min_size.is_some() || f.max_size.is_some() {
            if row.is_directory || row.size < 0 {
                return false;
            }
            // Zero is also a sentinel for missing legacy metadata. On Windows
            // the MFT admission check has already established the exact size.
            if row.size == 0
                && !(cfg!(windows) && row.source_provider == PROVIDER_WINDOWS_MFT_USN)
                && !std::fs::symlink_metadata(&row.path).is_ok_and(|m| m.is_file() && m.len() == 0)
            {
                return false;
            }
        }
        [
            (Some(row.size), f.min_size, f.max_size),
            (row.created_at_fs, f.created_from, f.created_to),
            (row.modified_at_fs, f.modified_from, f.modified_to),
        ]
        .into_iter()
        .all(|(value, min, max)| {
            min.is_none_or(|lo| value.is_some_and(|v| v >= lo))
                && max.is_none_or(|hi| value.is_some_and(|v| v <= hi))
        })
    }

    fn window(
        &self,
        conn: &Connection,
        pos: &Position,
        count: usize,
    ) -> rusqlite::Result<(Vec<Candidate>, bool)> {
        let (keys, done) = window::next(conn, pos.seek(), count)?;
        let mut hits = self
            .range(conn, pos, count, Range::Window(&keys))?
            .into_iter()
            .peekable();
        let mut candidates = Vec::with_capacity(keys.len());
        for key in keys {
            if let Some(row) = hits.next_if(|r| r.id == key.id && r.modified_at_fs == key.time) {
                candidates.push(Candidate::Stored(row));
            } else {
                candidates.push(Candidate::Examined(key));
            }
        }
        debug_assert!(hits.next().is_none());
        Ok((candidates, done))
    }

    fn overlay_match(&self, row: &GlobalSearchResult, q: &str, tier: u8) -> bool {
        let f = self.filters;
        let name = canonical::key(&row.name);
        let ext = canonical::key(&row.extension);
        if f.source_id.as_ref().is_some_and(|id| *id != row.volume_id)
            || f.kind
                .as_ref()
                .is_some_and(|k| (k == "directory") != row.is_directory)
            || f.name
                .as_ref()
                .is_some_and(|n| !name.contains(&canonical::key(n)))
            || f.extension
                .as_ref()
                .is_some_and(|e| canonical::key(e.trim_start_matches('.')) != ext)
        {
            return false;
        }
        if !self.ranked() {
            return true;
        }
        let actual = if let Some(tier) = fast_tier(&name, &ext, q) {
            tier
        } else if search::short_literal(self.query) {
            return tier == 4 && name.contains(q);
        } else if name.contains(q) || ext.contains(q) {
            fuzzy_tier(&name, &ext, q)
        } else if row
            .path
            .to_lowercase()
            .replace('\\', "/")
            .contains(&q.replace('\\', "/"))
        {
            6
        } else {
            return false;
        };
        actual == tier
    }

    #[cfg(test)]
    pub fn read(
        &self,
        conn: &Connection,
        pos: &mut Position,
        limit: usize,
        admit: impl FnMut(&mut GlobalSearchResult) -> bool,
        cancelled: impl Fn() -> bool,
    ) -> Result<(Vec<GlobalSearchResult>, bool), String> {
        self.read_combined(conn, pos, limit, admit, cancelled, None)
    }

    pub fn read_combined(
        &self,
        conn: &Connection,
        pos: &mut Position,
        limit: usize,
        admit: impl FnMut(&mut GlobalSearchResult) -> bool,
        cancelled: impl Fn() -> bool,
        overlay: Option<&dyn Overlay>,
    ) -> Result<(Vec<GlobalSearchResult>, bool), String> {
        if pos.prefix.changed {
            self.revalidate_prefix(conn, pos, &cancelled, overlay)?;
        }
        self.scan(conn, pos, Bound::Page(limit), admit, cancelled, overlay)
    }

    fn scan(
        &self,
        conn: &Connection,
        pos: &mut Position,
        bound: Bound<'_>,
        mut admit: impl FnMut(&mut GlobalSearchResult) -> bool,
        cancelled: impl Fn() -> bool,
        overlay: Option<&dyn Overlay>,
    ) -> Result<(Vec<GlobalSearchResult>, bool), String> {
        let limit = match bound {
            Bound::Page(limit) => limit,
            Bound::Verify(_) => 0,
        };
        let mut results = Vec::with_capacity(limit);
        let mut budget = SCAN_BUDGET;
        let start = Instant::now();
        let short = self.ranked() && search::short_literal(self.query);
        let last = if !self.ranked() {
            0
        } else if short || pos.bm25 {
            4
        } else {
            6
        };
        let normalized = canonical::key(self.query);
        // path_normalized is a platform identity key, not a Unicode search
        // key. Filter before SQL LIMIT without retaining user input on the pool.
        let location = self.filters.path.as_deref().map(location_key);
        if location.is_some() {
            conn.create_scalar_function(
                "fylura_location_matches",
                2,
                FunctionFlags::SQLITE_UTF8
                    | FunctionFlags::SQLITE_DETERMINISTIC
                    | FunctionFlags::SQLITE_DIRECTONLY,
                |ctx| {
                    Ok(location_matches(
                        ctx.get_raw(0).as_str()?,
                        ctx.get_raw(1).as_str()?,
                    ))
                },
            )
            .map_err(|_| "global_search_page_failed")?;
        }
        let mut searchable = None;
        while pos.tier <= last {
            if cancelled() {
                return Err("global_search_superseded".into());
            }
            if bound.reached(pos, None) {
                return Ok((results, false));
            }
            let mut size = budget.min((limit + 1).max(128));
            let infix = short && pos.tier == 4;
            let name_filter = !matches!(self.matcher, Matcher::Literal);
            let mut stream = if infix || name_filter {
                if searchable.is_none() {
                    searchable = Some(
                        search::has_searchable_fts_source(conn)
                            .map_err(|_| "global_search_page_failed")?,
                    );
                }
                if searchable == Some(true) {
                    let (rows, done) = self
                        .window(conn, pos, size)
                        .map_err(|_| "global_search_page_failed")?;
                    if !done {
                        // A timestamp boundary can shorten the key window.
                        // Do not step past it while merging transient rows.
                        size = rows.len();
                    }
                    rows
                } else {
                    Vec::new()
                }
            } else {
                self.batch(conn, pos, size)
                    .map_err(|_| "global_search_page_failed")?
                    .into_iter()
                    .map(Candidate::Stored)
                    .collect()
            };
            if let Some(source) = overlay.filter(|_| !pos.overlay_exhausted) {
                let extra = source.next_rows(
                    (self.ranked() && !infix).then_some((&normalized, pos.tier)),
                    pos.seek(),
                    size,
                    &cancelled,
                )?;
                pos.overlay_exhausted = extra.is_empty();
                stream.extend(extra.into_iter().map(Candidate::Transient));
                stream.sort_unstable_by(|a, b| a.order().cmp(&b.order()));
                stream.dedup_by(|a, b| a.order().0 == b.order().0 && a.order().1 == b.order().1);
                stream.truncate(size);
            }
            let exhausted = stream.len() < size;
            for candidate in stream {
                if cancelled() {
                    return Err("global_search_superseded".into());
                }
                if bound.reached(pos, Some(&candidate)) {
                    return Ok((results, false));
                }
                let (mut row, in_memory) = match candidate {
                    Candidate::Stored(row) => (row, false),
                    Candidate::Transient(row) => (row, true),
                    Candidate::Examined(key) => {
                        pos.after = Some((key.time, key.id, 0.0));
                        budget -= 1;
                        if budget == 0 || start.elapsed() > Duration::from_millis(500) {
                            return Ok((results, true));
                        }
                        continue;
                    }
                };
                let matches = if in_memory {
                    location.as_deref().is_none_or(|p| location_matches(&row.path, p))
                        && self.overlay_match(&row, &normalized, pos.tier)
                        && self.matcher.matches(&row.name)
                        && !conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM global_entries ge JOIN global_volumes gv ON gv.id=ge.volume_id WHERE ge.id=?1 AND ge.is_stale=0 AND gv.fts_bulk_build=0)")
                            .and_then(|mut stmt| stmt.query_row([&row.id], |r| r.get::<_,bool>(0)))
                            .map_err(|_|"global_search_page_failed")?
                } else if name_filter {
                    // Already matched before hydration in range().
                    true
                } else if pos.tier >= 4 && !pos.bm25 && !infix {
                    fuzzy_tier(
                        &canonical::key(&row.name),
                        &canonical::key(&row.extension),
                        &normalized,
                    ) == pos.tier
                } else {
                    self.matcher.matches(&row.name)
                };
                // The seek tuple belongs to the SQLite snapshot. Live
                // admission can replace every displayed filesystem timestamp.
                let indexed_time = row.modified_at_fs;
                let accepted = matches
                    && matches!(bound, Bound::Page(_))
                    && if admit(&mut row) {
                        self.matches_metadata(&row)
                    } else {
                        pos.filtered = true;
                        false
                    };
                if accepted && results.len() == limit {
                    return Ok((results, true));
                }
                if matches {
                    pos.prefix.include(&row);
                }
                pos.after = Some((indexed_time, row.id.clone(), row.rank));
                if accepted {
                    results.push(row);
                }
                budget -= 1;
                if budget == 0 || start.elapsed() > Duration::from_millis(500) {
                    return Ok((results, true));
                }
            }
            if exhausted {
                pos.overlay_exhausted = false;
                pos.tier += 1;
                pos.after = None;
            }
        }
        Ok((results, false))
    }
}

#[cfg(test)]
#[path = "tests/search_pages.rs"]
mod tests;
