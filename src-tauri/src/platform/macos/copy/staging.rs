//! Keep the exclusive staging descriptor until ownership has been handed
//! to a verified copy proof, including on failure during metadata or sync.
use super::*;

struct StagedFile<'a> {
    parent: RawFd,
    name: &'a OsStr,
    file: File,
    created: MacPhysicalIdentity,
}

impl<'a> StagedFile<'a> {
    fn new(parent: RawFd, name: &'a OsStr, file: File) -> Result<Self, AtomicMoveError> {
        let created = descriptor_identity(&file)?;
        if created.file_type != libc::S_IFREG as u32 || created.nlink != 1 {
            return Err(AtomicMoveError::StagingCleanupPending(
                "unverified_staging_file".into(),
            ));
        }
        Ok(Self {
            parent,
            name,
            file,
            created,
        })
    }

    // All fallible work after creation runs in the callback. The descriptor
    // is still live when we bind the final proof or clean a partial write.
    fn finish(
        self,
        sync: impl FnOnce(&File) -> io::Result<()>,
        write: impl FnOnce(&File) -> Result<Option<identity::ExpectedFileIdentity>, AtomicMoveError>,
    ) -> Result<CopyProof, AtomicMoveError> {
        let result = write(&self.file).and_then(|proof| {
            sync(&self.file)?;
            Ok(proof)
        });
        let staging_physical = descriptor_identity(&self.file)?;
        if !self.created.matches(staging_physical)
            || staging_physical.nlink != 1
            || !MacPhysicalIdentity::from_at(self.parent, self.name)
                .is_ok_and(|entry| staging_physical.matches_strict(entry))
        {
            return Err(AtomicMoveError::StagingCleanupPending(
                "staging_identity_changed".into(),
            ));
        }
        match result {
            Ok(Some(identity)) => Ok(CopyProof::Streamed {
                identity,
                staging_physical,
            }),
            Ok(None) => Ok(CopyProof::NativeClone { staging_physical }),
            Err(error) => Err(cleanup_staging_after_error(
                self.parent,
                self.name,
                staging_physical,
                error,
            )),
        }
    }
}

fn descriptor_identity(file: &File) -> Result<MacPhysicalIdentity, AtomicMoveError> {
    MacPhysicalIdentity::from_fd(file).map_err(|error| {
        AtomicMoveError::StagingCleanupPending(format!("staging_identity_unavailable: {error}"))
    })
}

pub(super) fn stage_regular_file(
    source: &File,
    parent_fd: RawFd,
    name: &OsStr,
    cancel: Option<&AtomicBool>,
    expected: Option<&identity::ExpectedFileIdentity>,
    context: &mut DirectoryCopyProgress<'_, '_, '_>,
) -> Result<CopyProof, AtomicMoveError> {
    let policy = copy_verification_policy(ClaimedEntryKind::File, expected);
    let cloned = if matches!(policy, CopyVerificationPolicy::PhysicalClone)
        && !crate::file_ops::transfer_control::streaming_required(cancel)
    {
        match clone_file_if_possible(source, parent_fd, name) {
            Ok(()) => true,
            Err(_) if staging_entry_is_absent(parent_fd, name)? => false,
            Err(error) => {
                return Err(AtomicMoveError::StagingCleanupPending(format!(
                    "staging_clone_unverified: {error}"
                )))
            }
        }
    } else {
        false
    };
    let file = if cloned {
        open_file_at(parent_fd, name).map_err(|error| {
            AtomicMoveError::StagingCleanupPending(format!("staging_clone_unavailable: {error}"))
        })?
    } else {
        create_staging_file(parent_fd, name)?
    };
    StagedFile::new(parent_fd, name, file)?.finish(File::sync_all, |destination| {
        let size = source.metadata()?.len();
        if let Some(progress) = context.progress.as_deref_mut() {
            progress.reset(
                if cloned { "cloning" } else { "copying" },
                Some(1),
                Some(size),
                context.observer,
            )?;
        }
        let result = if cloned {
            copy_metadata_with_native_api(source, destination)?;
            verify_clone_metadata(source, destination)?;
            if let Some(progress) = context.progress.as_deref_mut() {
                progress.record_bytes(context.root_path, size, context.observer)?;
            }
            None
        } else {
            let actual = if let Some(progress) = context.progress.as_deref_mut() {
                copy_file_contents_and_hash_with_progress(
                    source,
                    destination,
                    cancel,
                    context.root_path,
                    progress,
                    context.observer,
                )?
            } else {
                copy_file_contents_and_hash(source, destination, cancel)?
            };
            if expected.is_some_and(|value| !identity::content_identity_matches(value, &actual)) {
                return Err(AtomicMoveError::SourceChanged);
            }
            Some(actual)
        };
        if let Some(progress) = context.progress.as_deref_mut() {
            progress.record_item(context.root_path, context.observer)?;
            progress.finish(context.observer)?;
        }
        if is_cancelled(cancel) {
            return Err(AtomicMoveError::Cancelled);
        }
        Ok(result)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_write_metadata_and_sync_failures_clean_only_the_owned_file() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(".tmp-tests")
            .join(format!("mac-stage-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let parent = File::open(&root).unwrap();
        let fd = parent.as_raw_fd();
        let name = OsStr::new(".fylura-stage-failure");
        let path = root.join(name);
        let create = || StagedFile::new(fd, name, create_staging_file(fd, name).unwrap()).unwrap();
        let disk_full = create().finish(File::sync_all, |mut output| {
            output.write_all(b"partial")?;
            Err(io::Error::from_raw_os_error(libc::ENOSPC).into())
        });
        assert!(
            matches!(disk_full, Err(AtomicMoveError::Io(error)) if error.raw_os_error() == Some(libc::ENOSPC))
        );
        assert!(!path.exists());
        let metadata = create().finish(File::sync_all, |_| {
            Err(AtomicMoveError::MetadataPreservationUnsupported("failed"))
        });
        assert!(matches!(
            metadata,
            Err(AtomicMoveError::MetadataPreservationUnsupported(_))
        ));
        assert!(!path.exists());
        let sync_error = create().finish(
            |_| Err(io::Error::from_raw_os_error(libc::EIO)),
            |mut output| {
                output.write_all(b"complete")?;
                Ok(None)
            },
        );
        assert!(
            matches!(sync_error, Err(AtomicMoveError::Io(error)) if error.raw_os_error() == Some(libc::EIO))
        );
        assert!(!path.exists());
        let rebound = create().finish(File::sync_all, |mut output| {
            output.write_all(b"partial")?;
            fs::rename(&path, root.join("moved"))?;
            fs::write(&path, b"another file")?;
            Err(AtomicMoveError::Cancelled)
        });
        assert!(matches!(
            rebound,
            Err(AtomicMoveError::StagingCleanupPending(_))
        ));
        assert_eq!(fs::read(path).unwrap(), b"another file");
        assert_eq!(fs::read(root.join("moved")).unwrap(), b"partial");
        fs::remove_dir_all(root).unwrap();
    }
}
