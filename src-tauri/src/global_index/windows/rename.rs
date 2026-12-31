//! Desktop-only replay of one admitted USN directory pair. Keep the old
//! directory and checkpoint until the final page commits. A restart verifies
//! any already-moved rows at the destination before resuming the old range.
use super::service::visibility;
use crate::db::{Database, DbError};
use crate::global_index::coverage::{self, CoverageMode, Decision};
use crate::global_index::models::{
    normalize_path, stable_entry_id, unix_now, GlobalEntry, GlobalEntryInput,
    PROVIDER_WINDOWS_MFT_USN,
};
use crate::global_index::repository::global_entry_input_from_row;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;

const PAGE_ROWS: usize = 512;
const PAGE_PATH_BYTES: usize = 2 * 1024 * 1024;

pub(crate) struct RenamePlan {
    old: GlobalEntry,
    new: GlobalEntry,
    revision: u64,
    checking_destination: bool,
    after: Option<(String, i64)>,
}

pub(crate) struct RenameBatch {
    // Keep the root in every preflight, including an empty directory.
    pub(crate) observations: Vec<GlobalEntryInput>,
    ancestors: Vec<bool>,
    write: bool,
    pub(crate) complete: bool,
}

impl RenamePlan {
    pub(crate) fn start(
        conn: &Connection,
        volume: &str,
        old_id: &str,
        new_id: &str,
    ) -> Result<Option<Self>, DbError> {
        let (Some(old), Some(new)) = (
            Database::get_global_entry_on(conn, old_id)?,
            Database::get_global_entry_on(conn, new_id)?,
        ) else {
            return Ok(None);
        };
        let policy = coverage::load_policy(conn)?;
        if !same_directory(volume, &old, &new)
            || (policy.mode == CoverageMode::Custom && !stable_scope(&policy, volume, &old, &new))
            // Smart Lean may omit individual bytecode files in an otherwise
            // visible __pycache__ directory. A new name could reveal them.
            || (policy.mode != CoverageMode::BroadCoverage
                && old.name.eq_ignore_ascii_case("__pycache__") && old.name != new.name)
        {
            return Ok(None);
        }
        let mount: Option<String> = conn
            .query_row(
                "SELECT mount_path FROM global_volumes WHERE id=?1 AND enabled=1
               AND platform='windows' AND scope_authorization_state='authorized'
               AND provider=?2 AND coverage_pending=0",
                params![volume, PROVIDER_WINDOWS_MFT_USN],
                |row| row.get(0),
            )
            .optional()?;
        let Some(mount) = mount else { return Ok(None) };
        if ![&old, &new].iter().all(|dir| {
            let path = Path::new(&dir.path);
            Path::new(&mount).is_absolute()
                && Path::new(&mount).parent().is_none()
                && coverage::matching_ancestor(path, Path::new(&mount)).is_some()
                && !coverage::reserved_tree(path, Path::new(&mount), true)
        }) {
            return Ok(None);
        }
        // A keyset scan visits only one spelling. Do not strand live descendants
        // from a previous build that used the other Windows namespace.
        for dir in [&old, &new] {
            let alternate = dir
                .path_normalized
                .strip_prefix("//?/")
                .map(str::to_owned)
                .unwrap_or_else(|| format!("//?/{}", dir.path_normalized));
            if conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM global_entries INDEXED BY idx_global_entries_path_normalized
                 WHERE volume_id=?1 AND path_normalized=?2
                 AND (is_stale=0 OR scope_decision='minimal_ancestor'))
                 OR EXISTS(SELECT 1 FROM global_entries INDEXED BY idx_global_entries_path_normalized
                 WHERE volume_id=?1 AND path_normalized>=?3 AND path_normalized<?4
                 AND (is_stale=0 OR scope_decision='minimal_ancestor'))",
                params![volume, alternate, format!("{alternate}/"), format!("{alternate}0")],
                |r| r.get::<_,bool>(0))? {
                return Ok(None);
            }
        }
        // Neither a different live object at either spelling nor a third
        // live link to this directory is a proven old/new pair.
        let ambiguous: bool = conn.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM global_entries WHERE volume_id=?1 AND platform_file_id=?2
                  AND id NOT IN (?3,?4) AND (is_stale=0 OR scope_decision='minimal_ancestor')
             ) OR EXISTS(
                SELECT 1 FROM global_entries INDEXED BY idx_global_entries_path_normalized
                WHERE volume_id=?1 AND path_normalized IN (?5,?6)
                  AND id NOT IN (?3,?4) AND (is_stale=0 OR scope_decision='minimal_ancestor')
             )",
            params![
                volume,
                old.platform_file_id,
                old.id,
                new.id,
                old.path_normalized,
                new.path_normalized
            ],
            |row| row.get(0),
        )?;
        if ambiguous {
            return Ok(None);
        }
        Ok(Some(Self {
            checking_destination: old.path_normalized != new.path_normalized,
            old,
            new,
            revision: policy.revision,
            after: None,
        }))
    }

    pub(crate) fn matches(&self, volume: &str, old: &str, new: &str) -> bool {
        self.old.volume_id == volume && self.old.id == old && self.new.id == new
    }

    pub(crate) fn parents_readable(&self) -> bool {
        let check = |dir: &GlobalEntry| {
            Path::new(&dir.path)
                .parent()
                .and_then(Path::to_str)
                .is_some_and(|path| {
                    visibility::readable_rename_parent(
                        path,
                        &dir.volume_id,
                        &dir.parent_platform_file_id,
                    )
                })
        };
        check(&self.old)
            && (self.old.parent_platform_file_id == self.new.parent_platform_file_id
                || check(&self.new))
    }

    pub(crate) fn next_batch(
        &mut self,
        conn: &Connection,
        db_path: &Path,
    ) -> Result<Option<RenameBatch>, DbError> {
        // A stale flag alone can also mean deleted, unseen or withdrawn.
        let scope = if self.old.is_stale {
            "minimal_ancestor"
        } else {
            "include"
        };
        let matched: i64 = conn.query_row(
            "SELECT count(*) FROM global_entries
             WHERE ((id=?1 AND path=?2) OR (id=?3 AND path=?4))
               AND volume_id=?5 AND platform_file_id=?6 AND scope_decision=?7 AND is_stale=?8",
            params![
                self.old.id,
                self.old.path,
                self.new.id,
                self.new.path,
                self.old.volume_id,
                self.old.platform_file_id,
                scope,
                self.old.is_stale
            ],
            |row| row.get(0),
        )?;
        if matched != 2 || coverage::load_policy(conn)?.revision != self.revision {
            return Ok(None);
        }
        let root = conn.query_row(
            "SELECT volume_id, platform_file_id, parent_platform_file_id, name, path,
                    extension, is_directory, size, created_at_fs, modified_at_fs,
                    file_attributes, is_hidden, is_system, source_provider, last_seen_at
               FROM global_entries WHERE id=?1",
            [&self.new.id],
            global_entry_input_from_row,
        )?;
        let mut batch = RenameBatch {
            observations: vec![root],
            ancestors: vec![self.new.is_stale],
            write: false,
            complete: false,
        };
        // '/' is followed by '0'. No SQL patterns, OFFSET, or volume walk.
        // Use the indexed rowid tie-breaker even for case-only renames, where
        // updating the spelling leaves the normalized key in this range.
        let mut query = conn.prepare_cached(
            "SELECT volume_id, platform_file_id, parent_platform_file_id, name, path,
                    extension, is_directory, size, created_at_fs, modified_at_fs,
                    file_attributes, is_hidden, is_system, source_provider, last_seen_at,
                    scope_decision, is_stale, id, path_normalized, rowid
             FROM global_entries INDEXED BY idx_global_entries_path_normalized
             WHERE volume_id=?1 AND path_normalized >= ?2 AND path_normalized < ?3
               AND (path_normalized > ?2 OR rowid > ?4)
               AND (is_stale=0 OR scope_decision='minimal_ancestor')
             ORDER BY path_normalized, rowid LIMIT ?5",
        )?;
        loop {
            let from = if self.checking_destination {
                &self.new
            } else {
                &self.old
            };
            let (after, row_id) = self
                .after
                .clone()
                .unwrap_or_else(|| (format!("{}/", from.path_normalized), 0));
            let mut cursor = query.query(params![
                from.volume_id,
                after,
                format!("{}0", from.path_normalized),
                row_id,
                (PAGE_ROWS + 1) as i64
            ])?;
            let mut path_bytes = 0;
            batch.write = !self.checking_destination;
            while let Some(row) = cursor.next()? {
                if batch.observations.len() > PAGE_ROWS {
                    return Ok(Some(batch));
                }
                let mut entry = global_entry_input_from_row(row)?;
                let stale = row.get::<_, bool>(16)?;
                let key = row.get::<_, String>(18)?;
                let expected_scope = if stale { "minimal_ancestor" } else { "include" };
                if row.get::<_, String>(15)? != expected_scope
                    || (stale && !entry.is_directory)
                    || (self.old.is_stale && !stale)
                    || entry.entry_id() != row.get::<_, String>(17)?
                    || key != normalize_path(&entry.path)
                    || !remap(&mut entry, from, &self.new)
                    || super::fallback::is_database_artifact(Path::new(&entry.path), db_path)
                {
                    return Ok(None);
                }
                path_bytes += entry.path.len();
                if path_bytes > PAGE_PATH_BYTES {
                    return Ok((batch.observations.len() > 1).then_some(batch));
                }
                self.after = Some((key, row.get(19)?));
                batch.observations.push(entry);
                batch.ancestors.push(stale);
            }
            if !self.checking_destination {
                batch.complete = true;
                return Ok(Some(batch));
            }
            self.checking_destination = false;
            self.after = None;
            if batch.observations.len() > 1 {
                return Ok(Some(batch));
            }
        }
    }

    pub(crate) fn admits(
        &self,
        batch: &RenameBatch,
        decisions: &[Decision],
        revision: u64,
    ) -> bool {
        revision == self.revision
            && decisions.len() == batch.ancestors.len()
            && batch
                .ancestors
                .iter()
                .zip(decisions)
                .all(|(&ancestor, decision)| {
                    matches!(
                        (ancestor, decision),
                        (false, Decision::Include) | (true, Decision::MinimalAncestor(_))
                    )
                })
    }
}

impl RenameBatch {
    pub(crate) fn updates(&self) -> &[GlobalEntryInput] {
        if self.write {
            &self.observations[1..]
        } else {
            &[]
        }
    }

    // The repository counts consumed observations, including denied ones.
    // Confirm actual IDs, paths and visibility before retiring the old root.
    pub(crate) fn published(&self, conn: &Connection) -> Result<bool, DbError> {
        let mut query = conn.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM global_entries WHERE id=?1 AND path=?2
              AND path_normalized=?3 AND is_stale=?4 AND scope_decision=?5)",
        )?;
        for (entry, &ancestor) in self.observations.iter().zip(&self.ancestors) {
            let scope = if ancestor {
                "minimal_ancestor"
            } else {
                "include"
            };
            if !query.query_row(
                params![
                    entry.entry_id(),
                    entry.path,
                    normalize_path(&entry.path),
                    ancestor,
                    scope
                ],
                |row| row.get::<_, bool>(0),
            )? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn ntfs_id(id: &str) -> bool {
    matches!(id.len(), 16 | 32) && id.bytes().all(|c| c.is_ascii_hexdigit())
}

// Moving a rule itself or crossing any rule requires rebuilding omitted
// descendants. Disjoint rules do not invalidate the normal page revalidation.
fn stable_scope(
    policy: &coverage::CoveragePolicy,
    volume: &str,
    old: &GlobalEntry,
    new: &GlobalEntry,
) -> bool {
    let (a, b) = (Path::new(&old.path), Path::new(&new.path));
    policy
        .rules
        .iter()
        .filter(|rule| rule.source_id == volume)
        .all(|rule| {
            let boundary = Path::new(&rule.path);
            visibility::local_drive_path(&rule.path)
                && coverage::matching_ancestor(boundary, a).is_none()
                && coverage::matching_ancestor(boundary, b).is_none()
                && (coverage::matching_ancestor(a, boundary).is_some()
                    == coverage::matching_ancestor(b, boundary).is_some())
        })
}

fn same_directory(volume: &str, old: &GlobalEntry, new: &GlobalEntry) -> bool {
    let valid = |dir: &GlobalEntry| {
        dir.volume_id == volume
            && dir.is_directory
            && dir.source_provider == PROVIDER_WINDOWS_MFT_USN
            && dir.file_attributes & 0x400 == 0
            && ntfs_id(&dir.platform_file_id)
            && ntfs_id(&dir.parent_platform_file_id)
            && dir.platform_file_id != dir.parent_platform_file_id
            && !super::mft::is_ntfs_root_reference(&dir.platform_file_id)
            && visibility::local_drive_path(&dir.path)
            && dir.path_normalized == normalize_path(&dir.path)
            && Path::new(&dir.path).file_name().and_then(|s| s.to_str()) == Some(dir.name.as_str())
            && stable_entry_id(
                volume,
                &dir.platform_file_id,
                &dir.parent_platform_file_id,
                &dir.name,
                &dir.path,
            ) == dir.id
    };
    valid(old)
        && valid(new)
        && old.id != new.id
        && old.path != new.path
        && old.is_stale == new.is_stale
        && old.platform_file_id == new.platform_file_id
        && (old.parent_platform_file_id == new.parent_platform_file_id)
            == matches!((Path::new(&old.path).parent(),Path::new(&new.path).parent()), (Some(a),Some(b)) if coverage::matching_ancestor(a,b)==Some(a))
        && !proper_descendant(&old.path, &new.path)
        && !proper_descendant(&new.path, &old.path)
}

fn proper_descendant(path: &str, base: &str) -> bool {
    let path = Path::new(path);
    coverage::matching_ancestor(path, Path::new(base)).is_some_and(|p| p != path)
}

fn remap(entry: &mut GlobalEntryInput, from: &GlobalEntry, new: &GlobalEntry) -> bool {
    let path = Path::new(&entry.path);
    let Some(ancestor) = coverage::matching_ancestor(path, Path::new(&from.path)) else {
        return false;
    };
    // Normalized SQL ranges also contain Windows case-sensitive siblings.
    // Only these two physical directory spellings are covered by this pair.
    // The second spelling admits an interrupted case-only replay.
    // A direct child also carries this exact directory's native parent ID.
    // Descendants further down have no such proof for an alternate prefix.
    if entry.parent_platform_file_id != new.platform_file_id
        && ancestor != Path::new(&from.path)
        && !(from.path_normalized == new.path_normalized && ancestor == Path::new(&new.path))
    {
        return false;
    }
    let Ok(relative) = path.strip_prefix(ancestor) else {
        return false;
    };
    if entry.source_provider != PROVIDER_WINDOWS_MFT_USN
        || !ntfs_id(&entry.platform_file_id)
        || !ntfs_id(&entry.parent_platform_file_id)
        || !visibility::local_drive_path(&entry.path)
        || entry.platform_file_id == new.platform_file_id
        || entry.file_attributes & 0x400 != 0
        || relative.file_name().and_then(|name| name.to_str()) != Some(entry.name.as_str())
        || (relative.components().count() == 1)
            != (entry.parent_platform_file_id == new.platform_file_id)
        || !relative
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return false;
    }
    let path = Path::new(&new.path).join(relative);
    let Some(path) = path.to_str() else {
        return false;
    };
    entry.path = path.to_owned();
    entry.last_seen_at = unix_now();
    true
}

#[cfg(test)]
#[path = "rename_tests.rs"]
mod tests;
