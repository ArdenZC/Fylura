//! An operation-scoped copy manifest authorizes retirement. Live directory
//! listings can veto it but never add an entry to the deletion set.
use super::*;
use crate::fs_safety::{DirectoryTransferProgress, PhaseObserver};

#[derive(Debug)]
pub(super) struct RetirementEntry {
    name: OsString,
    source: MacPhysicalIdentity,
    staged: MacPhysicalIdentity,
    full_hash: Option<blake3::Hash>,
    children: Vec<Self>,
}

fn file_hash(file: &File, cancel: Option<&AtomicBool>) -> Result<blake3::Hash, AtomicMoveError> {
    // macOS reads regular files from this descriptor. Never re-open a
    // descendant by concatenating an unverified multi-component path.
    let identity = identity::capture_identity_from_handle(file, Path::new(""), cancel)
        .map_err(|error| AtomicMoveError::Io(io::Error::other(error)))?;
    identity
        .full_hash
        .and_then(|hash| blake3::Hash::from_hex(hash).ok())
        .ok_or(AtomicMoveError::CopyVerificationFailed)
}

impl RetirementEntry {
    pub(super) fn capture(
        name: OsString,
        source: MacPhysicalIdentity,
        destination: RawFd,
        children: Vec<Self>,
        cancel: Option<&AtomicBool>,
    ) -> Result<Self, AtomicMoveError> {
        let staged = MacPhysicalIdentity::from_at(destination, &name)?;
        if source.file_type != staged.file_type || source.matches(staged) {
            return Err(AtomicMoveError::CopyVerificationFailed);
        }
        let full_hash = if source.file_type == libc::S_IFREG as u32 {
            let file = open_file_at(destination, &name)?;
            let digest = file_hash(&file, cancel)?;
            if !staged.matches_strict(MacPhysicalIdentity::from_fd(&file)?) {
                return Err(AtomicMoveError::StagingIdentityChanged);
            }
            Some(digest)
        } else {
            None
        };
        Ok(Self {
            name,
            source,
            staged,
            full_hash,
            children,
        })
    }
}

// Re-copy creates an entirely new tree. Bind its physical identities before
// reporting publication, preserving the original source and content proofs.
pub(super) fn bind_recreated_targets(
    proof: &mut CopyProof,
    publication: &PublicationProof,
    parent: &VerifiedDirectory,
    target_name: &OsStr,
    cancel: Option<&AtomicBool>,
) -> Result<(), AtomicMoveError> {
    fn bind(
        entries: &mut [RetirementEntry],
        parent: &File,
        device: u64,
        cancel: Option<&AtomicBool>,
    ) -> Result<(), AtomicMoveError> {
        for entry in entries {
            let target = MacPhysicalIdentity::from_at(parent.as_raw_fd(), &entry.name)?;
            if is_cancelled(cancel)
                || target.dev != device
                || target.file_type != entry.staged.file_type
                || entry.staged.matches(target)
                || entry.source.matches(target)
            {
                return Err(AtomicMoveError::TargetCommittedIdentityMismatch);
            }
            if target.file_type == libc::S_IFDIR as u32 {
                let child = open_file_at_directory(parent.as_raw_fd(), &entry.name)?;
                if !target.matches_strict(MacPhysicalIdentity::from_fd(&child)?) {
                    return Err(AtomicMoveError::TargetCommittedIdentityMismatch);
                }
                bind(&mut entry.children, &child, device, cancel)?;
            }
            entry.staged = target;
        }
        Ok(())
    }
    if let (
        CopyProof::Structural {
            retirement: Some(entries),
            ..
        },
        PublicationProof::RecreatedDirectory(physical),
    ) = (proof, publication)
    {
        let root = open_file_at_directory(parent.raw_fd(), target_name)
            .map_err(|_| AtomicMoveError::TargetCommittedIdentityMismatch)?;
        if !MacPhysicalIdentity::from_fd(&root).is_ok_and(|actual| physical.matches_strict(actual))
        {
            return Err(AtomicMoveError::TargetCommittedIdentityMismatch);
        }
        bind(entries, &root, physical.dev, cancel)
            .map_err(|_| AtomicMoveError::TargetCommittedIdentityMismatch)?;
    }
    Ok(())
}

pub(super) fn verify_file_for_retirement(
    claim: &SourceClaim,
    target_parent: &VerifiedDirectory,
    target_name: &OsStr,
    publication: &PublicationProof,
    proof: &CopyProof,
    cancel: Option<&AtomicBool>,
) -> Result<(), AtomicMoveError> {
    (|| {
        let physical = publication.physical();
        if is_cancelled(cancel)
            || !physical.matches_strict(MacPhysicalIdentity::from_at(
                target_parent.raw_fd(),
                target_name,
            )?)
        {
            return Err(AtomicMoveError::TargetCommittedSourceCleanupPending);
        }
        let content = match (publication, proof) {
            (PublicationProof::RecreatedFile { content, .. }, _) => Some(content),
            (_, CopyProof::Streamed { identity, .. }) => Some(identity),
            _ => None,
        };
        if let Some(content) = content {
            let expected = content
                .full_hash
                .as_deref()
                .and_then(|hash| blake3::Hash::from_hex(hash).ok())
                .ok_or(AtomicMoveError::CopyVerificationFailed)?;
            let target = open_file_at(target_parent.raw_fd(), target_name)?;
            let source = claim.open_read().map_err(map_claim_error)?;
            if !physical.matches_strict(MacPhysicalIdentity::from_fd(&target)?)
                || file_hash(&target, cancel)? != expected
                || file_hash(&source, cancel)? != expected
            {
                return Err(AtomicMoveError::CopyVerificationFailed);
            }
        }
        if is_cancelled(cancel)
            || target_parent.ensure_unchanged().is_err()
            || !physical.matches_strict(MacPhysicalIdentity::from_at(
                target_parent.raw_fd(),
                target_name,
            )?)
        {
            return Err(AtomicMoveError::TargetCommittedSourceCleanupPending);
        }
        Ok(())
    })()
    .map_err(|_| AtomicMoveError::TargetCommittedSourceCleanupPending)
}

struct DirectoryPair<'a> {
    source: &'a File,
    target: &'a File,
    parent: Option<&'a DirectoryPair<'a>>,
    name: &'a OsStr,
    target_identity: MacPhysicalIdentity,
}

impl DirectoryPair<'_> {
    // A retained fd can outlive a rename. Check the entire chain back to
    // the claim and published roots immediately before every unlinkat.
    fn verify(
        &self,
        claim: &SourceClaim,
        parent: &VerifiedDirectory,
    ) -> Result<(), AtomicMoveError> {
        let target_parent = if let Some(pair) = self.parent {
            pair.verify(claim, parent)?;
            let current = MacPhysicalIdentity::from_at(pair.source.as_raw_fd(), self.name)?;
            if !MacPhysicalIdentity::from_fd(self.source)?.matches(current) {
                return Err(AtomicMoveError::MacClaimNamespaceRebound);
            }
            pair.target.as_raw_fd()
        } else {
            claim
                .verify_current_namespace_binding()
                .map_err(map_claim_error)?;
            parent
                .ensure_unchanged()
                .map_err(|_| AtomicMoveError::TargetParentIdentityChanged)?;
            parent.raw_fd()
        };
        if !self
            .target_identity
            .matches_strict(MacPhysicalIdentity::from_at(target_parent, self.name)?)
        {
            return Err(AtomicMoveError::TargetCommittedIdentityMismatch);
        }
        Ok(())
    }
}

struct Retirement<'a, 'b, 'c> {
    claim: &'a SourceClaim,
    target_parent: &'a VerifiedDirectory,
    retired_links: HashMap<(u64, u64), u64>,
    cancel: Option<&'a AtomicBool>,
    progress: &'a mut DirectoryTransferProgress,
    observer: &'a mut Option<&'b mut PhaseObserver<'c>>,
}

impl Retirement<'_, '_, '_> {
    fn retire(
        &mut self,
        pair: &DirectoryPair<'_>,
        entries: &[RetirementEntry],
        display: &Path,
    ) -> Result<(), AtomicMoveError> {
        let source_fd = pair.source.as_raw_fd();
        let target_fd = pair.target.as_raw_fd();
        let mut current = DirectoryEntryIterator::open(source_fd)?;
        for _ in entries {
            if is_cancelled(self.cancel) || current.next_name()?.is_none() {
                return Err(AtomicMoveError::TargetCommittedSourceCleanupPending);
            }
        }
        if current.next_name()?.is_some() {
            return Err(AtomicMoveError::SourceChanged);
        }
        drop(current);
        for entry in entries {
            if is_cancelled(self.cancel) {
                return Err(AtomicMoveError::Cancelled);
            }
            let name = &entry.name;
            let path = display.join(name);
            let mut source = entry.source;
            let key = (source.dev, source.ino);
            let directory = source.file_type == libc::S_IFDIR as u32;
            if !directory {
                source.nlink = source
                    .nlink
                    .checked_sub(*self.retired_links.get(&key).unwrap_or(&0))
                    .ok_or(AtomicMoveError::SourceChanged)?;
            }
            let target = MacPhysicalIdentity::from_at(target_fd, name)?;
            if !source.matches_strict(MacPhysicalIdentity::from_at(source_fd, name)?)
                || source.matches(target)
                || source.file_type != target.file_type
                || target.dev != pair.target_identity.dev
                || !entry.staged.matches_strict_ignoring_link_count(target)
            {
                return Err(AtomicMoveError::TargetCommittedIdentityMismatch);
            }
            let open = if directory {
                open_file_at_directory
            } else {
                open_file_at
            };
            let source_handle = open(source_fd, name)?;
            let target_handle = open(target_fd, name)?;
            if !source.matches_strict(MacPhysicalIdentity::from_fd(&source_handle)?)
                || !target.matches_strict(MacPhysicalIdentity::from_fd(&target_handle)?)
            {
                return Err(AtomicMoveError::TargetCommittedIdentityMismatch);
            }
            if directory {
                self.retire(
                    &DirectoryPair {
                        source: &source_handle,
                        target: &target_handle,
                        parent: Some(pair),
                        name,
                        target_identity: target,
                    },
                    &entry.children,
                    &path,
                )?;
            } else {
                let expected = entry
                    .full_hash
                    .ok_or(AtomicMoveError::CopyVerificationFailed)?;
                if file_hash(&target_handle, self.cancel)? != expected
                    || file_hash(&source_handle, self.cancel)? != expected
                {
                    return Err(AtomicMoveError::CopyVerificationFailed);
                }
                verify_clone_metadata(&source_handle, &target_handle)?;
            }

            let name_c = CString::new(name.as_bytes()).map_err(|_| AtomicMoveError::UnsafePath)?;
            pair.verify(self.claim, self.target_parent)?;
            let current_source = MacPhysicalIdentity::from_at(source_fd, name)?;
            // Removing verified children changes the source directory's
            // timestamps and link count. Its inode and type must still match.
            let source_matches = if directory {
                source.matches(current_source) && source.mode == current_source.mode
            } else {
                source.matches_strict(current_source)
            };
            if !source_matches
                || !target.matches_strict(MacPhysicalIdentity::from_at(target_fd, name)?)
                || is_cancelled(self.cancel)
            {
                return Err(AtomicMoveError::TargetCommittedSourceCleanupPending);
            }
            let flags = if directory { libc::AT_REMOVEDIR } else { 0 };
            if unsafe { libc::unlinkat(source_fd, name_c.as_ptr(), flags) } != 0 {
                return Err(AtomicMoveError::Io(io::Error::last_os_error()));
            }
            if !directory && entry.source.nlink > 1 {
                *self.retired_links.entry(key).or_default() += 1;
            }
            self.progress.record_item(&path, self.observer)?;
            if !directory && source.size > 0 {
                self.progress
                    .record_bytes(&path, source.size, self.observer)?;
            }
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn retire_verified_directory(
    claim: &mut SourceClaim,
    target_parent: &VerifiedDirectory,
    target_name: &OsStr,
    publication: &PublicationProof,
    proof: &CopyProof,
    cancel: Option<&AtomicBool>,
    progress: &mut DirectoryTransferProgress,
    observer: &mut Option<&mut PhaseObserver<'_>>,
) -> Result<(), AtomicMoveError> {
    (|| {
        let CopyProof::Structural {
            retirement: Some(entries),
            ..
        } = proof
        else {
            return Err(AtomicMoveError::CopyVerificationFailed);
        };
        let source = claim
            .clone_handle()
            .map_err(map_claim_error)?
            .ok_or(AtomicMoveError::UnsafePath)?;
        let target = open_file_at_directory(target_parent.raw_fd(), target_name)?;
        let target_identity = publication.physical();
        if !target_identity.matches_strict(MacPhysicalIdentity::from_fd(&target)?) {
            return Err(AtomicMoveError::TargetCommittedIdentityMismatch);
        }
        let root = DirectoryPair {
            source: &source,
            target: &target,
            parent: None,
            name: target_name,
            target_identity,
        };
        root.verify(claim, target_parent)?;
        Retirement {
            claim,
            target_parent,
            retired_links: HashMap::new(),
            cancel,
            progress,
            observer,
        }
        .retire(&root, entries, claim.original_path())?;
        root.verify(claim, target_parent)?;
        if is_cancelled(cancel) {
            return Err(AtomicMoveError::Cancelled);
        }
        // The ordinary single-entry claim operation can only remove an empty
        // directory. A late addition therefore remains in the journaled claim.
        claim.delete_claim().map_err(map_claim_error)
    })()
    .map_err(|error| {
        AtomicMoveError::TargetCommittedSourceDeleteFailed(format!(
            "{}: {}",
            crate::platform::macos::strategy::MAC_SOURCE_RETIREMENT_PENDING,
            error
        ))
    })
}
