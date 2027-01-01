//! Bind every dispatch and publication to the existing scope → directory row.
//! Resolving today's path cannot supply a missing original grant.
use super::{normalize_path, Connection, DbError, OptionalExtension};
use crate::global_index::models;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ManagedRoot {
    entry_id: String,
    path: String,
    volume: String,
    file: String,
    provider: String,
}

impl ManagedRoot {
    pub(super) fn load(conn: &Connection, id: &str) -> Result<Option<Self>, DbError> {
        Ok(conn.query_row(
            "SELECT root.id, scope.path, root.volume_id, root.platform_file_id, root.source_provider
             FROM managed_scopes scope
             JOIN global_entries root ON root.id=scope.global_entry_id
             JOIN global_volumes volume ON root.volume_id=volume.id
             WHERE scope.id=?1 AND scope.enabled=1 AND root.path_normalized=scope.path
               AND root.is_directory=1 AND root.is_stale=0 AND volume.enabled=1
               AND root.scope_decision IN ('include','undetermined')
               AND volume.coverage_pending=0
               AND (volume.platform != 'windows' OR volume.scope_authorization_state='authorized')",
            [id],
            |r| Ok(Self {entry_id:r.get(0)?,path:r.get(1)?,volume:r.get(2)?,file:r.get(3)?,provider:r.get(4)?})
        ).optional()?)
    }

    pub(super) fn live_for(&self, file_path: &str) -> bool {
        if self.file.is_empty() || self.file.starts_with("path:") {
            return false;
        }
        // Resolve the actual ancestor spelling, never open the folded comparison key.
        let Some(path) = Path::new(file_path)
            .ancestors()
            .skip(1)
            .filter_map(Path::to_str)
            .find(|p| normalize_path(p) == self.path)
        else {
            return false;
        };
        #[cfg(windows)]
        if self.provider == models::PROVIDER_WINDOWS_MFT_USN {
            return crate::global_index::windows::service::visibility::readable_size(
                path,
                &self.volume,
                &self.file,
                true,
            )
            .is_some();
        }
        #[cfg(windows)]
        let observation = crate::fs_safety::physical::capture_search_observation(Path::new(path));
        #[cfg(not(windows))]
        let observation = crate::fs_safety::physical::capture_library_observation(Path::new(path));
        let Ok((metadata, identity)) = observation else {
            return false;
        };
        if !metadata.is_dir() {
            return false;
        }
        #[cfg(windows)]
        let native = models::fallback_file_id(&identity);
        #[cfg(not(windows))]
        let native = {
            let _ = identity;
            models::live_native_file_id(path, &metadata)
        };
        native.as_deref() == Some(self.file.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changed_scope_directory_rejects_same_path_even_with_original_file() {
        let temp = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(".tmp-tests")
            .join(format!("managed-root-{}", uuid::Uuid::new_v4()));
        let path = temp.join("scope");
        std::fs::create_dir_all(&path).unwrap();
        let child = path.join("file");
        std::fs::write(&child, b"fixture").unwrap();
        let name = path.to_str().unwrap();
        let root = ManagedRoot {
            entry_id: "id".into(),
            path: normalize_path(name),
            volume: "fixture".into(),
            file: models::live_native_file_id(name, &path.metadata().unwrap()).unwrap(),
            provider: "recursive".into(),
        };
        assert!(root.live_for(child.to_str().unwrap()));
        let retired = temp.join("old");
        std::fs::rename(&path, &retired).unwrap();
        std::fs::create_dir(&path).unwrap();
        std::fs::rename(retired.join("file"), &child).unwrap();
        assert!(!root.live_for(child.to_str().unwrap()));
        std::fs::remove_file(&child).unwrap();
        for dir in [path, retired, temp] {
            std::fs::remove_dir(dir).unwrap();
        }
    }
}
