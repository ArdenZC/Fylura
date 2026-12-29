//! A generated image has no source metadata to copy or source object to retire.
//! Keep the staged descriptor open across the exclusive namespace commit.
use super::{
    capture_staging_physical, cleanup_staging_after_error, create_staging_file, is_cancelled,
    rename_noreplace, STAGING_PREFIX,
};
use crate::{
    fs_safety::{identity, image_copy::write_verified_png, AtomicMoveError, VerifiedDirectory},
    platform::macos::{
        identity::MacPhysicalIdentity,
        mutation,
        strategy::{self, MacCoordinatedOperation},
    },
};
use std::{ffi::OsStr, path::Path, sync::atomic::AtomicBool};

pub(crate) fn publish_image_copy(
    source: &Path,
    parent: &VerifiedDirectory,
    name: &OsStr,
    png: &[u8],
    cancel: Option<&AtomicBool>,
    source_current: impl FnOnce() -> bool,
) -> Result<(), AtomicMoveError> {
    let target = parent.path().join(name);
    let mut committed = false;
    let result = strategy::with_mutation_strategy(
        source,
        &target,
        cancel,
        MacCoordinatedOperation::Copy,
        |actual_source, actual_target| {
            // This create_file plan authorizes only the original preview and one sibling.
            if actual_source != source || actual_target != target {
                return Err(AtomicMoveError::MacMutationNotSupported(
                    strategy::MAC_PROVIDER_URL_CHANGED,
                ));
            }
            mutation::ensure_path_eligible(source, parent.path())
                .map_err(AtomicMoveError::MacMutationNotSupported)?;
            parent
                .ensure_unchanged()
                .map_err(|_| AtomicMoveError::TargetParentIdentityChanged)?;
            if is_cancelled(cancel) {
                return Err(AtomicMoveError::Cancelled);
            }
            let fd = parent.raw_fd();
            let stage = format!("{STAGING_PREFIX}{}", uuid::Uuid::new_v4());
            let stage = OsStr::new(&stage);
            let mut file = create_staging_file(fd, stage)?;
            let written = write_verified_png(&mut file, &parent.path().join(stage), png, cancel);
            // Even a partial write can only be cleaned up using our retained descriptor.
            let physical = MacPhysicalIdentity::from_fd(&file).map_err(|error| {
                AtomicMoveError::StagingCleanupPending(format!(
                    "staging_identity_unavailable: {error}"
                ))
            })?;
            let verified = written
                .and_then(|verified| {
                    if !source_current() {
                        return Err(AtomicMoveError::SourceChanged);
                    }
                    parent
                        .ensure_unchanged()
                        .map_err(|_| AtomicMoveError::TargetParentIdentityChanged)?;
                    if physical.nlink != 1
                        || !physical.matches_strict(capture_staging_physical(fd, stage)?)
                    {
                        return Err(AtomicMoveError::StagingIdentityChanged);
                    }
                    if is_cancelled(cancel) {
                        return Err(AtomicMoveError::Cancelled);
                    }
                    // A fallback that streams to a visible target would expose a partial PNG.
                    rename_noreplace(fd, stage, fd, name)?;
                    Ok(verified)
                })
                .map_err(|error| cleanup_staging_after_error(fd, stage, physical, error))?;
            committed = true;
            parent
                .sync()
                .map_err(|_| AtomicMoveError::TargetCommittedDurabilityUnknown)?;
            let actual = identity::capture_identity_from_handle(&file, &target, None)
                .map_err(|_| AtomicMoveError::TargetCommittedIdentityMismatch)?;
            if !identity::identity_matches(&verified, &actual)
                || !capture_staging_physical(fd, name)
                    .is_ok_and(|entry| physical.matches_strict(entry))
                || parent.ensure_unchanged().is_err()
            {
                return Err(AtomicMoveError::TargetCommittedIdentityMismatch);
            }
            Ok(())
        },
    );
    // A coordinator error can arrive after the accessor has published the file.
    if committed && matches!(result, Err(AtomicMoveError::MacMutationNotSupported(_))) {
        return Err(AtomicMoveError::TargetCommittedDurabilityUnknown);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn image_copy_never_publishes_or_removes_a_rebound_stage() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(".tmp-tests")
            .join(format!("image-stage-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let parent = VerifiedDirectory::open_existing(&root).unwrap();
        let source = root.join("source.png");
        fs::write(&source, b"original").unwrap();
        let find_stage = || {
            fs::read_dir(&root)
                .unwrap()
                .map(Result::unwrap)
                .find(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with(STAGING_PREFIX)
                })
                .unwrap()
                .path()
        };
        let result = publish_image_copy(
            &source,
            &parent,
            OsStr::new("result.png"),
            b"encoded",
            None,
            || {
                let staged = find_stage();
                fs::rename(&staged, root.join("moved")).unwrap();
                fs::write(staged, b"rebound").unwrap();
                true
            },
        );
        assert!(matches!(
            result,
            Err(AtomicMoveError::StagingCleanupPending(_))
        ));
        assert!(!root.join("result.png").exists());
        assert_eq!(fs::read(find_stage()).unwrap(), b"rebound");
        assert_eq!(fs::read(root.join("moved")).unwrap(), b"encoded");
        assert_eq!(fs::read(&source).unwrap(), b"original");
        fs::remove_dir_all(root).unwrap();
    }
}
