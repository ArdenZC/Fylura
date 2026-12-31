//! Conflict checks shared by transfer preview and confirmation. A directory
//! merge expands into child operations, so its roots have no ordinary move
//! operation to revalidate them.
use super::*;

pub(super) struct MergeDirectories {
    source: PathBuf,
    source_id: DirectoryIdentity,
    target: PathBuf,
    target_id: DirectoryIdentity,
}

impl MergeDirectories {
    pub(super) fn capture(source: &Path, target: &Path) -> Result<Self, String> {
        validate_sync_directories(source, target)?;
        let source_dir = VerifiedDirectory::open_existing(source).map_err(|e| e.to_string())?;
        let target_dir = VerifiedDirectory::open_existing(target).map_err(|e| e.to_string())?;
        if source_dir.identity() == target_dir.identity() {
            return Err("transfer_directory_into_itself".into());
        }
        Ok(Self {
            source: source.into(),
            source_id: source_dir.identity().clone(),
            target: target.into(),
            target_id: target_dir.identity().clone(),
        })
    }

    pub(super) fn revalidate(&self) -> Result<(), String> {
        let current = Self::capture(&self.source, &self.target)?;
        if current.source_id != self.source_id || current.target_id != self.target_id {
            return Err("operation_preview_stale".into());
        }
        Ok(())
    }
}

pub(super) fn replacement_identity(
    source: &Path,
    target: &Path,
) -> Result<crate::fs_safety::ExpectedFileIdentity, String> {
    let identity = crate::fs_safety::capture_namespace_identity_only(target, None)
        .map_err(|error| error.to_string())?;
    crate::fs_safety::atomic_move::ensure_distinct_replacement(source, &identity, None).map_err(
        |error| match error {
            crate::fs_safety::AtomicMoveError::TargetExists => "transfer_target_exists".to_string(),
            other => other.to_string(),
        },
    )?;
    Ok(identity)
}

// Reject overlapping roots in a batch, including merging an outer target
// over another selected source. Component comparisons keep Foo and Foobar
// independent. Skipped tickets have no operations.
#[derive(Default)]
pub(super) struct SelectedPaths(std::collections::BTreeSet<PathBuf>);

impl SelectedPaths {
    pub(super) fn new(
        request: &TransferPreviewRequest,
        sources: &[(String, Option<Source>)],
    ) -> Self {
        if !matches!(
            request.action,
            TransferAction::Copy | TransferAction::Move | TransferAction::Duplicate
        ) {
            return Self::default();
        }
        Self(
            sources
                .iter()
                .filter(|(id, _)| !request.skip.contains(id))
                .filter_map(|(_, source)| source.as_ref())
                .map(|source| PathBuf::from(transfer_target_key(Path::new(&source.ticket.path))))
                .collect(),
        )
    }

    pub(super) fn check_source(&self, source: &Path) -> Result<(), String> {
        if self.0.len() > 1
            && PathBuf::from(transfer_target_key(source))
                .ancestors()
                .skip(1)
                .any(|parent| self.0.contains(parent))
        {
            return Err("transfer_directory_into_itself".into());
        }
        Ok(())
    }

    pub(super) fn check_merge_target(&self, target: &Path) -> Result<(), String> {
        let target = PathBuf::from(transfer_target_key(target));
        if self
            .0
            .range(target.clone()..)
            .next()
            .is_some_and(|source| source.starts_with(&target))
        {
            return Err("transfer_directory_into_itself".into());
        }
        Ok(())
    }
}
