//! Bounded rename replay in the desktop process. The service sends only the
//! two opaque, previously admitted IDs. Re-open descendants under the user's
//! token and reject ambiguous identities, policy changes, and large subtrees.
use crate::db::{Database, DbError};
use crate::global_index::models::{normalize_path, unix_now, GlobalEntry, GlobalEntryInput};
use crate::global_index::repository::global_entry_input_from_row;
use std::path::Path;

const MAX_CHILDREN: usize = 1024;
const MAX_PATH_BYTES: usize = 2 * 1024 * 1024;

pub(crate) struct RenamePlan {
    pub(crate) entries: Vec<GlobalEntryInput>,
    pub(crate) ancestors_only: bool,
}

pub(crate) fn prepare(
    db: &Database,
    volume: &str,
    old_id: &str,
    new_id: &str,
) -> Result<Option<RenamePlan>, DbError> {
    let (Some(old), Some(new)) = (db.get_global_entry(old_id)?, db.get_global_entry(new_id)?)
    else {
        return Ok(None);
    };
    if !same_directory(volume, &old, &new)
        || super::service::visibility::readable_size(&new.path, volume, &new.platform_file_id, true)
            .is_none()
    {
        return Ok(None);
    }
    let mut rows = Vec::new();
    {
        let conn = db.conn()?;
        let policy = crate::global_index::coverage::load_policy(&conn)?;
        if policy.mode == crate::global_index::coverage::CoverageMode::Custom {
            return Ok(None);
        }
        // A stale flag alone is ambiguous: it can also mean deleted,
        // unseen or withdrawn. Only retain explicitly classified ancestors.
        let scope = if old.is_stale {
            "minimal_ancestor"
        } else {
            "include"
        };
        let matched: i64 = conn.query_row(
            "SELECT count(*) FROM global_entries WHERE id IN (?1,?2)
               AND volume_id=?3 AND scope_decision=?4 AND is_stale=?5",
            rusqlite::params![old_id, new_id, volume, scope, old.is_stale],
            |row| row.get(0),
        )?;
        if matched != 2 {
            return Ok(None);
        }
        // A literal range on the indexed normalized path. The next byte after
        // slash is '0', so names with SQL wildcards are never patterns.
        let root = normalize_path(&old.path);
        let mut q = conn.prepare_cached(
            "SELECT volume_id, platform_file_id, parent_platform_file_id, name, path,
                    extension, is_directory, size, created_at_fs, modified_at_fs,
                    file_attributes, is_hidden, is_system, source_provider, last_seen_at,
                    scope_decision
             FROM global_entries INDEXED BY idx_global_entries_path_normalized
             WHERE volume_id=?1 AND path_normalized >= ?2 AND path_normalized < ?3
               AND (is_stale=0 OR scope_decision='minimal_ancestor') LIMIT ?4",
        )?;
        let mut cursor = q.query(rusqlite::params![
            volume,
            format!("{root}/"),
            format!("{root}0"),
            (MAX_CHILDREN + 1) as i64
        ])?;
        let mut path_bytes = 0;
        while let Some(row) = cursor.next()? {
            if rows.len() == MAX_CHILDREN || row.get::<_, String>(15)? != scope {
                return Ok(None);
            }
            let mut entry = global_entry_input_from_row(row)?;
            if (old.is_stale && !entry.is_directory) || !remap(&mut entry, &old, &new) {
                return Ok(None);
            }
            path_bytes += entry.path.len();
            if path_bytes > MAX_PATH_BYTES
                || super::fallback::is_database_artifact(Path::new(&entry.path), db.path())
            {
                return Ok(None);
            }
            rows.push(entry);
        }
    }
    // No SQLite reader is held during filesystem access.
    if !rows.iter_mut().all(super::service::visibility::readable) {
        return Ok(None);
    }
    Ok(Some(RenamePlan {
        entries: rows,
        ancestors_only: old.is_stale,
    }))
}

fn same_directory(volume: &str, old: &GlobalEntry, new: &GlobalEntry) -> bool {
    old.volume_id == volume
        && new.volume_id == volume
        && old.id != new.id
        && old.is_directory
        && new.is_directory
        && old.is_stale == new.is_stale
        && !old.platform_file_id.is_empty()
        && old.platform_file_id == new.platform_file_id
        && old.parent_platform_file_id == new.parent_platform_file_id
        && old.file_attributes & 0x400 == 0
        && new.file_attributes & 0x400 == 0
        && Path::new(&old.path).parent() == Path::new(&new.path).parent()
        && old.path != new.path
}

fn remap(entry: &mut GlobalEntryInput, old: &GlobalEntry, new: &GlobalEntry) -> bool {
    let Ok(relative) = Path::new(&entry.path).strip_prefix(&old.path) else {
        return false;
    };
    if entry.platform_file_id.is_empty()
        || entry.platform_file_id.starts_with("path:")
        || relative.as_os_str().is_empty()
        || entry.file_attributes & 0x400 != 0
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
mod tests {
    use super::*;
    #[test]
    fn literal_subtree_repair_keeps_child_identity_and_rejects_siblings_or_another_volume() {
        let mut old = super::super::service::p1_tests::owned_entry();
        old.path = r"Z:\Archive[1]%".into();
        old.is_directory = true;
        let mut new = old.clone();
        new.id = "new".into();
        new.path = r"Z:\资料".into();
        assert!(same_directory("v", &old, &new));
        assert!(!same_directory("other", &old, &new));
        let mut child = GlobalEntryInput::from_path(
            "v",
            Path::new(r"Z:\Archive[1]%\sub\a.txt"),
            "windows_mft_usn",
        );
        child.platform_file_id = "00112233".into();
        let id = child.entry_id();
        assert!(remap(&mut child, &old, &new));
        assert_eq!(child.path, r"Z:\资料\sub\a.txt");
        assert_eq!(child.entry_id(), id);
        for path in [r"Z:\Archive[1]%X\other", r"Z:\Archive[1]%\..\escape"] {
            child.path = path.into();
            assert!(!remap(&mut child, &old, &new));
        }
        new.is_stale = true;
        assert!(!same_directory("v", &old, &new));
    }
}
