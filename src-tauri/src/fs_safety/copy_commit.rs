#[cfg(test)]
use super::platform_support;
use super::{
    atomic_move::{map_claim_error, map_directory_error, AtomicMoveError},
    identity,
    source_claim::{self, ClaimedEntryKind, SourceClaim},
    verified_directory::VerifiedDirectory,
};
#[cfg(windows)]
use crate::platform::windows::cloud_metadata;
#[cfg(test)]
use std::path::Path;
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

#[cfg(all(windows, feature = "native-qa"))]
use std::sync::atomic::AtomicU64;

const COPY_BUFFER_SIZE: usize = 1024 * 1024;

#[cfg(all(windows, feature = "native-qa"))]
thread_local! {
    // The copy and its phase timings run synchronously on this QA thread.
    static BUFFER_PROFILE: std::cell::Cell<Option<(bool, u64)>> = const { std::cell::Cell::new(None) };
}

#[cfg(all(windows, feature = "native-qa"))]
pub fn with_windows_copy_buffer_for_qa<T>(fixed: bool, operation: impl FnOnce() -> T) -> (T, u64) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            BUFFER_PROFILE.set(None);
        }
    }
    assert!(BUFFER_PROFILE.get().is_none());
    BUFFER_PROFILE.set(Some((fixed, 0)));
    let _reset = Reset;
    let result = operation();
    (
        result,
        BUFFER_PROFILE.get().expect("active buffer profile").1,
    )
}

#[cfg(windows)]
fn windows_copy_buffer_size(size: u64) -> usize {
    // Keep the 1 MiB streaming ceiling without zeroing 1 MiB per tiny file.
    // Even an initially empty file needs a real read to detect growth.
    // Keep the measured small-buffer benefit only below one 4 KiB page.
    // At 4 KiB the dedicated ordinary-user ABBA profile regressed in
    // both orders. Larger homogeneous streams have no isolated win yet.
    let adaptive = if size < 4096 { 4096 } else { COPY_BUFFER_SIZE };
    #[cfg(feature = "native-qa")]
    if let Some((fixed, allocated)) = BUFFER_PROFILE.get() {
        let bytes = if fixed { COPY_BUFFER_SIZE } else { adaptive };
        BUFFER_PROFILE.set(Some((fixed, allocated + bytes as u64)));
        return bytes;
    }
    adaptive
}

#[cfg(all(windows, feature = "native-qa"))]
static WINDOWS_COPY_EXTRA_FLUSHES_FOR_QA: AtomicBool = AtomicBool::new(false);
#[cfg(all(windows, feature = "native-qa"))]
static WINDOWS_COPY_EXTRA_FLUSH_COUNT_FOR_QA: AtomicU64 = AtomicU64::new(0);
#[cfg(all(windows, feature = "native-qa"))]
static WINDOWS_DIRECTORY_FULL_FILE_IDENTITY_FOR_QA: AtomicBool = AtomicBool::new(false);

#[cfg(all(windows, feature = "native-qa"))]
pub fn set_windows_copy_extra_flushes_for_qa(enabled: bool) {
    WINDOWS_COPY_EXTRA_FLUSHES_FOR_QA.store(enabled, Ordering::Relaxed);
}

#[cfg(all(windows, feature = "native-qa"))]
pub fn reset_windows_copy_extra_flush_metrics_for_qa() {
    WINDOWS_COPY_EXTRA_FLUSH_COUNT_FOR_QA.store(0, Ordering::Relaxed);
}

#[cfg(all(windows, feature = "native-qa"))]
pub fn windows_copy_extra_flush_count_for_qa() -> u64 {
    WINDOWS_COPY_EXTRA_FLUSH_COUNT_FOR_QA.load(Ordering::Relaxed)
}

#[cfg(all(windows, feature = "native-qa"))]
pub fn set_windows_directory_full_file_identity_for_qa(enabled: bool) {
    WINDOWS_DIRECTORY_FULL_FILE_IDENTITY_FOR_QA.store(enabled, Ordering::Relaxed);
}

#[cfg(windows)]
fn windows_directory_full_file_identity_for_qa() -> bool {
    #[cfg(feature = "native-qa")]
    {
        WINDOWS_DIRECTORY_FULL_FILE_IDENTITY_FOR_QA.load(Ordering::Relaxed)
    }
    #[cfg(not(feature = "native-qa"))]
    {
        false
    }
}

#[cfg(windows)]
fn sync_legacy_copy_flush_for_qa(writer: &mut File) -> Result<(), AtomicMoveError> {
    #[cfg(feature = "native-qa")]
    if WINDOWS_COPY_EXTRA_FLUSHES_FOR_QA.load(Ordering::Relaxed) {
        WINDOWS_COPY_EXTRA_FLUSH_COUNT_FOR_QA.fetch_add(1, Ordering::Relaxed);
        crate::file_ops::measure_native_qa_copy_phase("redundant_file_sync", || {
            writer.sync_all().map_err(AtomicMoveError::Io)
        })?;
    }
    #[cfg(not(feature = "native-qa"))]
    let _ = writer;
    Ok(())
}

#[cfg(not(windows))]
fn sync_legacy_copy_flush_for_qa(_writer: &mut File) -> Result<(), AtomicMoveError> {
    Ok(())
}

pub(crate) mod checkpoint;

struct StagingFile<'a> {
    parent: &'a VerifiedDirectory,
    name: OsString,
    path: PathBuf,
    handle: File,
    verified_identity: Option<identity::ExpectedFileIdentity>,
    committed: bool,
    retained: bool,
}

/// Publish only an encoder-generated image. The journal, source validation and
/// final target identity stay with the ordinary create-file operation.
pub(crate) fn publish_image_copy(
    parent: &VerifiedDirectory,
    name: &std::ffi::OsStr,
    png: &[u8],
    cancel: Option<&AtomicBool>,
    source_current: impl FnOnce() -> bool,
) -> Result<(), AtomicMoveError> {
    let mut stage = StagingFile::protected(parent, name)?;
    stage.verified_identity = Some(super::image_copy::write_verified_png(
        &mut stage.handle,
        &stage.path,
        png,
        cancel,
    )?);
    stage.verify_path_binding(cancel)?;
    parent.ensure_unchanged().map_err(map_directory_error)?;
    if !source_current() {
        return Err(AtomicMoveError::SourceChanged);
    }
    if is_cancelled(cancel) {
        return Err(AtomicMoveError::Cancelled);
    }
    stage.commit_noreplace(name)?;
    parent
        .sync()
        .map_err(|_| AtomicMoveError::TargetCommittedDurabilityUnknown)?;
    stage
        .verify_committed(cancel)
        .map_err(|_| AtomicMoveError::TargetCommittedDurabilityUnknown)
}

impl<'a> StagingFile<'a> {
    // Fault-injection tests need a movable staging handle. Production files
    // deny both writes and renames from creation through verification.
    #[cfg(test)]
    fn create(
        parent: &'a VerifiedDirectory,
        target_name: &std::ffi::OsStr,
    ) -> Result<Self, AtomicMoveError> {
        let name = unique_staging_name(target_name);
        let path = parent.path().join(&name);
        let handle = create_staging_handle(parent, &name).map_err(map_create_error)?;
        Ok(Self::from_handle(parent, name, path, handle))
    }

    #[cfg(windows)]
    fn protected(
        parent: &'a VerifiedDirectory,
        target_name: &std::ffi::OsStr,
    ) -> Result<Self, AtomicMoveError> {
        let name = unique_staging_name(target_name);
        let path = parent.path().join(&name);
        let handle = staging_handle(parent, &name, false, true).map_err(map_create_error)?;
        Ok(Self::from_handle(parent, name, path, handle))
    }

    fn from_handle(
        parent: &'a VerifiedDirectory,
        name: OsString,
        path: PathBuf,
        handle: File,
    ) -> Self {
        Self {
            parent,
            name,
            path,
            handle,
            verified_identity: None,
            committed: false,
            retained: false,
        }
    }

    fn sync_and_verify(
        &mut self,
        expected: &identity::ExpectedFileIdentity,
        cancel: Option<&AtomicBool>,
        durable_before_source_retirement: bool,
    ) -> Result<(), AtomicMoveError> {
        let actual = if durable_before_source_retirement {
            crate::file_ops::measure_native_qa_copy_phase("staging_file_sync", || {
                self.handle.sync_all().map_err(AtomicMoveError::Io)
            })?;
            crate::file_ops::measure_native_qa_copy_phase("staging_content_verification", || {
                identity::capture_identity_from_handle(&self.handle, &self.path, cancel)
                    .map_err(map_identity_error)
            })?
        } else {
            // The ordinary Copy path has already hashed the stable source
            // handle while writing these bytes and compared that digest with
            // the prepared identity. Successful write_all calls plus the
            // staging handle's size and namespace checks validate the staged
            // file without rereading its full contents.
            sync_legacy_copy_flush_for_qa(&mut self.handle)?;
            identity::capture_namespace_identity_from_handle(&self.handle, &self.path, cancel)
                .map_err(map_identity_error)?
        };
        if !durable_before_source_retirement && actual.size != expected.size
            || durable_before_source_retirement
                && !identity::content_identity_matches(expected, &actual)
        {
            return Err(AtomicMoveError::CopyVerificationFailed);
        }
        self.verified_identity = Some(actual);
        Ok(())
    }

    fn commit_noreplace(&mut self, target_name: &std::ffi::OsStr) -> Result<(), AtomicMoveError> {
        source_claim::commit_open_handle_noreplace(
            &self.handle,
            self.parent,
            &self.name,
            self.parent,
            target_name,
        )
        .map_err(|error| match error {
            source_claim::SourceClaimError::AtomicSourceBindingUnsupported => {
                AtomicMoveError::StagingHandleCommitUnsupported
            }
            other => map_claim_error(other),
        })?;
        self.committed = true;
        self.path = self.parent.path().join(target_name);
        Ok(())
    }

    fn verify_path_binding(&self, cancel: Option<&AtomicBool>) -> Result<(), AtomicMoveError> {
        let expected = self
            .verified_identity
            .as_ref()
            .ok_or(AtomicMoveError::CopyVerificationFailed)?;
        let capture_content = expected.full_hash.is_some() || expected.sample_hash.is_some();
        let handle_identity = crate::file_ops::measure_native_qa_copy_phase(
            "staging_handle_identity_verification",
            || {
                if capture_content {
                    identity::capture_identity_from_handle(&self.handle, &self.path, cancel)
                } else {
                    identity::capture_namespace_identity_from_handle(
                        &self.handle,
                        &self.path,
                        cancel,
                    )
                }
                .map_err(map_identity_error)
            },
        )?;
        let path_identity = crate::file_ops::measure_native_qa_copy_phase(
            "staging_path_identity_verification",
            || {
                if capture_content {
                    identity::capture_identity(&self.path, cancel)
                } else {
                    identity::capture_namespace_identity_only(&self.path, cancel)
                }
                .map_err(map_identity_error)
            },
        )?;
        if !identity::identity_matches(expected, &handle_identity)
            || !identity::identity_matches(&handle_identity, &path_identity)
        {
            return Err(AtomicMoveError::StagingIdentityChanged);
        }
        Ok(())
    }

    fn report_publication(
        &self,
        observer: &mut Option<&mut super::PhaseObserver<'_>>,
    ) -> Result<(), AtomicMoveError> {
        let identity = self
            .verified_identity
            .clone()
            .ok_or(AtomicMoveError::TargetCommittedIdentityMismatch)?;
        super::PublishedObjectReceipt::emit(
            observer,
            identity,
            super::AtomicMoveMethod::CrossVolumeCopyCommit,
            false,
        )
    }

    fn verify_committed(&self, cancel: Option<&AtomicBool>) -> Result<(), AtomicMoveError> {
        let expected = self
            .verified_identity
            .as_ref()
            .ok_or(AtomicMoveError::CopyVerificationFailed)?;
        let capture_content = expected.full_hash.is_some() || expected.sample_hash.is_some();
        let handle_identity = crate::file_ops::measure_native_qa_copy_phase(
            "committed_handle_identity_verification",
            || {
                if capture_content {
                    identity::capture_identity_from_handle(&self.handle, &self.path, cancel)
                } else {
                    identity::capture_namespace_identity_from_handle(
                        &self.handle,
                        &self.path,
                        cancel,
                    )
                }
                .map_err(map_identity_error)
            },
        )?;
        let path_identity = crate::file_ops::measure_native_qa_copy_phase(
            "committed_path_identity_verification",
            || {
                if capture_content {
                    identity::capture_identity(&self.path, cancel)
                } else {
                    identity::capture_namespace_identity_only(&self.path, cancel)
                }
                .map_err(map_identity_error)
            },
        )?;
        if !identity::identity_matches(expected, &handle_identity)
            || !identity::identity_matches(&handle_identity, &path_identity)
        {
            return Err(AtomicMoveError::TargetCommittedIdentityMismatch);
        }
        Ok(())
    }
}

impl Drop for StagingFile<'_> {
    fn drop(&mut self) {
        if !self.committed && !self.retained {
            let _ = source_claim::delete_open_handle(
                &self.handle,
                self.parent,
                &self.name,
                ClaimedEntryKind::File,
            );
        }
    }
}

#[cfg(test)]
pub(crate) fn copy_commit_move(
    source: &Path,
    target: &Path,
    expected_identity: Option<&identity::ExpectedFileIdentity>,
    cancel: Option<&AtomicBool>,
) -> Result<(), AtomicMoveError> {
    copy_commit_move_with_claim_path(source, target, expected_identity, None, cancel)
}

#[cfg(test)]
pub(crate) fn copy_commit_move_with_claim_path(
    source: &Path,
    target: &Path,
    expected_identity: Option<&identity::ExpectedFileIdentity>,
    planned_claim_path: Option<&Path>,
    cancel: Option<&AtomicBool>,
) -> Result<(), AtomicMoveError> {
    platform_support::ensure_supported_file_mutation().map_err(|error| match error {
        platform_support::PlatformSupportError::LinuxUnsupported => {
            AtomicMoveError::UnsupportedPlatformLinux
        }
        platform_support::PlatformSupportError::MacosFileMutationSourceBindingUnsupported => {
            AtomicMoveError::MacosFileMutationSourceBindingUnsupported
        }
    })?;
    let expected = match expected_identity {
        Some(expected) if expected.full_hash.is_some() => expected.clone(),
        Some(_) => {
            return Err(AtomicMoveError::SourceClaimFailed(
                "source identity is incomplete".to_string(),
            ));
        }
        None => identity::capture_identity(source, cancel).map_err(|error| match error {
            identity::IdentityError::SourceMissing => AtomicMoveError::SourceMissing,
            identity::IdentityError::Symlink => AtomicMoveError::ReparsePoint,
            identity::IdentityError::UnsupportedFileType => AtomicMoveError::UnsafePath,
            identity::IdentityError::DirectoryManifestNameEncodingFailed => {
                AtomicMoveError::DirectoryManifestNameEncodingFailed
            }
            identity::IdentityError::Cancelled => AtomicMoveError::Cancelled,
            identity::IdentityError::ContentReadRejected(reason) => {
                map_content_read_rejected(reason)
            }
            identity::IdentityError::Io(error) => AtomicMoveError::Io(error),
        })?,
    };
    let target_parent_path = target.parent().ok_or(AtomicMoveError::UnsafePath)?;
    let target_name = target.file_name().ok_or(AtomicMoveError::UnsafePath)?;
    let target_parent =
        VerifiedDirectory::open_existing(target_parent_path).map_err(map_directory_error)?;
    let claim_path = match planned_claim_path {
        Some(path) => path.to_path_buf(),
        None => source_claim::planned_claim_path(source, "copy-commit").map_err(map_claim_error)?,
    };
    let mut claim = crate::file_ops::measure_native_qa_copy_phase("source_claim", || {
        source_claim::claim_source_at(source, &expected, &claim_path, "copy-commit", cancel)
            .map_err(map_claim_error)
    })?;
    copy_commit_claim(&mut claim, target_parent, target_name, cancel, None).map(|_| ())
}

#[cfg(windows)]
pub(crate) fn copy_commit_source_preserving_path(
    source: &std::path::Path,
    expected_identity: Option<&identity::ExpectedFileIdentity>,
    target_parent: VerifiedDirectory,
    target_name: &std::ffi::OsStr,
    cancel: Option<&AtomicBool>,
    observer: Option<&mut crate::fs_safety::PhaseObserver<'_>>,
) -> Result<(), AtomicMoveError> {
    if is_cancelled(cancel) {
        return Err(AtomicMoveError::Cancelled);
    }
    target_parent
        .ensure_unchanged()
        .map_err(map_directory_error)?;
    if fs::symlink_metadata(target_parent.path().join(target_name)).is_ok() {
        return Err(AtomicMoveError::TargetExists);
    }

    let metadata = fs::symlink_metadata(source).map_err(AtomicMoveError::Io)?;
    if metadata.file_type().is_symlink() || cloud_metadata::unsupported_reparse(source, &metadata) {
        return Err(AtomicMoveError::ReparsePoint);
    }
    ensure_supported_windows_path_attributes(source, &metadata)?;
    ensure_windows_no_named_streams(source)?;

    if metadata.is_dir() {
        let source_identity = match expected_identity {
            Some(expected) => without_content_identity(expected.clone()),
            None => identity::capture_namespace_identity_only(source, cancel)
                .map_err(map_identity_error)?,
        };
        let source_guard = VerifiedDirectory::open_existing(source).map_err(map_directory_error)?;
        let source_path_identity = identity::capture_namespace_identity_only(source, cancel)
            .map_err(map_identity_error)?;
        if !identity::identity_matches(&source_identity, &source_path_identity) {
            return Err(AtomicMoveError::SourceChanged);
        }
        copy_directory_source_preserving_path(
            source,
            &source_guard,
            target_parent,
            target_name,
            cancel,
            observer,
        )
    } else if metadata.is_file() {
        let expected = match expected_identity {
            Some(expected) if expected.full_hash.is_some() => expected.clone(),
            Some(expected) => {
                // Enrich the approved namespace identity on the same handle.
                // A replacement at the old path must never authorize itself.
                let reader =
                    cloud_metadata::open_transfer_content(source).map_err(AtomicMoveError::Io)?;
                let opened =
                    identity::capture_namespace_identity_from_handle(&reader, source, cancel)
                        .map_err(map_identity_error)?;
                if !identity::identity_matches(&without_content_identity(expected.clone()), &opened)
                {
                    return Err(AtomicMoveError::SourceChanged);
                }
                let current = identity::capture_identity_from_handle(&reader, source, cancel)
                    .map_err(map_identity_error)?;
                if !identity::identity_matches(expected, &current) {
                    return Err(AtomicMoveError::SourceChanged);
                }
                current
            }
            None => identity::capture_identity(source, cancel).map_err(map_identity_error)?,
        };
        copy_file_source_preserving_path(
            source,
            &expected,
            target_parent,
            target_name,
            cancel,
            observer,
        )
    } else {
        Err(AtomicMoveError::UnsafePath)
    }
}

#[cfg(windows)]
fn without_content_identity(
    expected: identity::ExpectedFileIdentity,
) -> identity::ExpectedFileIdentity {
    identity::ExpectedFileIdentity {
        sample_hash: None,
        full_hash: None,
        ..expected
    }
}

#[cfg(windows)]
fn copy_file_source_preserving_path(
    source: &std::path::Path,
    expected: &identity::ExpectedFileIdentity,
    target_parent: VerifiedDirectory,
    target_name: &std::ffi::OsStr,
    cancel: Option<&AtomicBool>,
    mut observer: Option<&mut crate::fs_safety::PhaseObserver<'_>>,
) -> Result<(), AtomicMoveError> {
    let mut reader = cloud_metadata::open_transfer_content(source).map_err(AtomicMoveError::Io)?;
    let source_namespace =
        identity::capture_namespace_identity_from_handle(&reader, source, cancel)
            .map_err(map_identity_error)?;
    let source_path_identity =
        identity::capture_namespace_identity_only(source, cancel).map_err(map_identity_error)?;
    if !identity::identity_matches(
        &without_content_identity(expected.clone()),
        &source_namespace,
    ) || !identity::identity_matches(&source_namespace, &source_path_identity)
    {
        return Err(AtomicMoveError::SourceChanged);
    }

    let (mut staging, mut session) =
        checkpoint::open(&target_parent, target_name, expected, &mut observer)?;
    let resumed = session.as_ref().is_some_and(|s| s.offset > 0);
    let mut progress = crate::fs_safety::DirectoryTransferProgress::new("copying");
    progress.reset("copying", Some(1), Some(expected.size), &mut observer)?;
    if let Some(observer) = observer.as_deref_mut() {
        observer(crate::fs_safety::FileOperationEvent::Phase(
            "copying".to_string(),
        ))?;
    }
    let copied_hash =
        crate::file_ops::measure_native_qa_copy_phase("stream_copy_and_source_hash", || {
            copy_file_handle_to_target(
                &mut reader,
                &mut staging.handle,
                CopyFileContext {
                    source,
                    target: &staging.path,
                    expected: Some(expected),
                    checkpoint: session.as_mut().map(|s| (s, &mut staging.retained)),
                    sync_each_file: false,
                },
                cancel,
                &mut progress,
                &mut observer,
            )
        })?;
    if copied_hash.as_deref() != expected.full_hash.as_deref() {
        return Err(AtomicMoveError::CopyVerificationFailed);
    }
    let source_before_publish =
        identity::capture_namespace_identity_only(source, cancel).map_err(map_identity_error)?;
    if !identity::identity_matches(
        &without_content_identity(expected.clone()),
        &source_before_publish,
    ) {
        return Err(AtomicMoveError::SourceChanged);
    }
    progress.record_item(source, &mut observer)?;
    progress.finish(&mut observer)?;
    staging.sync_and_verify(expected, cancel, resumed)?;
    target_parent
        .ensure_unchanged()
        .map_err(map_directory_error)?;
    if is_cancelled(cancel) {
        return Err(AtomicMoveError::Cancelled);
    }
    staging.verify_path_binding(cancel)?;
    crate::file_ops::measure_native_qa_copy_phase("commit_publish", || {
        staging.commit_noreplace(target_name)
    })?;
    if let Some(observer) = observer.as_deref_mut() {
        observer(crate::fs_safety::FileOperationEvent::Phase(
            "target_committed".to_string(),
        ))?;
    }
    target_parent
        .sync()
        .map_err(|_| AtomicMoveError::TargetCommittedDurabilityUnknown)?;
    staging.verify_committed(cancel)?;
    staging.report_publication(&mut observer)?;
    if let Some(observer) = observer {
        observer(crate::fs_safety::FileOperationEvent::Phase(
            "completed".to_string(),
        ))?;
    }
    Ok(())
}

#[cfg(windows)]
fn guard_claim_writes(
    claim: &SourceClaim,
    cancel: Option<&AtomicBool>,
) -> Result<File, AtomicMoveError> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
    };
    let guard = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
        .open(claim.current_path())
        .map_err(AtomicMoveError::Io)?;
    let actual =
        identity::capture_namespace_identity_from_handle(&guard, claim.current_path(), cancel)
            .map_err(map_identity_error)?;
    let expected = claim.expected_identity();
    if actual.platform_volume_id.is_none()
        || actual.platform_file_id.is_none()
        || actual.platform_volume_id != expected.platform_volume_id
        || actual.platform_file_id != expected.platform_file_id
        || actual.size != expected.size
        // A restore has the published file ID and digest, but not necessarily
        // the timestamp of that copy. Require the full digest in that case.
        // The write guard spans the stream hash check and source retirement.
        || match expected.modified_ns {
            Some(modified) => actual.modified_ns != Some(modified),
            None => expected.full_hash.is_none(),
        }
    {
        return Err(AtomicMoveError::SourceChanged);
    }
    Ok(guard)
}

pub(crate) fn copy_commit_claim(
    claim: &mut SourceClaim,
    target_parent: VerifiedDirectory,
    target_name: &std::ffi::OsStr,
    cancel: Option<&AtomicBool>,
    mut observer: Option<&mut crate::fs_safety::PhaseObserver<'_>>,
) -> Result<(), AtomicMoveError> {
    // Windows creates each staging entry under the verified destination
    // parent, so the target receives that parent's normal inherited security
    // descriptor (including its mandatory integrity label). Cross-volume
    // transfers intentionally do not inspect or copy the source Owner, DACL,
    // or SACL; the source remains claimed and unchanged until the target is
    // verified, published without replacement, and durable.
    #[cfg(windows)]
    if claim.kind() == ClaimedEntryKind::File {
        let source_path = claim.current_path().to_path_buf();
        let preflight = (|| {
            let source_handle = claim.open_read().map_err(map_claim_error)?;
            let metadata = source_handle.metadata().map_err(AtomicMoveError::Io)?;
            if !metadata.is_file()
                || cloud_metadata::unsupported_reparse_handle(&source_handle)
                    .map_err(AtomicMoveError::Io)?
            {
                return Err(AtomicMoveError::ReparsePoint);
            }
            ensure_supported_windows_handle_attributes(&source_handle)?;
            ensure_windows_no_named_streams(&source_path)?;
            Ok(())
        })();
        if let Err(error) = preflight {
            return rollback_before_publish(claim, error);
        }
    }
    if claim.kind() != ClaimedEntryKind::File {
        #[cfg(windows)]
        if claim.kind() == ClaimedEntryKind::Directory {
            return copy_directory_claim(claim, target_parent, target_name, cancel, observer);
        }
        return rollback_before_publish(
            claim,
            AtomicMoveError::CrossVolumeDirectoryMoveUnsupported,
        );
    }
    if is_cancelled(cancel) {
        return rollback_before_publish(claim, AtomicMoveError::Cancelled);
    }
    if let Err(error) = claim.verify_current_identity(cancel) {
        return rollback_before_publish(claim, map_claim_error(error));
    }
    if let Err(error) = target_parent.ensure_unchanged() {
        return rollback_before_publish(claim, map_directory_error(error));
    }
    // Keep the claim readable but exclude other writers until its bound
    // handle retires it. A pre-existing writer makes admission fail closed.
    #[cfg(windows)]
    let _source_guard = match guard_claim_writes(claim, cancel) {
        Ok(guard) => guard,
        Err(error) => return rollback_before_publish(claim, error),
    };
    #[cfg(windows)]
    let stage = StagingFile::protected(&target_parent, target_name);
    #[cfg(not(windows))]
    let stage = StagingFile::create(&target_parent, target_name);
    let mut staging = match stage {
        Ok(staging) => staging,
        Err(error) => return rollback_before_publish(claim, error),
    };
    let mut target_committed = false;
    let result = (|| {
        if let Some(observer) = observer.as_deref_mut() {
            observer(crate::fs_safety::FileOperationEvent::Phase(
                "copying".to_string(),
            ))?;
        }
        let mut progress = crate::fs_safety::DirectoryTransferProgress::new("copying");
        progress.reset("copying", None, None, &mut observer)?;
        crate::file_ops::measure_native_qa_copy_phase("stream_copy_and_source_hash", || {
            copy_file_from_claim(
                claim,
                &mut staging.handle,
                &staging.path,
                cancel,
                &mut progress,
                &mut observer,
            )
        })?;
        progress.record_item(claim.current_path(), &mut observer)?;
        progress.finish(&mut observer)?;
        staging.sync_and_verify(claim.expected_identity(), cancel, true)?;
        target_parent
            .ensure_unchanged()
            .map_err(map_directory_error)?;
        #[cfg(any(test, feature = "native-qa"))]
        source_claim::run_claim_test_hook(
            source_claim::ClaimTestPoint::AfterStagingVerifiedBeforeCommit,
            staging.path.as_path(),
            &target_parent.path().join(target_name),
        );
        crate::file_ops::measure_native_qa_copy_phase("staging_path_binding_check", || {
            staging.verify_path_binding(cancel)
        })?;
        crate::file_ops::measure_native_qa_copy_phase("commit_publish", || {
            staging.commit_noreplace(target_name)
        })?;
        target_committed = true;
        if let Some(observer) = observer.as_deref_mut() {
            observer(crate::fs_safety::FileOperationEvent::Phase(
                "target_committed".to_string(),
            ))?;
        }
        #[cfg(any(test, feature = "native-qa"))]
        if super::atomic_move::test_faults::take_fault(
            super::atomic_move::test_faults::AtomicFaultPoint::TargetDurability,
        ) {
            return Err(AtomicMoveError::TargetCommittedDurabilityUnknown);
        }
        crate::file_ops::measure_native_qa_copy_phase("target_directory_sync", || {
            target_parent
                .sync()
                .map_err(|_| AtomicMoveError::TargetCommittedDurabilityUnknown)
        })?;
        #[cfg(any(test, feature = "native-qa"))]
        if super::atomic_move::test_faults::take_fault(
            super::atomic_move::test_faults::AtomicFaultPoint::TargetIdentity,
        ) {
            return Err(AtomicMoveError::TargetCommittedIdentityMismatch);
        }
        staging.verify_committed(cancel)?;
        staging.report_publication(&mut observer)?;
        crate::file_ops::measure_native_qa_copy_phase("source_claim_sync", || {
            claim
                .sync()
                .map_err(|_| AtomicMoveError::TargetCommittedDurabilityUnknown)
        })?;
        progress.reset(
            "source_retirement",
            Some(1),
            Some(claim.expected_identity().size),
            &mut observer,
        )?;
        if let Some(observer) = observer.as_deref_mut() {
            observer(crate::fs_safety::FileOperationEvent::Phase(
                "source_cleanup_pending".to_string(),
            ))?;
        }
        #[cfg(any(test, feature = "native-qa"))]
        source_claim::run_claim_test_hook(
            source_claim::ClaimTestPoint::AfterTargetCommitBeforeSourceCleanup,
            claim.original_path(),
            claim.claim_path(),
        );
        #[cfg(any(test, feature = "native-qa"))]
        if super::atomic_move::test_faults::take_fault(
            super::atomic_move::test_faults::AtomicFaultPoint::SourceCleanup,
        ) {
            return Err(AtomicMoveError::TargetCommittedSourceCleanupPending);
        }
        if is_cancelled(cancel) {
            claim
                .rollback_to_original()
                .map_err(|_| AtomicMoveError::TargetCommittedSourceCleanupPending)?;
            claim
                .sync_original_parent()
                .map_err(|_| AtomicMoveError::TargetCommittedSourceCleanupPending)?;
            return Err(AtomicMoveError::TargetCommittedSourceCleanupPending);
        }
        #[cfg(windows)]
        {
            let source_path = claim.current_path().to_path_buf();
            let source_handle = claim.open_read().map_err(|error| {
                AtomicMoveError::TargetCommittedSourceDeleteFailed(format!(
                    "source_cleanup_pending: {error}"
                ))
            })?;
            let metadata = source_handle.metadata().map_err(|error| {
                AtomicMoveError::TargetCommittedSourceDeleteFailed(format!(
                    "source_cleanup_pending: {error}"
                ))
            })?;
            if !metadata.is_file()
                || cloud_metadata::unsupported_reparse_handle(&source_handle)
                    .map_err(AtomicMoveError::Io)?
            {
                return Err(AtomicMoveError::TargetCommittedSourceCleanupPending);
            }
            ensure_supported_windows_handle_attributes(&source_handle)
                .map_err(|_| AtomicMoveError::TargetCommittedSourceCleanupPending)?;
            ensure_windows_no_named_streams(&source_path)
                .map_err(|_| AtomicMoveError::TargetCommittedSourceCleanupPending)?;
            claim.verify_current_identity(cancel).map_err(|error| {
                AtomicMoveError::TargetCommittedSourceDeleteFailed(format!(
                    "source_cleanup_pending: {error}"
                ))
            })?;
        }
        // The observer may have blocked on Journal I/O. Recheck both the
        // retained handle and target binding after callbacks and cancellation.
        staging
            .verify_committed(cancel)
            .map_err(|_| AtomicMoveError::TargetCommittedSourceCleanupPending)?;
        claim.delete_claim().map_err(|error| {
            AtomicMoveError::TargetCommittedSourceDeleteFailed(error.to_string())
        })?;
        claim.sync_current_parent().map_err(|error| {
            let _ = error;
            AtomicMoveError::TargetCommittedSourceCleanupPending
        })?;
        progress.record_item(claim.original_path(), &mut observer)?;
        progress.record_bytes(
            claim.original_path(),
            claim.expected_identity().size,
            &mut observer,
        )?;
        progress.finish(&mut observer)?;
        #[cfg(any(test, feature = "native-qa"))]
        source_claim::run_claim_test_hook(
            source_claim::ClaimTestPoint::AfterSourceCleanupBeforeJournalComplete,
            claim.original_path(),
            claim.claim_path(),
        );
        if let Some(observer) = observer.as_deref_mut() {
            observer(crate::fs_safety::FileOperationEvent::Phase(
                "completed".to_string(),
            ))?;
        }
        Ok(())
    })();

    if result.is_err() && !target_committed {
        if let Err(error) = claim.rollback_to_original() {
            return Err(AtomicMoveError::SourceClaimRollbackFailed(
                error.to_string(),
            ));
        }
    }
    result
}

fn rollback_before_publish(
    claim: &mut SourceClaim,
    error: AtomicMoveError,
) -> Result<(), AtomicMoveError> {
    // A failed macOS claim identity check means the private claim pathname may
    // have been rebound. Leave it intact for recovery instead of attempting a
    // second name-based mutation while handling the original error.
    if error.is_mac_claim_safety_error() {
        return Err(error);
    }
    match claim.rollback_to_original() {
        Ok(()) => Err(error),
        Err(rollback) => Err(AtomicMoveError::SourceClaimRollbackFailed(
            rollback.to_string(),
        )),
    }
}

#[cfg(windows)]
fn copy_directory_claim(
    claim: &mut SourceClaim,
    target_parent: VerifiedDirectory,
    target_name: &std::ffi::OsStr,
    cancel: Option<&AtomicBool>,
    mut observer: Option<&mut crate::fs_safety::PhaseObserver<'_>>,
) -> Result<(), AtomicMoveError> {
    if is_cancelled(cancel) {
        claim
            .rollback_to_original()
            .map_err(|error| AtomicMoveError::SourceClaimRollbackFailed(error.to_string()))?;
        return Err(AtomicMoveError::Cancelled);
    }
    if let Err(error) = claim.verify_current_identity(cancel) {
        return match claim.rollback_to_original() {
            Ok(()) => Err(map_claim_error(error)),
            Err(rollback) => Err(AtomicMoveError::SourceClaimRollbackFailed(
                rollback.to_string(),
            )),
        };
    }
    if let Err(error) = target_parent.ensure_unchanged() {
        return match claim.rollback_to_original() {
            Ok(()) => Err(map_directory_error(error)),
            Err(rollback) => Err(AtomicMoveError::SourceClaimRollbackFailed(
                rollback.to_string(),
            )),
        };
    }
    let mut progress = crate::fs_safety::DirectoryTransferProgress::new("preparing");
    let preflight = (|| {
        progress.reset("preparing", None, None, &mut observer)?;
        let source_root_metadata =
            fs::symlink_metadata(claim.current_path()).map_err(AtomicMoveError::Io)?;
        if source_root_metadata.file_type().is_symlink()
            || cloud_metadata::unsupported_reparse(claim.current_path(), &source_root_metadata)
            || !source_root_metadata.is_dir()
        {
            return Err(AtomicMoveError::ReparsePoint);
        }
        ensure_supported_windows_path_attributes(claim.current_path(), &source_root_metadata)?;
        ensure_windows_no_named_streams(claim.current_path())?;
        let source_before =
            crate::file_ops::measure_native_qa_copy_phase("content_hash_source_pre", || {
                directory_content_digest(claim.current_path(), cancel, &mut progress, &mut observer)
            })?;
        progress.finish(&mut observer)?;
        Ok(source_before)
    })();
    let source_before = match preflight {
        Ok(source_before) => source_before,
        Err(error) => return rollback_before_publish(claim, error),
    };
    if let Err(error) = progress.reset(
        "copying",
        Some(source_before.entries),
        Some(source_before.bytes),
        &mut observer,
    ) {
        return rollback_before_publish(claim, error);
    }
    if let Some(observer) = observer.as_deref_mut() {
        if let Err(error) = observer(crate::fs_safety::FileOperationEvent::Phase(
            "copying".to_string(),
        )) {
            return rollback_before_publish(claim, error);
        }
    }
    let mut staging = match StagingDirectory::create(&target_parent, target_name) {
        Ok(staging) => staging,
        Err(error) => {
            return match claim.rollback_to_original() {
                Ok(()) => Err(error),
                Err(rollback) => Err(AtomicMoveError::SourceClaimRollbackFailed(
                    rollback.to_string(),
                )),
            };
        }
    };
    let mut target_committed = false;
    let result = (|| {
        crate::file_ops::measure_native_qa_copy_phase("directory_copy_and_traversal", || {
            copy_directory_contents(
                claim.current_path(),
                &staging.path,
                0,
                cancel,
                &mut progress,
                &mut observer,
                true,
            )
        })?;
        #[cfg(any(test, feature = "native-qa"))]
        if super::atomic_move::test_faults::take_fault(
            super::atomic_move::test_faults::AtomicFaultPoint::MutateDirectorySourceSameSizeAfterCopy,
        ) {
            mutate_first_tree_file_same_size_for_qa(claim.current_path())?;
        }
        copy_windows_directory_metadata(claim.current_path(), &staging.path)?;
        progress.finish(&mut observer)?;
        progress.reset(
            "verify_source",
            Some(source_before.entries),
            Some(source_before.bytes),
            &mut observer,
        )?;
        let source_after =
            crate::file_ops::measure_native_qa_copy_phase("content_hash_source_post", || {
                directory_content_digest(claim.current_path(), cancel, &mut progress, &mut observer)
            })?;
        progress.finish(&mut observer)?;
        #[cfg(any(test, feature = "native-qa"))]
        if super::atomic_move::test_faults::take_fault(
            super::atomic_move::test_faults::AtomicFaultPoint::TamperDirectoryStagingSameSizeBeforeVerify,
        ) {
            mutate_first_tree_file_same_size_for_qa(&staging.path)?;
        }
        progress.reset(
            "verify_staging",
            Some(source_before.entries),
            Some(source_before.bytes),
            &mut observer,
        )?;
        let staged =
            crate::file_ops::measure_native_qa_copy_phase("content_hash_staging_tree", || {
                directory_content_digest(&staging.path, cancel, &mut progress, &mut observer)
            })?;
        progress.finish(&mut observer)?;
        if source_before.hash != source_after.hash || source_before.hash != staged.hash {
            return Err(AtomicMoveError::CopyVerificationFailed);
        }
        claim
            .verify_current_identity(cancel)
            .map_err(map_claim_error)?;
        target_parent
            .ensure_unchanged()
            .map_err(map_directory_error)?;
        let staged_identity =
            identity::capture_identity(&staging.path, cancel).map_err(map_identity_error)?;
        progress.reset("publishing", None, None, &mut observer)?;
        let published = crate::file_ops::measure_native_qa_copy_phase("commit_publish", || {
            publish_staged_directory(
                &staging,
                &target_parent,
                target_name,
                &staged_identity,
                cancel,
            )
        })?;
        target_committed = true;
        staging.published = true;
        if let Some(observer) = observer.as_deref_mut() {
            observer(crate::fs_safety::FileOperationEvent::Phase(
                "target_committed".to_string(),
            ))?;
        }
        #[cfg(any(test, feature = "native-qa"))]
        if super::atomic_move::test_faults::take_fault(
            super::atomic_move::test_faults::AtomicFaultPoint::TargetDurability,
        ) {
            return Err(AtomicMoveError::TargetCommittedDurabilityUnknown);
        }
        target_parent
            .sync()
            .map_err(|_| AtomicMoveError::TargetCommittedDurabilityUnknown)?;
        progress.reset(
            "verify_target",
            Some(source_before.entries),
            Some(source_before.bytes),
            &mut observer,
        )?;
        let target_digest =
            crate::file_ops::measure_native_qa_copy_phase("content_hash_published_target", || {
                directory_content_digest(
                    &target_parent.path().join(target_name),
                    cancel,
                    &mut progress,
                    &mut observer,
                )
                .map_err(|_| AtomicMoveError::TargetCommittedIdentityMismatch)
            })?;
        progress.finish(&mut observer)?;
        if target_digest.hash != source_before.hash {
            return Err(AtomicMoveError::TargetCommittedIdentityMismatch);
        }
        super::PublishedObjectReceipt::emit(
            &mut observer,
            published,
            super::AtomicMoveMethod::CrossVolumeCopyCommit,
            true,
        )?;
        claim
            .verify_current_identity(cancel)
            .map_err(|_| AtomicMoveError::TargetCommittedIdentityMismatch)?;
        claim
            .sync()
            .map_err(|_| AtomicMoveError::TargetCommittedDurabilityUnknown)?;
        progress.reset(
            "source_retirement",
            Some(source_before.entries),
            Some(source_before.bytes),
            &mut observer,
        )?;
        if let Some(observer) = observer.as_deref_mut() {
            observer(crate::fs_safety::FileOperationEvent::Phase(
                "source_cleanup_pending".to_string(),
            ))?;
        }
        #[cfg(any(test, feature = "native-qa"))]
        source_claim::run_claim_test_hook(
            source_claim::ClaimTestPoint::AfterTargetCommitBeforeSourceCleanup,
            claim.original_path(),
            claim.current_path(),
        );
        #[cfg(any(test, feature = "native-qa"))]
        if super::atomic_move::test_faults::take_fault(
            super::atomic_move::test_faults::AtomicFaultPoint::SourceCleanup,
        ) {
            return Err(AtomicMoveError::TargetCommittedSourceCleanupPending);
        }
        if is_cancelled(cancel) {
            // The target is already durable. Restore the claimed source
            // pathname when no source entry has been retired yet, and
            // report a recoverable post-commit state instead of success.
            claim
                .rollback_to_original()
                .map_err(|_| AtomicMoveError::TargetCommittedSourceCleanupPending)?;
            claim
                .sync_original_parent()
                .map_err(|_| AtomicMoveError::TargetCommittedSourceCleanupPending)?;
            return Err(AtomicMoveError::TargetCommittedSourceCleanupPending);
        }
        let target_identity = crate::fs_safety::DirectoryIdentity {
            volume_id: staging.root_volume_id.clone(),
            file_id: staging.root_file_id.clone(),
        };
        retire_claimed_directory_verified_against_target(
            claim,
            &target_parent,
            target_name,
            &target_identity,
            cancel,
            &mut progress,
            &mut observer,
        )
        .map_err(|error| {
            AtomicMoveError::TargetCommittedSourceDeleteFailed(format!(
                "source_cleanup_pending: {error}"
            ))
        })?;
        claim
            .sync_current_parent()
            .map_err(|_| AtomicMoveError::TargetCommittedSourceCleanupPending)?;
        progress.finish(&mut observer)?;
        if let Some(observer) = observer.as_deref_mut() {
            observer(crate::fs_safety::FileOperationEvent::Phase(
                "completed".to_string(),
            ))?;
        }
        Ok(())
    })();

    if result.is_err() && !target_committed {
        if let Err(error) = claim.rollback_to_original() {
            return Err(AtomicMoveError::SourceClaimRollbackFailed(
                error.to_string(),
            ));
        }
    }
    if let Err(error) = result {
        if error.is_post_commit() {
            staging.published = true;
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(windows)]
fn copy_directory_source_preserving_path(
    source: &std::path::Path,
    source_guard: &VerifiedDirectory,
    target_parent: VerifiedDirectory,
    target_name: &std::ffi::OsStr,
    cancel: Option<&AtomicBool>,
    mut observer: Option<&mut crate::fs_safety::PhaseObserver<'_>>,
) -> Result<(), AtomicMoveError> {
    let mut progress = crate::fs_safety::DirectoryTransferProgress::new("preparing");
    let legacy_source_pre = if windows_directory_full_file_identity_for_qa() {
        progress.reset("preparing", None, None, &mut observer)?;
        let digest =
            crate::file_ops::measure_native_qa_copy_phase("content_hash_source_pre", || {
                directory_content_digest(source, cancel, &mut progress, &mut observer)
            })?;
        progress.finish(&mut observer)?;
        Some(digest)
    } else {
        None
    };
    progress.reset("copying", None, None, &mut observer)?;
    if let Some(observer) = observer.as_deref_mut() {
        observer(crate::fs_safety::FileOperationEvent::Phase(
            "copying".to_string(),
        ))?;
    }
    let mut staging = StagingDirectory::create(&target_parent, target_name)?;
    crate::file_ops::measure_native_qa_copy_phase("directory_copy_and_traversal", || {
        copy_directory_contents(
            source,
            &staging.path,
            0,
            cancel,
            &mut progress,
            &mut observer,
            false,
        )
    })?;
    #[cfg(any(test, feature = "native-qa"))]
    if super::atomic_move::test_faults::take_fault(
        super::atomic_move::test_faults::AtomicFaultPoint::MutateDirectorySourceSameSizeAfterCopy,
    ) {
        mutate_first_tree_file_same_size_for_qa(source)?;
    }
    copy_windows_directory_metadata(source, &staging.path)?;
    progress.finish(&mut observer)?;

    #[cfg(any(test, feature = "native-qa"))]
    if super::atomic_move::test_faults::take_fault(
        super::atomic_move::test_faults::AtomicFaultPoint::TamperDirectoryStagingSameSizeBeforeVerify,
    ) {
        mutate_first_tree_file_same_size_for_qa(&staging.path)?;
    }
    progress.reset("verify_staging", None, None, &mut observer)?;
    let staged =
        crate::file_ops::measure_native_qa_copy_phase("content_hash_staging_tree", || {
            directory_content_digest(&staging.path, cancel, &mut progress, &mut observer)
        })?;
    progress.finish(&mut observer)?;
    // Check the source after staging verification so source changes that
    // happen while the staged tree is being read also fail before publish.
    progress.reset("verify_source", None, None, &mut observer)?;
    let source_after =
        crate::file_ops::measure_native_qa_copy_phase("content_hash_source_post", || {
            directory_content_digest(source, cancel, &mut progress, &mut observer)
        })?;
    progress.finish(&mut observer)?;
    if source_after.hash != staged.hash
        || legacy_source_pre.as_ref().is_some_and(|before| {
            before.hash != source_after.hash || before.bytes != source_after.bytes
        })
    {
        return Err(AtomicMoveError::CopyVerificationFailed);
    }
    source_guard
        .ensure_unchanged()
        .map_err(map_directory_error)?;
    target_parent
        .ensure_unchanged()
        .map_err(map_directory_error)?;
    if is_cancelled(cancel) {
        return Err(AtomicMoveError::Cancelled);
    }
    let staged_identity = identity::capture_namespace_identity_only(&staging.path, cancel)
        .map_err(map_identity_error)?;
    progress.reset("publishing", None, None, &mut observer)?;
    let published = crate::file_ops::measure_native_qa_copy_phase("commit_publish", || {
        publish_staged_directory(
            &staging,
            &target_parent,
            target_name,
            &staged_identity,
            cancel,
        )
    })?;
    staging.published = true;
    if let Some(observer) = observer.as_deref_mut() {
        observer(crate::fs_safety::FileOperationEvent::Phase(
            "target_committed".to_string(),
        ))?;
    }
    if windows_directory_full_file_identity_for_qa() {
        progress.reset("verify_target", None, None, &mut observer)?;
        let target_identity =
            crate::file_ops::measure_native_qa_copy_phase("content_hash_published_target", || {
                directory_content_digest(
                    &target_parent.path().join(target_name),
                    cancel,
                    &mut progress,
                    &mut observer,
                )
                .map_err(|_| AtomicMoveError::TargetCommittedIdentityMismatch)
            })?;
        progress.finish(&mut observer)?;
        if source_after.hash != target_identity.hash {
            return Err(AtomicMoveError::TargetCommittedIdentityMismatch);
        }
    }
    super::PublishedObjectReceipt::emit(
        &mut observer,
        published,
        super::AtomicMoveMethod::CrossVolumeCopyCommit,
        true,
    )?;
    if let Some(observer) = observer {
        observer(crate::fs_safety::FileOperationEvent::Phase(
            "completed".to_string(),
        ))?;
    }
    Ok(())
}

#[cfg(windows)]
fn copy_regular_file(
    source: &std::path::Path,
    target: &std::path::Path,
    cancel: Option<&AtomicBool>,
    progress: &mut crate::fs_safety::DirectoryTransferProgress,
    observer: &mut Option<&mut crate::fs_safety::PhaseObserver<'_>>,
    sync_each_file: bool,
) -> Result<u64, AtomicMoveError> {
    let mut reader = cloud_metadata::open_transfer_content(source).map_err(AtomicMoveError::Io)?;
    let mut writer = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(map_create_error)?;
    copy_file_handle_to_target(
        &mut reader,
        &mut writer,
        CopyFileContext {
            source,
            target,
            expected: None,
            checkpoint: None,
            sync_each_file,
        },
        cancel,
        progress,
        observer,
    )?;
    let size = writer.metadata().map_err(AtomicMoveError::Io)?.len();
    Ok(size)
}

#[cfg(windows)]
struct CopyFileContext<'a> {
    checkpoint: Option<(&'a mut checkpoint::Session, &'a mut bool)>,
    source: &'a std::path::Path,
    target: &'a std::path::Path,
    expected: Option<&'a identity::ExpectedFileIdentity>,
    sync_each_file: bool,
}

#[cfg(windows)]
fn copy_file_handle_to_target(
    reader: &mut File,
    writer: &mut File,
    mut context: CopyFileContext<'_>,
    cancel: Option<&AtomicBool>,
    progress: &mut crate::fs_safety::DirectoryTransferProgress,
    observer: &mut Option<&mut crate::fs_safety::PhaseObserver<'_>>,
) -> Result<Option<String>, AtomicMoveError> {
    use crate::file_ops::measure_native_qa_copy_phase;
    use std::{io::Seek, io::SeekFrom, os::windows::fs::MetadataExt};

    if is_cancelled(cancel) {
        return Err(AtomicMoveError::Cancelled);
    }
    ensure_windows_no_named_streams(context.source)?;
    let source_metadata = reader.metadata().map_err(AtomicMoveError::Io)?;
    if !source_metadata.is_file()
        || cloud_metadata::unsupported_reparse_handle(reader).map_err(AtomicMoveError::Io)?
    {
        return Err(AtomicMoveError::ReparsePoint);
    }
    ensure_supported_windows_handle_attributes(reader)?;
    let source_before =
        identity::capture_namespace_identity_from_handle(reader, context.source, cancel)
            .map_err(map_identity_error)?;
    let source_path_before = identity::capture_namespace_identity_only(context.source, cancel)
        .map_err(map_identity_error)?;
    if !identity::identity_matches(&source_before, &source_path_before)
        || context.expected.is_some_and(|expected| {
            !identity::identity_matches(&without_content_identity(expected.clone()), &source_before)
        })
    {
        return Err(AtomicMoveError::SourceChanged);
    }

    let legacy_full_identity = windows_directory_full_file_identity_for_qa();
    let legacy_source_before = if legacy_full_identity {
        Some(crate::file_ops::measure_native_qa_copy_phase(
            "directory_file_identity_before",
            || {
                identity::capture_identity_from_handle(reader, context.source, cancel)
                    .map_err(map_identity_error)
            },
        )?)
    } else {
        None
    };
    if legacy_full_identity {
        let legacy_path_before = crate::file_ops::measure_native_qa_copy_phase(
            "directory_file_path_identity_before",
            || identity::capture_identity(context.source, cancel).map_err(map_identity_error),
        )?;
        if !identity::identity_matches(
            legacy_source_before
                .as_ref()
                .expect("legacy source identity"),
            &legacy_path_before,
        ) {
            return Err(AtomicMoveError::SourceChanged);
        }
        reader
            .seek(SeekFrom::Start(0))
            .map_err(AtomicMoveError::Io)?;
    }

    let mut hasher = (context.expected.is_some() || legacy_full_identity).then(|| {
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"file\0");
        hasher.update(&source_before.size.to_le_bytes());
        hasher
    });
    let mut copied = 0_u64;
    if let Some((session, _)) = context.checkpoint.as_mut() {
        copied = measure_native_qa_copy_phase("checkpoint_recheck", || {
            session.recheck(
                reader,
                writer,
                hasher.as_mut().ok_or(AtomicMoveError::UnsafePath)?,
                cancel,
            )
        })?;
    }
    let mut buffer = measure_native_qa_copy_phase("directory_file_buffer", || {
        vec![0_u8; windows_copy_buffer_size(source_before.size)]
    });
    let state_handle = reader.try_clone().map_err(AtomicMoveError::Io)?;
    cloud_metadata::with_transfer_content_read(&state_handle, || {
        crate::file_ops::measure_native_qa_copy_phase("directory_file_stream_copy", || {
            loop {
                if is_cancelled(cancel) {
                    return Err(AtomicMoveError::Cancelled);
                }
                // Read and write timings are subsets of directory_file_stream_copy.
                let read = measure_native_qa_copy_phase("directory_file_read", || {
                    reader.read(&mut buffer)
                })
                .map_err(AtomicMoveError::Io)?;
                if read == 0 {
                    break;
                }
                measure_native_qa_copy_phase("directory_file_write", || {
                    writer.write_all(&buffer[..read])
                })
                .map_err(AtomicMoveError::Io)?;
                if let Some(hasher) = hasher.as_mut() {
                    hasher.update(&buffer[..read]);
                }
                copied = copied.saturating_add(read as u64);
                if let Some((session, retained)) = context.checkpoint.as_mut() {
                    session.record(
                        writer,
                        copied,
                        hasher.as_ref().ok_or(AtomicMoveError::UnsafePath)?,
                        observer,
                        retained,
                    )?;
                }
                progress.record_bytes(context.source, read as u64, observer)?;
                #[cfg(any(test, feature = "native-qa"))]
                if copied < source_before.size
                    && super::atomic_move::test_faults::take_fault(
                        super::atomic_move::test_faults::AtomicFaultPoint::MutateCopySourceDuringStream,
                    )
                {
                    mutate_file_last_byte_for_qa(context.source)?;
                }
                #[cfg(any(test, feature = "native-qa"))]
                if super::atomic_move::test_faults::take_fault(
                    super::atomic_move::test_faults::AtomicFaultPoint::OutOfSpaceDuringCopy,
                ) {
                    return Err(AtomicMoveError::Io(io::Error::other(
                        "injected_out_of_space_during_copy",
                    )));
                }
            }
            Ok(())
        })
    })?;
    sync_legacy_copy_flush_for_qa(writer)?;
    let hash = hasher.map(|hasher| hasher.finalize().to_hex().to_string());
    if copied != source_before.size
        || context
            .expected
            .and_then(|expected| expected.full_hash.as_deref())
            .is_some_and(|expected_hash| hash.as_deref() != Some(expected_hash))
    {
        return Err(AtomicMoveError::CopyVerificationFailed);
    }
    measure_native_qa_copy_phase("directory_file_metadata", || {
        let times = std::fs::FileTimes::new()
            .set_accessed(source_metadata.accessed().map_err(AtomicMoveError::Io)?)
            .set_modified(source_metadata.modified().map_err(AtomicMoveError::Io)?);
        writer.set_times(times).map_err(AtomicMoveError::Io)?;
        writer
            .set_permissions(source_metadata.permissions())
            .map_err(AtomicMoveError::Io)?;
        set_windows_copy_attributes(context.target, source_metadata.file_attributes())
    })?;
    sync_legacy_copy_flush_for_qa(writer)?;
    if context.sync_each_file || legacy_full_identity {
        crate::file_ops::measure_native_qa_copy_phase("directory_file_sync", || {
            writer.sync_all().map_err(AtomicMoveError::Io)
        })?;
    }

    let source_after =
        identity::capture_namespace_identity_from_handle(reader, context.source, cancel)
            .map_err(map_identity_error)?;
    let source_path_after = identity::capture_namespace_identity_only(context.source, cancel)
        .map_err(map_identity_error)?;
    if !identity::identity_matches(&source_before, &source_after)
        || !identity::identity_matches(&source_before, &source_path_after)
    {
        return Err(AtomicMoveError::SourceChanged);
    }
    if let Some(before) = legacy_source_before {
        let after =
            crate::file_ops::measure_native_qa_copy_phase("directory_file_identity_after", || {
                identity::capture_identity_from_handle(reader, context.source, cancel)
                    .map_err(map_identity_error)
            })?;
        let path_after = crate::file_ops::measure_native_qa_copy_phase(
            "directory_file_path_identity_after",
            || identity::capture_identity(context.source, cancel).map_err(map_identity_error),
        )?;
        if !identity::content_identity_matches(&before, &after)
            || !identity::identity_matches(&after, &path_after)
        {
            return Err(AtomicMoveError::SourceChanged);
        }
        let target_identity = crate::file_ops::measure_native_qa_copy_phase(
            "directory_file_target_identity",
            || identity::capture_identity(context.target, cancel).map_err(map_identity_error),
        )?;
        if !identity::content_identity_matches(&after, &target_identity) {
            return Err(AtomicMoveError::CopyVerificationFailed);
        }
    }

    let target_handle_identity =
        identity::capture_namespace_identity_from_handle(writer, context.target, cancel)
            .map_err(map_identity_error)?;
    let target_path_identity = identity::capture_namespace_identity_only(context.target, cancel)
        .map_err(map_identity_error)?;
    if target_handle_identity.size != copied
        || !identity::identity_matches(&target_handle_identity, &target_path_identity)
    {
        return Err(AtomicMoveError::CopyVerificationFailed);
    }
    Ok(hash)
}

#[cfg(any(test, feature = "native-qa"))]
#[cfg(windows)]
fn mutate_first_tree_file_same_size_for_qa(root: &std::path::Path) -> Result<(), AtomicMoveError> {
    fn find_file(root: &std::path::Path) -> Result<Option<PathBuf>, AtomicMoveError> {
        for entry in fs::read_dir(root).map_err(AtomicMoveError::Io)? {
            let path = entry.map_err(AtomicMoveError::Io)?.path();
            let metadata = fs::symlink_metadata(&path).map_err(AtomicMoveError::Io)?;
            if metadata_is_reparse_point(&metadata) || metadata.file_type().is_symlink() {
                continue;
            }
            if metadata.is_file() {
                return Ok(Some(path));
            }
            if metadata.is_dir() {
                if let Some(path) = find_file(&path)? {
                    return Ok(Some(path));
                }
            }
        }
        Ok(None)
    }

    let path = find_file(root)?.ok_or_else(|| {
        AtomicMoveError::Io(io::Error::other("native_qa_tree_has_no_mutable_file"))
    })?;
    let mut bytes = fs::read(&path).map_err(AtomicMoveError::Io)?;
    let first = bytes
        .first_mut()
        .ok_or_else(|| AtomicMoveError::Io(io::Error::other("native_qa_tree_file_is_empty")))?;
    *first ^= 1;
    fs::write(path, bytes).map_err(AtomicMoveError::Io)
}

#[cfg(any(test, feature = "native-qa"))]
#[cfg(windows)]
fn mutate_file_last_byte_for_qa(path: &std::path::Path) -> Result<(), AtomicMoveError> {
    use std::io::{Seek, SeekFrom};

    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(AtomicMoveError::Io)?;
    file.seek(SeekFrom::End(-1)).map_err(AtomicMoveError::Io)?;
    let mut byte = [0_u8; 1];
    file.read_exact(&mut byte).map_err(AtomicMoveError::Io)?;
    byte[0] ^= 1;
    file.seek(SeekFrom::End(-1)).map_err(AtomicMoveError::Io)?;
    file.write_all(&byte).map_err(AtomicMoveError::Io)
}

#[cfg(windows)]
struct StagingDirectory {
    path: PathBuf,
    root_volume_id: String,
    root_file_id: String,
    published: bool,
}

#[cfg(windows)]
impl StagingDirectory {
    fn create(
        parent: &VerifiedDirectory,
        _target_name: &std::ffi::OsStr,
    ) -> Result<Self, AtomicMoveError> {
        parent.ensure_unchanged().map_err(map_directory_error)?;
        for _ in 0..4 {
            let name = OsString::from(format!(".fylura-stage-{}", uuid::Uuid::new_v4()));
            // The creating handle owns the identity. Reopening the name alone
            // must never confer cleanup or publication rights on a replacement.
            match parent.create_child_directory(&name) {
                Ok(verified) => {
                    let stage = Self {
                        path: verified.path().to_owned(),
                        root_volume_id: verified.identity().volume_id.clone(),
                        root_file_id: verified.identity().file_id.clone(),
                        published: false,
                    };
                    parent.ensure_unchanged().map_err(map_directory_error)?;
                    verified.ensure_unchanged().map_err(map_directory_error)?;
                    return Ok(stage);
                }
                Err(super::PathGuardError::Io(error))
                    if error.kind() == io::ErrorKind::AlreadyExists =>
                {
                    continue
                }
                Err(error) => return Err(map_directory_error(error)),
            }
        }
        Err(AtomicMoveError::Io(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "staging directory name collision",
        )))
    }
}

#[cfg(windows)]
impl Drop for StagingDirectory {
    fn drop(&mut self) {
        if !self.published {
            let _ = remove_owned_staging_tree(
                &self.path,
                Some((&self.root_volume_id, &self.root_file_id)),
            );
        }
    }
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn copy_directory_contents(
    source: &std::path::Path,
    target: &std::path::Path,
    depth: usize,
    cancel: Option<&AtomicBool>,
    progress: &mut crate::fs_safety::DirectoryTransferProgress,
    observer: &mut Option<&mut crate::fs_safety::PhaseObserver<'_>>,
    sync_each_file: bool,
) -> Result<(), AtomicMoveError> {
    const MAX_DEPTH: usize = 64;
    if depth >= MAX_DEPTH {
        return Err(AtomicMoveError::DirectoryTreeLimitExceeded);
    }
    let source_directory = VerifiedDirectory::open_existing(source).map_err(map_directory_error)?;
    for entry in fs::read_dir(source).map_err(AtomicMoveError::Io)? {
        let entry = entry.map_err(AtomicMoveError::Io)?;
        if is_cancelled(cancel) {
            return Err(AtomicMoveError::Cancelled);
        }
        let name = entry.file_name();
        let source_child = entry.path();
        let target_child = target.join(&name);
        let metadata = fs::symlink_metadata(&source_child).map_err(AtomicMoveError::Io)?;
        if metadata.file_type().is_symlink()
            || cloud_metadata::unsupported_reparse(&source_child, &metadata)
        {
            return Err(AtomicMoveError::ReparsePoint);
        }
        ensure_supported_windows_path_attributes(&source_child, &metadata)?;
        ensure_windows_no_named_streams(&source_child)?;
        if metadata.is_dir() {
            fs::create_dir(&target_child).map_err(map_create_error)?;
            copy_directory_contents(
                &source_child,
                &target_child,
                depth + 1,
                cancel,
                progress,
                observer,
                sync_each_file,
            )?;
            copy_windows_directory_metadata(&source_child, &target_child)?;
            if sync_each_file {
                VerifiedDirectory::open_existing(&target_child)
                    .map_err(map_directory_error)?
                    .sync()
                    .map_err(AtomicMoveError::Io)?;
            }
        } else if metadata.is_file() {
            copy_regular_file(
                &source_child,
                &target_child,
                cancel,
                progress,
                observer,
                sync_each_file,
            )?;
        } else {
            return Err(AtomicMoveError::UnsafePath);
        }
        progress.record_item(&source_child, observer)?;
        #[cfg(any(test, feature = "native-qa"))]
        if super::atomic_move::test_faults::take_fault(
            super::atomic_move::test_faults::AtomicFaultPoint::CancelDirectoryCopyAfterEntry,
        ) {
            return Err(AtomicMoveError::Cancelled);
        }
    }
    source_directory
        .ensure_unchanged()
        .map_err(map_directory_error)?;
    Ok(())
}

#[cfg(windows)]
fn copy_windows_directory_metadata(
    source: &std::path::Path,
    target: &std::path::Path,
) -> Result<(), AtomicMoveError> {
    use std::os::windows::fs::MetadataExt;
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{GetLastError, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES, OPEN_EXISTING, SYNCHRONIZE,
        },
    };

    let source_metadata = fs::symlink_metadata(source).map_err(AtomicMoveError::Io)?;
    if !source_metadata.is_dir() || cloud_metadata::unsupported_reparse(source, &source_metadata) {
        return Err(AtomicMoveError::ReparsePoint);
    }
    ensure_supported_windows_path_attributes(source, &source_metadata)?;
    ensure_windows_no_named_streams(source)?;

    let wide = source_claim::windows_wide_path(target);
    let raw = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES | SYNCHRONIZE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if raw == INVALID_HANDLE_VALUE {
        return Err(AtomicMoveError::Io(io::Error::from_raw_os_error(
            unsafe { GetLastError() } as i32,
        )));
    }
    let target_handle = unsafe { File::from(OwnedHandle::from_raw_handle(raw)) };
    let target_metadata = target_handle.metadata().map_err(AtomicMoveError::Io)?;
    if !target_metadata.is_dir()
        || cloud_metadata::unsupported_reparse_handle(&target_handle)
            .map_err(AtomicMoveError::Io)?
    {
        return Err(AtomicMoveError::ReparsePoint);
    }
    let times = std::fs::FileTimes::new()
        .set_accessed(source_metadata.accessed().map_err(AtomicMoveError::Io)?)
        .set_modified(source_metadata.modified().map_err(AtomicMoveError::Io)?);
    target_handle
        .set_times(times)
        .map_err(AtomicMoveError::Io)?;
    set_windows_copy_attributes(target, source_metadata.file_attributes())?;
    Ok(())
}

#[cfg(windows)]
fn ensure_supported_windows_file_attributes(
    metadata: &std::fs::Metadata,
    cloud_layout: bool,
) -> Result<(), AtomicMoveError> {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_DEVICE, FILE_ATTRIBUTE_EA, FILE_ATTRIBUTE_ENCRYPTED,
        FILE_ATTRIBUTE_INTEGRITY_STREAM, FILE_ATTRIBUTE_NO_SCRUB_DATA, FILE_ATTRIBUTE_OFFLINE,
        FILE_ATTRIBUTE_PINNED, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
        FILE_ATTRIBUTE_SPARSE_FILE, FILE_ATTRIBUTE_TEMPORARY, FILE_ATTRIBUTE_UNPINNED,
        FILE_ATTRIBUTE_VIRTUAL,
    };
    // The compressed bit describes storage layout. Copying the ordinary
    // logical byte stream to a destination that does not support NTFS
    // compression is still lossless, so do not block it. The target follows
    // the destination volume's default storage policy.
    let unsupported = FILE_ATTRIBUTE_DEVICE
        | FILE_ATTRIBUTE_EA
        | FILE_ATTRIBUTE_ENCRYPTED
        | FILE_ATTRIBUTE_INTEGRITY_STREAM
        | FILE_ATTRIBUTE_NO_SCRUB_DATA
        | FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_TEMPORARY
        | FILE_ATTRIBUTE_VIRTUAL
        | if cloud_layout {
            0
        } else {
            FILE_ATTRIBUTE_PINNED | FILE_ATTRIBUTE_UNPINNED | FILE_ATTRIBUTE_SPARSE_FILE
        };
    let attributes = metadata.file_attributes();
    if attributes & unsupported != 0 {
        let kind = if attributes & FILE_ATTRIBUTE_ENCRYPTED != 0 {
            "encrypted_file"
        } else if attributes & FILE_ATTRIBUTE_INTEGRITY_STREAM != 0 {
            "integrity_stream"
        } else if attributes
            & (FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_PINNED
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
                | FILE_ATTRIBUTE_RECALL_ON_OPEN
                | FILE_ATTRIBUTE_UNPINNED
                | FILE_ATTRIBUTE_VIRTUAL)
            != 0
        {
            "provider_placeholder"
        } else if attributes & FILE_ATTRIBUTE_SPARSE_FILE != 0 {
            "sparse_file"
        } else if attributes & FILE_ATTRIBUTE_EA != 0 {
            "extended_attributes"
        } else if attributes & FILE_ATTRIBUTE_NO_SCRUB_DATA != 0 {
            "no_scrub_data"
        } else if attributes & FILE_ATTRIBUTE_TEMPORARY != 0 {
            "temporary_file"
        } else {
            "unsupported_file_type"
        };
        return Err(AtomicMoveError::WindowsSpecialMetadataUnsupported(kind));
    }
    Ok(())
}

#[cfg(windows)]
fn ensure_supported_windows_path_attributes(
    path: &std::path::Path,
    metadata: &std::fs::Metadata,
) -> Result<(), AtomicMoveError> {
    let cloud =
        metadata_is_reparse_point(metadata) && !cloud_metadata::unsupported_reparse(path, metadata);
    ensure_supported_windows_file_attributes(metadata, cloud)
}

#[cfg(windows)]
fn ensure_supported_windows_handle_attributes(file: &File) -> Result<(), AtomicMoveError> {
    let metadata = file.metadata().map_err(AtomicMoveError::Io)?;
    let cloud = metadata_is_reparse_point(&metadata)
        && !cloud_metadata::unsupported_reparse_handle(file).map_err(AtomicMoveError::Io)?;
    ensure_supported_windows_file_attributes(&metadata, cloud)
}

#[cfg(windows)]
fn set_windows_copy_attributes(
    path: &std::path::Path,
    source_attributes: u32,
) -> Result<(), AtomicMoveError> {
    use windows_sys::Win32::{
        Foundation::GetLastError,
        Storage::FileSystem::{
            SetFileAttributesW, FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_HIDDEN,
            FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_NOT_CONTENT_INDEXED, FILE_ATTRIBUTE_READONLY,
            FILE_ATTRIBUTE_SYSTEM,
        },
    };
    let attributes = source_attributes
        & (FILE_ATTRIBUTE_ARCHIVE
            | FILE_ATTRIBUTE_HIDDEN
            | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED
            | FILE_ATTRIBUTE_READONLY
            | FILE_ATTRIBUTE_SYSTEM);
    let attributes = if attributes == 0 {
        FILE_ATTRIBUTE_NORMAL
    } else {
        attributes
    };
    let wide = source_claim::windows_wide_path(path);
    if unsafe { SetFileAttributesW(wide.as_ptr(), attributes) } == 0 {
        return Err(AtomicMoveError::Io(io::Error::from_raw_os_error(
            unsafe { GetLastError() } as i32,
        )));
    }
    Ok(())
}

#[cfg(windows)]
struct DirectoryContentDigest {
    hash: String,
    entries: u64,
    bytes: u64,
}

#[cfg(windows)]
struct DirectoryContentDigestState {
    root: PathBuf,
    entry_count: usize,
    byte_count: u64,
    name_budget: identity::DirectoryEntryNameBudget,
    hasher: blake3::Hasher,
}

#[cfg(windows)]
fn directory_content_digest(
    root: &std::path::Path,
    cancel: Option<&AtomicBool>,
    progress: &mut crate::fs_safety::DirectoryTransferProgress,
    observer: &mut Option<&mut crate::fs_safety::PhaseObserver<'_>>,
) -> Result<DirectoryContentDigest, AtomicMoveError> {
    fn visit(
        current: &std::path::Path,
        depth: usize,
        state: &mut DirectoryContentDigestState,
        cancel: Option<&AtomicBool>,
        progress: &mut crate::fs_safety::DirectoryTransferProgress,
        observer: &mut Option<&mut crate::fs_safety::PhaseObserver<'_>>,
    ) -> Result<(), AtomicMoveError> {
        use std::os::windows::ffi::OsStrExt;
        const MAX_DEPTH: usize = 64;
        if is_cancelled(cancel) {
            return Err(AtomicMoveError::Cancelled);
        }
        if depth >= MAX_DEPTH {
            return Err(AtomicMoveError::DirectoryTreeLimitExceeded);
        }
        let verified = VerifiedDirectory::open_existing(current).map_err(map_directory_error)?;
        let relative = current
            .strip_prefix(&state.root)
            .map_err(|_| AtomicMoveError::UnsafePath)?;
        let name = relative
            .as_os_str()
            .encode_wide()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        state.hasher.update(b"directory\0");
        state.hasher.update(&(name.len() as u64).to_le_bytes());
        state.hasher.update(&name);
        let mut names = Vec::new();
        let mut reserved_name_bytes = 0usize;
        for entry in fs::read_dir(current).map_err(AtomicMoveError::Io)? {
            let name = entry.map_err(AtomicMoveError::Io)?.file_name();
            let reserved = state
                .name_budget
                .reserve(name.as_encoded_bytes().len())
                .ok_or(AtomicMoveError::DirectoryTreeLimitExceeded)?;
            if names.try_reserve(1).is_err() {
                state.name_budget.release(reserved);
                return Err(AtomicMoveError::Io(io::Error::other(
                    "directory_entry_buffer_allocation_failed",
                )));
            }
            reserved_name_bytes = reserved_name_bytes.saturating_add(reserved);
            names.push(name);
        }
        names.sort_unstable();
        for name in names {
            state.entry_count = state
                .entry_count
                .checked_add(1)
                .ok_or(AtomicMoveError::DirectoryTreeLimitExceeded)?;
            let path = current.join(name);
            let metadata = fs::symlink_metadata(&path).map_err(AtomicMoveError::Io)?;
            if metadata.file_type().is_symlink()
                || cloud_metadata::unsupported_reparse(&path, &metadata)
            {
                return Err(AtomicMoveError::ReparsePoint);
            }
            ensure_supported_windows_path_attributes(&path, &metadata)?;
            ensure_windows_no_named_streams(&path)?;
            progress.record_item(&path, observer)?;
            if metadata.is_dir() {
                visit(&path, depth + 1, state, cancel, progress, observer)?;
            } else if metadata.is_file() {
                let file =
                    cloud_metadata::open_transfer_content(&path).map_err(AtomicMoveError::Io)?;
                let handle_metadata = file.metadata().map_err(AtomicMoveError::Io)?;
                if !handle_metadata.is_file()
                    || cloud_metadata::unsupported_reparse_handle(&file)
                        .map_err(AtomicMoveError::Io)?
                {
                    return Err(AtomicMoveError::ReparsePoint);
                }
                let identity = identity::capture_identity_from_handle(&file, &path, cancel)
                    .map_err(map_identity_error)?;
                state.byte_count = state.byte_count.saturating_add(identity.size);
                progress.record_bytes(&path, identity.size, observer)?;
                let name = path
                    .strip_prefix(&state.root)
                    .map_err(|_| AtomicMoveError::UnsafePath)?
                    .as_os_str()
                    .encode_wide()
                    .flat_map(u16::to_le_bytes)
                    .collect::<Vec<_>>();
                state.hasher.update(b"file\0");
                state.hasher.update(&(name.len() as u64).to_le_bytes());
                state.hasher.update(&name);
                state.hasher.update(&identity.size.to_le_bytes());
                state
                    .hasher
                    .update(identity.full_hash.as_deref().unwrap_or_default().as_bytes());
            } else {
                return Err(AtomicMoveError::UnsafePath);
            }
        }
        verified.ensure_unchanged().map_err(map_directory_error)?;
        state.name_budget.release(reserved_name_bytes);
        Ok(())
    }

    let mut state = DirectoryContentDigestState {
        root: root.to_path_buf(),
        entry_count: 0,
        byte_count: 0,
        name_budget: identity::DirectoryEntryNameBudget::default(),
        hasher: blake3::Hasher::new(),
    };
    visit(root, 0, &mut state, cancel, progress, observer)?;
    Ok(DirectoryContentDigest {
        hash: state.hasher.finalize().to_hex().to_string(),
        entries: state.entry_count as u64,
        bytes: state.byte_count,
    })
}

/// Retires a cross-volume directory claim only after comparing each source
/// file with the already published target while holding no-write handles on
/// both entries. Directory handles are opened relative to their verified
/// parent handles, and reparse points and special entries fail closed.
#[cfg(windows)]
fn retire_claimed_directory_verified_against_target(
    claim: &mut SourceClaim,
    target_parent: &VerifiedDirectory,
    target_name: &std::ffi::OsStr,
    expected_target: &super::verified_directory::DirectoryIdentity,
    cancel: Option<&AtomicBool>,
    progress: &mut crate::fs_safety::DirectoryTransferProgress,
    observer: &mut Option<&mut crate::fs_safety::PhaseObserver<'_>>,
) -> Result<(), AtomicMoveError> {
    let source_path = claim.current_path().to_path_buf();
    let root_metadata = fs::symlink_metadata(&source_path).map_err(AtomicMoveError::Io)?;
    ensure_supported_windows_path_attributes(&source_path, &root_metadata)?;
    ensure_windows_no_named_streams(&source_path)?;
    let source_root = open_windows_directory_path_for_retirement(&source_path)?;
    let source_identity = windows_handle_directory_identity(&source_root)?;
    let expected_source = claim.actual_identity();
    if source_identity.volume_id
        != expected_source
            .platform_volume_id
            .as_deref()
            .unwrap_or_default()
        || source_identity.file_id
            != expected_source
                .platform_file_id
                .as_deref()
                .unwrap_or_default()
    {
        return Err(AtomicMoveError::TargetCommittedIdentityMismatch);
    }
    let source_path_identity = identity::capture_namespace_identity_only(&source_path, cancel)
        .map_err(map_identity_error)?;
    if source_path_identity.platform_volume_id.as_deref()
        != Some(source_identity.volume_id.as_str())
        || source_path_identity.platform_file_id.as_deref()
            != Some(source_identity.file_id.as_str())
    {
        return Err(AtomicMoveError::TargetCommittedIdentityMismatch);
    }

    let target_root =
        open_windows_child_for_tree(target_parent.handle(), target_name, true, false)?;
    if windows_handle_directory_identity(&target_root)? != *expected_target {
        return Err(AtomicMoveError::TargetCommittedIdentityMismatch);
    }
    let target_path = target_parent.path().join(target_name);
    {
        let mut context = DirectoryRetirementContext {
            deletion_parent: target_parent,
            cancel,
            name_budget: identity::DirectoryEntryNameBudget::default(),
        };
        let location = DirectoryRetirementLocation {
            source_parent_handle: &source_root,
            source_parent_path: &source_path,
            target_parent_handle: &target_root,
            target_parent_path: &target_path,
        };
        retire_directory_entries_verified(&location, 0, &mut context, progress, observer)?;
    }
    // Windows can defer namespace removal while a directory handle still
    // references the claimed root. Close both traversal handles before
    // retiring the root claim so a successful Move cannot leave a hidden
    // source tree behind after all verified children were removed.
    drop(source_root);
    drop(target_root);
    claim.delete_claim().map_err(map_claim_error)?;
    Ok(())
}

#[cfg(windows)]
struct DirectoryRetirementContext<'a> {
    deletion_parent: &'a VerifiedDirectory,
    cancel: Option<&'a AtomicBool>,
    name_budget: identity::DirectoryEntryNameBudget,
}

#[cfg(windows)]
struct DirectoryRetirementLocation<'a> {
    source_parent_handle: &'a File,
    source_parent_path: &'a std::path::Path,
    target_parent_handle: &'a File,
    target_parent_path: &'a std::path::Path,
}

#[cfg(windows)]
fn retire_directory_entries_verified(
    location: &DirectoryRetirementLocation<'_>,
    depth: usize,
    context: &mut DirectoryRetirementContext<'_>,
    progress: &mut crate::fs_safety::DirectoryTransferProgress,
    observer: &mut Option<&mut crate::fs_safety::PhaseObserver<'_>>,
) -> Result<(), AtomicMoveError> {
    const MAX_DEPTH: usize = 64;
    if depth >= MAX_DEPTH {
        return Err(AtomicMoveError::DirectoryTreeLimitExceeded);
    }
    if is_cancelled(context.cancel) {
        return Err(AtomicMoveError::TargetCommittedSourceCleanupPending);
    }
    let mut names = Vec::new();
    let mut reserved_name_bytes = 0usize;
    for entry in fs::read_dir(location.source_parent_path).map_err(AtomicMoveError::Io)? {
        let name = entry.map_err(AtomicMoveError::Io)?.file_name();
        let reserved = context
            .name_budget
            .reserve(name.as_encoded_bytes().len())
            .ok_or(AtomicMoveError::DirectoryTreeLimitExceeded)?;
        if names.try_reserve(1).is_err() {
            context.name_budget.release(reserved);
            return Err(AtomicMoveError::Io(io::Error::new(
                io::ErrorKind::OutOfMemory,
                "directory_entry_buffer_allocation_failed",
            )));
        }
        reserved_name_bytes = reserved_name_bytes.saturating_add(reserved);
        names.push(name);
    }
    names.sort_unstable();
    for name in names {
        if is_cancelled(context.cancel) {
            return Err(AtomicMoveError::TargetCommittedSourceCleanupPending);
        }
        let source_path = location.source_parent_path.join(&name);
        let target_path = location.target_parent_path.join(&name);
        let metadata = fs::symlink_metadata(&source_path).map_err(AtomicMoveError::Io)?;
        if metadata.file_type().is_symlink()
            || cloud_metadata::unsupported_reparse(&source_path, &metadata)
        {
            return Err(AtomicMoveError::ReparsePoint);
        }
        ensure_supported_windows_path_attributes(&source_path, &metadata)?;
        ensure_windows_no_named_streams(&source_path)?;
        let is_directory = metadata.is_dir();
        if !is_directory && !metadata.is_file() {
            return Err(AtomicMoveError::UnsafePath);
        }
        let source_child =
            open_windows_child_for_tree(location.source_parent_handle, &name, is_directory, true)?;
        let source_child_info = windows_handle_entry_info(&source_child)?;
        if source_child_info.unsupported_reparse || source_child_info.is_directory != is_directory {
            return Err(AtomicMoveError::ReparsePoint);
        }
        let target_child =
            open_windows_child_for_tree(location.target_parent_handle, &name, is_directory, false)?;
        let target_child_info = windows_handle_entry_info(&target_child)?;
        if target_child_info.unsupported_reparse || target_child_info.is_directory != is_directory {
            return Err(AtomicMoveError::TargetCommittedIdentityMismatch);
        }
        if is_directory {
            let child_location = DirectoryRetirementLocation {
                source_parent_handle: &source_child,
                source_parent_path: &source_path,
                target_parent_handle: &target_child,
                target_parent_path: &target_path,
            };
            retire_directory_entries_verified(
                &child_location,
                depth + 1,
                context,
                progress,
                observer,
            )?;
        } else {
            ensure_windows_no_named_streams(&source_path)?;
            let source_identity =
                identity::capture_identity_from_handle(&source_child, &source_path, context.cancel)
                    .map_err(map_identity_error)?;
            let target_identity =
                identity::capture_identity_from_handle(&target_child, &target_path, context.cancel)
                    .map_err(map_identity_error)?;
            if !identity::content_identity_matches(&source_identity, &target_identity) {
                return Err(AtomicMoveError::SourceChanged);
            }
        }
        source_claim::delete_open_handle(
            &source_child,
            context.deletion_parent,
            &name,
            if is_directory {
                ClaimedEntryKind::Directory
            } else {
                ClaimedEntryKind::File
            },
        )
        .map_err(map_claim_error)?;
        progress.record_item(&source_path, observer)?;
        if !is_directory {
            progress.record_bytes(&source_path, metadata.len(), observer)?;
        }
    }
    context.name_budget.release(reserved_name_bytes);
    Ok(())
}

#[cfg(windows)]
struct WindowsHandleEntryInfo {
    is_directory: bool,
    unsupported_reparse: bool,
    identity: super::verified_directory::DirectoryIdentity,
}

#[cfg(windows)]
fn windows_handle_entry_info(handle: &File) -> Result<WindowsHandleEntryInfo, AtomicMoveError> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
    };
    let mut info = unsafe { std::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>() };
    if unsafe { GetFileInformationByHandle(handle.as_raw_handle(), &mut info) } == 0 {
        return Err(AtomicMoveError::Io(io::Error::last_os_error()));
    }
    cloud_metadata::ensure_tree_entry_available(handle, info.dwFileAttributes)
        .map_err(AtomicMoveError::Io)?;
    Ok(WindowsHandleEntryInfo {
        is_directory: info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0,
        unsupported_reparse: cloud_metadata::unsupported_reparse_handle(handle)
            .map_err(AtomicMoveError::Io)?,
        identity: super::verified_directory::DirectoryIdentity {
            volume_id: info.dwVolumeSerialNumber.to_string(),
            file_id: (u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow))
                .to_string(),
        },
    })
}

#[cfg(windows)]
fn windows_handle_directory_identity(
    handle: &File,
) -> Result<super::verified_directory::DirectoryIdentity, AtomicMoveError> {
    let info = windows_handle_entry_info(handle)?;
    if !info.is_directory || info.unsupported_reparse {
        return Err(AtomicMoveError::ReparsePoint);
    }
    Ok(info.identity)
}

#[cfg(windows)]
fn open_windows_directory_path_for_retirement(
    path: &std::path::Path,
) -> Result<File, AtomicMoveError> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{GetLastError, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            CreateFileW, DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
            OPEN_EXISTING, SYNCHRONIZE,
        },
    };
    let path = source_claim::windows_wide_path(path);
    let access = DELETE | FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE;
    let raw = unsafe {
        CreateFileW(
            path.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if raw == INVALID_HANDLE_VALUE {
        return Err(AtomicMoveError::Io(io::Error::from_raw_os_error(
            unsafe { GetLastError() } as i32,
        )));
    }
    let handle = unsafe { File::from(OwnedHandle::from_raw_handle(raw)) };
    windows_handle_directory_identity(&handle)?;
    Ok(handle)
}

#[cfg(windows)]
fn open_windows_child_for_tree(
    parent: &File,
    name: &std::ffi::OsStr,
    is_directory: bool,
    delete_access: bool,
) -> Result<File, AtomicMoveError> {
    use std::{
        mem,
        os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
        },
    };
    use windows_sys::{
        Wdk::{
            Foundation::OBJECT_ATTRIBUTES,
            Storage::FileSystem::{
                NtCreateFile, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN,
                FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
            },
        },
        Win32::{
            Foundation::{RtlNtStatusToDosError, OBJ_CASE_INSENSITIVE, UNICODE_STRING},
            Storage::FileSystem::{
                DELETE, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_READ_DATA, FILE_SHARE_READ,
                SYNCHRONIZE,
            },
            System::IO::IO_STATUS_BLOCK,
        },
    };
    let mut wide = name.encode_wide().collect::<Vec<_>>();
    if wide.is_empty()
        || wide.contains(&0)
        || wide.len() > (u16::MAX as usize / 2)
        || std::path::Path::new(name).components().count() != 1
    {
        return Err(AtomicMoveError::UnsafePath);
    }
    let unicode = UNICODE_STRING {
        Length: (wide.len() * mem::size_of::<u16>()) as u16,
        MaximumLength: (wide.len() * mem::size_of::<u16>()) as u16,
        Buffer: wide.as_mut_ptr(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: mem::size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.as_raw_handle(),
        ObjectName: &unicode,
        Attributes: OBJ_CASE_INSENSITIVE,
        SecurityDescriptor: std::ptr::null(),
        SecurityQualityOfService: std::ptr::null(),
    };
    let mut raw = std::ptr::null_mut();
    let mut io_status = unsafe { mem::zeroed::<IO_STATUS_BLOCK>() };
    let access = (if delete_access { DELETE } else { 0 })
        | FILE_READ_ATTRIBUTES
        | SYNCHRONIZE
        | if is_directory {
            FILE_LIST_DIRECTORY
        } else {
            FILE_READ_DATA
        };
    // FILE_OPEN_NO_RECALL is not a valid directory option on NTFS.
    // Inspect the reparse point itself and check availability on the handle
    // before traversing a child or reading its data.
    let options = FILE_OPEN_REPARSE_POINT
        | FILE_SYNCHRONOUS_IO_NONALERT
        | if is_directory {
            FILE_DIRECTORY_FILE
        } else {
            FILE_NON_DIRECTORY_FILE
        };
    let status = unsafe {
        NtCreateFile(
            &mut raw,
            access,
            &attributes,
            &mut io_status,
            std::ptr::null(),
            0,
            FILE_SHARE_READ,
            FILE_OPEN,
            options,
            std::ptr::null(),
            0,
        )
    };
    if status < 0 {
        return Err(AtomicMoveError::Io(io::Error::from_raw_os_error(unsafe {
            RtlNtStatusToDosError(status)
        }
            as i32)));
    }
    let handle = unsafe { File::from(OwnedHandle::from_raw_handle(raw)) };
    let info = windows_handle_entry_info(&handle)?;
    if info.unsupported_reparse || info.is_directory != is_directory {
        return Err(AtomicMoveError::ReparsePoint);
    }
    Ok(handle)
}

#[cfg(windows)]
fn ensure_windows_no_named_streams(path: &std::path::Path) -> Result<(), AtomicMoveError> {
    use windows_sys::Win32::{
        Foundation::{
            GetLastError, ERROR_HANDLE_EOF, ERROR_INVALID_FUNCTION, INVALID_HANDLE_VALUE,
        },
        Storage::FileSystem::{
            FindClose, FindFirstStreamW, FindNextStreamW, FindStreamInfoStandard,
            WIN32_FIND_STREAM_DATA,
        },
    };
    let metadata = fs::symlink_metadata(path).map_err(AtomicMoveError::Io)?;
    if cloud_metadata::unsupported_reparse(path, &metadata)
        || !(metadata.is_file() || metadata.is_dir())
    {
        return Err(AtomicMoveError::ReparsePoint);
    }
    let wide = source_claim::windows_wide_path(path);
    let mut data = WIN32_FIND_STREAM_DATA::default();
    let find = unsafe {
        FindFirstStreamW(
            wide.as_ptr(),
            FindStreamInfoStandard,
            (&mut data as *mut WIN32_FIND_STREAM_DATA).cast(),
            0,
        )
    };
    if find == INVALID_HANDLE_VALUE {
        let code = unsafe { GetLastError() };
        // Filesystems without named-stream support report ERROR_INVALID_FUNCTION.
        // Windows reports ERROR_HANDLE_EOF for a directory with no streams.
        if code == ERROR_INVALID_FUNCTION || (metadata.is_dir() && code == ERROR_HANDLE_EOF) {
            return Ok(());
        }
        return Err(AtomicMoveError::Io(io::Error::from_raw_os_error(
            code as i32,
        )));
    }
    let mut result = Ok(());
    loop {
        let end = data
            .cStreamName
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(data.cStreamName.len());
        if String::from_utf16_lossy(&data.cStreamName[..end]) != "::$DATA" {
            result = Err(AtomicMoveError::WindowsSpecialMetadataUnsupported(
                "alternate_data_stream",
            ));
            break;
        }
        data = WIN32_FIND_STREAM_DATA::default();
        if unsafe { FindNextStreamW(find, (&mut data as *mut WIN32_FIND_STREAM_DATA).cast()) } == 0
        {
            let code = unsafe { GetLastError() };
            if code != 38 {
                result = Err(AtomicMoveError::Io(io::Error::from_raw_os_error(
                    code as i32,
                )));
            }
            break;
        }
    }
    unsafe { FindClose(find) };
    result
}

#[cfg(windows)]
fn publish_staged_directory(
    stage: &StagingDirectory,
    target_parent: &VerifiedDirectory,
    target_name: &std::ffi::OsStr,
    expected: &identity::ExpectedFileIdentity,
    cancel: Option<&AtomicBool>,
) -> Result<identity::ExpectedFileIdentity, AtomicMoveError> {
    use super::source_claim::ClaimedEntryKind;
    let stage_path = &stage.path;
    if expected.platform_volume_id.as_deref() != Some(stage.root_volume_id.as_str())
        || expected.platform_file_id.as_deref() != Some(stage.root_file_id.as_str())
    {
        return Err(AtomicMoveError::StagingIdentityChanged);
    }
    let source_parent_path = stage_path.parent().ok_or(AtomicMoveError::UnsafePath)?;
    let source_parent =
        VerifiedDirectory::open_existing(source_parent_path).map_err(map_directory_error)?;
    let handle = super::source_claim::open_source_handle(stage_path, ClaimedEntryKind::Directory)
        .map_err(map_claim_error)?
        .ok_or(AtomicMoveError::UnsafePath)?;
    let opened = windows_handle_directory_identity(&handle)?;
    if opened.volume_id != stage.root_volume_id || opened.file_id != stage.root_file_id {
        return Err(AtomicMoveError::StagingIdentityChanged);
    }
    let before = if expected.full_hash.is_some() || expected.sample_hash.is_some() {
        identity::capture_identity_from_handle(&handle, stage_path, cancel)
            .map_err(map_identity_error)?
    } else {
        identity::capture_namespace_identity_from_handle(&handle, stage_path, cancel)
            .map_err(map_identity_error)?
    };
    if !publish_identity_matches(expected, &before) {
        return Err(AtomicMoveError::StagingIdentityChanged);
    }
    target_parent
        .ensure_unchanged()
        .map_err(map_directory_error)?;
    super::source_claim::commit_open_handle_noreplace(
        &handle,
        &source_parent,
        stage_path.file_name().ok_or(AtomicMoveError::UnsafePath)?,
        target_parent,
        target_name,
    )
    .map_err(map_claim_error)?;
    let target_path = target_parent.path().join(target_name);
    let after_handle = if expected.full_hash.is_some() || expected.sample_hash.is_some() {
        identity::capture_identity_from_handle(&handle, &target_path, cancel)
    } else {
        identity::capture_namespace_identity_from_handle(&handle, &target_path, cancel)
    }
    .map_err(|_| AtomicMoveError::TargetCommittedIdentityMismatch)?;
    let after_path = if expected.full_hash.is_some() || expected.sample_hash.is_some() {
        identity::capture_identity(&target_path, cancel)
    } else {
        identity::capture_namespace_identity_only(&target_path, cancel)
    }
    .map_err(|_| AtomicMoveError::TargetCommittedIdentityMismatch)?;
    if !publish_identity_matches(expected, &after_handle)
        || !identity::identity_matches(&after_handle, &after_path)
    {
        return Err(AtomicMoveError::TargetCommittedIdentityMismatch);
    }
    target_parent
        .sync()
        .map_err(|_| AtomicMoveError::TargetCommittedDurabilityUnknown)?;
    if is_cancelled(cancel) {
        return Err(AtomicMoveError::TargetCommittedSourceCleanupPending);
    }
    Ok(after_handle)
}

#[cfg(windows)]
fn publish_identity_matches(
    expected: &identity::ExpectedFileIdentity,
    actual: &identity::ExpectedFileIdentity,
) -> bool {
    if expected.full_hash.is_some() || expected.sample_hash.is_some() {
        identity::content_identity_matches(expected, actual)
    } else {
        identity::identity_matches(expected, actual)
    }
}

#[cfg(windows)]
fn remove_owned_staging_tree(
    path: &std::path::Path,
    expected_root: Option<(&str, &str)>,
) -> io::Result<()> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if let Some((volume_id, file_id)) = expected_root {
        let identity = identity::capture_namespace_identity_only(path, None)
            .map_err(|error| io::Error::other(error.to_string()))?;
        if identity.platform_volume_id.as_deref() != Some(volume_id)
            || identity.platform_file_id.as_deref() != Some(file_id)
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "staging root identity changed",
            ));
        }
    }
    if metadata.is_dir() && !metadata_is_reparse_point(&metadata) {
        for entry in fs::read_dir(path)? {
            remove_owned_staging_tree(&entry?.path(), None)?;
        }
        clear_staging_readonly(path, &metadata)?;
        fs::remove_dir(path)
    } else if metadata.is_dir() {
        fs::remove_dir(path)
    } else {
        clear_staging_readonly(path, &metadata)?;
        fs::remove_file(path)
    }
}

#[cfg(windows)]
#[allow(clippy::permissions_set_readonly_false)] // On Windows this toggles FILE_ATTRIBUTE_READONLY only.
fn clear_staging_readonly(path: &std::path::Path, metadata: &std::fs::Metadata) -> io::Result<()> {
    if metadata.permissions().readonly() {
        let mut permissions = metadata.permissions();
        permissions.set_readonly(false);
        fs::set_permissions(path, permissions)?;
    }
    Ok(())
}

#[cfg(windows)]
fn metadata_is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes()
        & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
        != 0
}

fn copy_file_from_claim(
    claim: &SourceClaim,
    writer: &mut File,
    target_path: &std::path::Path,
    cancel: Option<&AtomicBool>,
    progress: &mut crate::fs_safety::DirectoryTransferProgress,
    observer: &mut Option<&mut crate::fs_safety::PhaseObserver<'_>>,
) -> Result<(), AtomicMoveError> {
    #[cfg(windows)]
    {
        let mut reader = claim.open_read().map_err(map_claim_error)?;
        copy_file_handle_to_target(
            &mut reader,
            writer,
            CopyFileContext {
                source: claim.current_path(),
                target: target_path,
                expected: Some(claim.expected_identity()),
                checkpoint: None,
                sync_each_file: false,
            },
            cancel,
            progress,
            observer,
        )?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = target_path;
        let mut reader = claim.open_read().map_err(map_claim_error)?;
        #[cfg(windows)]
        let read_state_handle = reader.try_clone().map_err(AtomicMoveError::Io)?;
        let source_metadata = reader.metadata().map_err(AtomicMoveError::Io)?;
        let mut buffer = vec![0_u8; COPY_BUFFER_SIZE];
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"file\0");
        hasher.update(&claim.expected_identity().size.to_le_bytes());
        let mut copied = 0_u64;
        #[cfg(windows)]
        cloud_metadata::with_transfer_content_read(&read_state_handle, || {
            loop {
                if is_cancelled(cancel) {
                    return Err(AtomicMoveError::Cancelled);
                }
                let read = reader.read(&mut buffer).map_err(AtomicMoveError::Io)?;
                if read == 0 {
                    break;
                }
                writer
                    .write_all(&buffer[..read])
                    .map_err(AtomicMoveError::Io)?;
                copied = copied.saturating_add(read as u64);
                hasher.update(&buffer[..read]);
                progress.record_bytes(claim.current_path(), read as u64, observer)?;
                #[cfg(any(test, feature = "native-qa"))]
                if super::atomic_move::test_faults::take_fault(
                    super::atomic_move::test_faults::AtomicFaultPoint::OutOfSpaceDuringCopy,
                ) {
                    return Err(AtomicMoveError::Io(io::Error::other(
                        "injected_out_of_space_during_copy",
                    )));
                }
            }
            Ok(())
        })?;
        #[cfg(not(windows))]
        loop {
            if is_cancelled(cancel) {
                return Err(AtomicMoveError::Cancelled);
            }
            let read = reader.read(&mut buffer).map_err(AtomicMoveError::Io)?;
            if read == 0 {
                break;
            }
            writer
                .write_all(&buffer[..read])
                .map_err(AtomicMoveError::Io)?;
            copied = copied.saturating_add(read as u64);
            hasher.update(&buffer[..read]);
            progress.record_bytes(claim.current_path(), read as u64, observer)?;
            #[cfg(any(test, feature = "native-qa"))]
            if super::atomic_move::test_faults::take_fault(
                super::atomic_move::test_faults::AtomicFaultPoint::OutOfSpaceDuringCopy,
            ) {
                return Err(AtomicMoveError::Io(io::Error::other(
                    "injected_out_of_space_during_copy",
                )));
            }
        }
        sync_legacy_copy_flush_for_qa(writer)?;
        let hash = hasher.finalize().to_hex().to_string();
        if copied != claim.expected_identity().size
            || claim.expected_identity().full_hash.as_deref() != Some(hash.as_str())
        {
            return Err(AtomicMoveError::CopyVerificationFailed);
        }
        let times = std::fs::FileTimes::new()
            .set_accessed(source_metadata.accessed().map_err(AtomicMoveError::Io)?)
            .set_modified(source_metadata.modified().map_err(AtomicMoveError::Io)?);
        writer.set_times(times).map_err(AtomicMoveError::Io)?;
        writer
            .set_permissions(source_metadata.permissions())
            .map_err(AtomicMoveError::Io)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            set_windows_copy_attributes(target_path, source_metadata.file_attributes())?;
        }
        sync_legacy_copy_flush_for_qa(writer)?;
        Ok(())
    }
}

fn unique_staging_name(_target_name: &std::ffi::OsStr) -> OsString {
    OsString::from(format!(".fylura-stage-{}", uuid::Uuid::new_v4()))
}

#[cfg(all(test, windows))]
fn create_staging_handle(parent: &VerifiedDirectory, name: &std::ffi::OsStr) -> io::Result<File> {
    staging_handle(parent, name, false, false)
}

fn staging_handle(
    parent: &VerifiedDirectory,
    name: &std::ffi::OsStr,
    reopen: bool,
    protect: bool,
) -> io::Result<File> {
    use std::{
        mem,
        os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
        },
    };
    use windows_sys::{
        Wdk::{
            Foundation::OBJECT_ATTRIBUTES,
            Storage::FileSystem::{
                NtCreateFile, FILE_CREATE, FILE_NON_DIRECTORY_FILE, FILE_OPEN_REPARSE_POINT,
                FILE_SYNCHRONOUS_IO_NONALERT,
            },
        },
        Win32::{
            Foundation::{RtlNtStatusToDosError, OBJ_CASE_INSENSITIVE, UNICODE_STRING},
            Storage::FileSystem::{
                DELETE, FILE_ATTRIBUTE_NORMAL, FILE_READ_ATTRIBUTES, FILE_READ_DATA,
                FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES,
                FILE_WRITE_DATA, SYNCHRONIZE,
            },
            System::IO::IO_STATUS_BLOCK,
        },
    };
    let mut wide = name.encode_wide().collect::<Vec<_>>();
    if wide.is_empty() || wide.contains(&0) || wide.len() > (u16::MAX as usize / 2) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid staging name",
        ));
    }
    let unicode = UNICODE_STRING {
        Length: (wide.len() * mem::size_of::<u16>()) as u16,
        MaximumLength: (wide.len() * mem::size_of::<u16>()) as u16,
        Buffer: wide.as_mut_ptr(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: mem::size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.handle().as_raw_handle(),
        ObjectName: &unicode,
        Attributes: OBJ_CASE_INSENSITIVE,
        SecurityDescriptor: std::ptr::null(),
        SecurityQualityOfService: std::ptr::null(),
    };
    let mut raw = std::ptr::null_mut();
    let mut io_status = unsafe { mem::zeroed::<IO_STATUS_BLOCK>() };
    let status = unsafe {
        NtCreateFile(
            &mut raw,
            DELETE
                | FILE_READ_ATTRIBUTES
                | FILE_READ_DATA
                | FILE_WRITE_ATTRIBUTES
                | FILE_WRITE_DATA
                | SYNCHRONIZE,
            &attributes,
            &mut io_status,
            std::ptr::null(),
            FILE_ATTRIBUTE_NORMAL,
            if reopen || protect {
                FILE_SHARE_READ
            } else {
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE
            },
            if reopen {
                windows_sys::Wdk::Storage::FileSystem::FILE_OPEN
            } else {
                FILE_CREATE
            },
            FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            std::ptr::null(),
            0,
        )
    };
    if status < 0 {
        return Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(status) } as i32,
        ));
    }
    Ok(unsafe { File::from(OwnedHandle::from_raw_handle(raw)) })
}

#[cfg(not(windows))]
fn create_staging_handle(parent: &VerifiedDirectory, name: &std::ffi::OsStr) -> io::Result<File> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(parent.path().join(name))
}

pub(super) fn map_identity_error(error: identity::IdentityError) -> AtomicMoveError {
    match error {
        identity::IdentityError::SourceMissing => AtomicMoveError::SourceMissing,
        identity::IdentityError::Symlink => AtomicMoveError::ReparsePoint,
        identity::IdentityError::UnsupportedFileType => AtomicMoveError::UnsafePath,
        identity::IdentityError::DirectoryManifestNameEncodingFailed => {
            AtomicMoveError::DirectoryManifestNameEncodingFailed
        }
        identity::IdentityError::Cancelled => AtomicMoveError::Cancelled,
        identity::IdentityError::ContentReadRejected(reason) => map_content_read_rejected(reason),
        identity::IdentityError::Io(error) => AtomicMoveError::Io(error),
    }
}

fn map_content_read_rejected(reason: &'static str) -> AtomicMoveError {
    match reason {
        "directory_entry_limit_exceeded"
        | "directory_entry_memory_budget_exceeded"
        | "directory_depth_limit_exceeded" => {
            return AtomicMoveError::DirectoryTreeLimitExceeded;
        }
        "directory_entry_buffer_allocation_failed" => {
            return AtomicMoveError::Io(io::Error::new(io::ErrorKind::OutOfMemory, reason));
        }
        "nested_volume_entry_unsupported" => {
            return AtomicMoveError::DirectoryNestedVolumeUnsupported;
        }
        _ => {}
    }
    #[cfg(target_os = "macos")]
    {
        AtomicMoveError::MacMutationNotSupported(reason)
    }
    #[cfg(not(target_os = "macos"))]
    {
        AtomicMoveError::Io(io::Error::new(io::ErrorKind::PermissionDenied, reason))
    }
}

fn map_create_error(error: io::Error) -> AtomicMoveError {
    if error.kind() == io::ErrorKind::AlreadyExists {
        AtomicMoveError::TargetExists
    } else {
        AtomicMoveError::Io(error)
    }
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Acquire))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{fs, io::Write};

    fn fixture(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "zen-canvas-staging-{label}-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&root).expect("fixture");
        root
    }

    #[test]
    fn windows_stream_buffer_is_bounded_and_never_masks_eof() {
        assert_eq!(windows_copy_buffer_size(0), 4096);
        assert_eq!(windows_copy_buffer_size(4), 4096);
        assert_eq!(windows_copy_buffer_size(4095), 4096);
        assert_eq!(windows_copy_buffer_size(4096), COPY_BUFFER_SIZE);
        assert_eq!(windows_copy_buffer_size(65_537), COPY_BUFFER_SIZE);
        assert_eq!(windows_copy_buffer_size(u64::MAX), COPY_BUFFER_SIZE);
    }

    #[test]
    fn named_stream_guard_accepts_a_normal_directory() {
        let root = fixture("directory-stream-check");
        let result = ensure_windows_no_named_streams(&root);
        assert!(
            result.is_ok(),
            "normal directories must be stream checked: {result:?}"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn ordinary_file_and_directory_copy_preserve_sources() {
        let root = fixture("ordinary-copy");
        let source_parent = root.join("source");
        let target_parent_path = root.join("target");
        fs::create_dir_all(&source_parent).expect("source parent");
        fs::create_dir_all(&target_parent_path).expect("target parent");

        let source_file = source_parent.join("ordinary.txt");
        fs::write(&source_file, b"ordinary copy without audit privilege").expect("source file");
        let expected_file = identity::capture_identity(&source_file, None).expect("file identity");
        let target_parent =
            VerifiedDirectory::open_existing(&target_parent_path).expect("target parent handle");

        let mut file_source_stayed_in_place = true;
        let mut file_observer = |event: crate::fs_safety::FileOperationEvent| {
            if matches!(event, crate::fs_safety::FileOperationEvent::Progress(_)) {
                file_source_stayed_in_place &= source_file.exists();
            }
            Ok(())
        };
        let file_result = copy_commit_source_preserving_path(
            &source_file,
            Some(&expected_file),
            target_parent,
            std::ffi::OsStr::new("ordinary.txt"),
            None,
            Some(&mut file_observer),
        );
        assert!(
            file_result.is_ok(),
            "ordinary file Copy must succeed with destination directory permissions: {file_result:?}"
        );
        assert!(
            file_source_stayed_in_place,
            "file Copy removed the source path while reading"
        );
        assert_eq!(
            fs::read(&source_file).expect("source file remains"),
            b"ordinary copy without audit privilege"
        );
        assert_eq!(
            fs::read(target_parent_path.join("ordinary.txt")).expect("copied file"),
            b"ordinary copy without audit privilege"
        );

        let source_directory = source_parent.join("ordinary-tree");
        fs::create_dir_all(source_directory.join("nested").join("empty"))
            .expect("nested empty directory");
        fs::write(
            source_directory.join("nested").join("payload.bin"),
            b"nested copy",
        )
        .expect("nested file");
        let expected_directory = identity::capture_namespace_identity_only(&source_directory, None)
            .expect("directory identity");
        let target_parent =
            VerifiedDirectory::open_existing(&target_parent_path).expect("target parent handle");

        let mut directory_source_stayed_in_place = true;
        let mut directory_observer = |event: crate::fs_safety::FileOperationEvent| {
            if matches!(event, crate::fs_safety::FileOperationEvent::Progress(_)) {
                directory_source_stayed_in_place &= source_directory.exists();
            }
            Ok(())
        };
        let directory_result = copy_commit_source_preserving_path(
            &source_directory,
            Some(&expected_directory),
            target_parent,
            std::ffi::OsStr::new("ordinary-tree"),
            None,
            Some(&mut directory_observer),
        );
        assert!(
            directory_result.is_ok(),
            "ordinary nested-directory Copy must succeed with destination directory permissions: {directory_result:?}"
        );
        assert!(
            directory_source_stayed_in_place,
            "directory Copy removed the source path while reading"
        );
        assert_eq!(
            fs::read(source_directory.join("nested").join("payload.bin"))
                .expect("source nested file remains"),
            b"nested copy"
        );
        assert_eq!(
            fs::read(
                target_parent_path
                    .join("ordinary-tree")
                    .join("nested")
                    .join("payload.bin")
            )
            .expect("copied nested file"),
            b"nested copy"
        );
        assert!(target_parent_path
            .join("ordinary-tree")
            .join("nested")
            .join("empty")
            .is_dir());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn ordinary_file_copy_preserves_windows_attributes_and_timestamps() {
        use std::{
            os::windows::fs::{MetadataExt, OpenOptionsExt},
            time::{Duration, UNIX_EPOCH},
        };
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_READONLY,
            FILE_READ_ATTRIBUTES, FILE_WRITE_ATTRIBUTES,
        };

        let root = fixture("ordinary-copy-attributes");
        let source_parent = root.join("source");
        let target_parent_path = root.join("target");
        fs::create_dir_all(&source_parent).expect("source parent");
        fs::create_dir_all(&target_parent_path).expect("target parent");
        let source = source_parent.join("attributes.txt");
        fs::write(&source, b"copy Windows attributes").expect("source file");
        fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES)
            .open(&source)
            .expect("open source metadata handle with attribute access")
            .set_times(
                std::fs::FileTimes::new()
                    .set_accessed(UNIX_EPOCH + Duration::from_secs(1_700_000_000))
                    .set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_100)),
            )
            .expect("set source timestamps");
        set_windows_copy_attributes(
            &source,
            FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_READONLY,
        )
        .expect("set source attributes");
        let expected = identity::capture_identity(&source, None).expect("source identity");
        let source_before = fs::metadata(&source).expect("source metadata before copy");
        let source_attributes = source_before.file_attributes();
        let target_parent =
            VerifiedDirectory::open_existing(&target_parent_path).expect("target parent handle");

        copy_commit_source_preserving_path(
            &source,
            Some(&expected),
            target_parent,
            std::ffi::OsStr::new("attributes.txt"),
            None,
            None,
        )
        .expect("ordinary file Copy");

        let target = target_parent_path.join("attributes.txt");
        let target_metadata = fs::metadata(&target).expect("target metadata");
        let source_after = fs::metadata(&source).expect("source metadata after copy");
        let common_attributes =
            FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_READONLY;
        assert_eq!(
            target_metadata.file_attributes() & common_attributes,
            source_attributes & common_attributes
        );
        assert_eq!(
            target_metadata.modified().unwrap(),
            source_before.modified().unwrap()
        );
        assert_eq!(source_after.file_attributes(), source_attributes);
        assert_eq!(
            source_after.modified().unwrap(),
            source_before.modified().unwrap()
        );
        assert_eq!(fs::read(&target).unwrap(), b"copy Windows attributes");
        set_windows_copy_attributes(&source, FILE_ATTRIBUTE_ARCHIVE)
            .expect("clear source read-only and hidden attributes");
        set_windows_copy_attributes(&target, FILE_ATTRIBUTE_ARCHIVE)
            .expect("clear target read-only and hidden attributes");
        fs::remove_dir_all(root).expect("remove ordinary Copy attribute fixture");
    }

    #[test]
    fn ordinary_file_copy_rejects_source_changes_during_streaming() {
        use super::super::atomic_move::test_faults::{self, AtomicFaultPoint};

        let root = fixture("ordinary-copy-source-change");
        let source_parent = root.join("source");
        let target_parent_path = root.join("target");
        fs::create_dir_all(&source_parent).expect("source parent");
        fs::create_dir_all(&target_parent_path).expect("target parent");
        let source = source_parent.join("changing.bin");
        fs::write(&source, vec![0x5a; COPY_BUFFER_SIZE * 2]).expect("source file");
        let expected = identity::capture_identity(&source, None).expect("source identity");
        let target_parent =
            VerifiedDirectory::open_existing(&target_parent_path).expect("target parent handle");

        test_faults::set_fault(Some(AtomicFaultPoint::MutateCopySourceDuringStream));
        let result = copy_commit_source_preserving_path(
            &source,
            Some(&expected),
            target_parent,
            std::ffi::OsStr::new("changing.bin"),
            None,
            None,
        );
        test_faults::set_fault(None);

        assert!(matches!(
            result,
            Err(AtomicMoveError::CopyVerificationFailed)
        ));
        assert!(source.is_file(), "Copy must retain the changed source path");
        assert!(
            !target_parent_path.join("changing.bin").exists(),
            "Copy must not publish content that changed while it was read"
        );
        assert!(fs::read(&source).unwrap().iter().any(|byte| *byte != 0x5a));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn claimed_file_copy_sets_windows_attributes_on_the_staging_target() {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM,
        };

        let root = fixture("claimed-copy-attributes");
        let source = root.join("claimed.txt");
        let target_parent_path = root.join("target");
        fs::create_dir(&target_parent_path).expect("target parent");
        fs::write(&source, b"claimed attribute source").expect("source file");
        let expected = identity::capture_identity(&source, None).expect("source identity");
        let claim_path =
            source_claim::planned_claim_path(&source, "attribute-copy-test").expect("claim path");
        let mut claim = source_claim::claim_source_at(
            &source,
            &expected,
            &claim_path,
            "attribute-copy-test",
            None,
        )
        .expect("claim source for focused helper regression");
        set_windows_copy_attributes(
            claim.current_path(),
            FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM,
        )
        .expect("set claimed source attributes");
        let source_attributes = fs::metadata(claim.current_path())
            .expect("claimed source metadata")
            .file_attributes();
        let target_parent =
            VerifiedDirectory::open_existing(&target_parent_path).expect("target parent handle");
        let mut staging = StagingFile::create(&target_parent, std::ffi::OsStr::new("claimed.txt"))
            .expect("create staging file");
        let mut progress = crate::fs_safety::DirectoryTransferProgress::new("copying");
        let mut observer = None;
        copy_file_from_claim(
            &claim,
            &mut staging.handle,
            &staging.path,
            None,
            &mut progress,
            &mut observer,
        )
        .expect("copy claimed source to staging");

        let staged_attributes = fs::metadata(&staging.path)
            .expect("staging metadata")
            .file_attributes();
        let common_attributes =
            FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM;
        assert_eq!(
            staged_attributes & common_attributes,
            source_attributes & common_attributes
        );
        assert_eq!(
            fs::metadata(claim.current_path())
                .expect("claimed source remains unchanged")
                .file_attributes(),
            source_attributes
        );
        claim.rollback_to_original().expect("restore source name");
        drop(staging);
        assert!(source.is_file());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn staging_handle_commits_relative_to_verified_parent_without_reopen() {
        let root = fixture("commit");
        let parent = VerifiedDirectory::open_existing(&root).expect("parent");
        let mut staging =
            StagingFile::create(&parent, std::ffi::OsStr::new("target.txt")).expect("staging");
        staging.handle.write_all(b"bound staging").expect("write");
        let expected = identity::capture_identity_from_handle(&staging.handle, &staging.path, None)
            .expect("identity");
        staging.verified_identity = Some(expected);
        staging
            .commit_noreplace(std::ffi::OsStr::new("target.txt"))
            .expect("commit");
        staging.verify_committed(None).expect("verify");
        assert_eq!(
            fs::read(root.join("target.txt")).expect("target"),
            b"bound staging"
        );
        drop(staging);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[cfg(windows)]
    fn publication_failure_preserves_claim_and_blocks_writers_before_retirement() {
        let root = fixture("receipt-rejected");
        let source = root.join("source.txt");
        let target = root.join("target.txt");
        fs::write(&source, b"bound object").unwrap();
        let expected = identity::capture_identity(&source, None).unwrap();
        let claim_path = source_claim::planned_claim_path(&source, "receipt").unwrap();
        let mut claim =
            source_claim::claim_source_at(&source, &expected, &claim_path, "receipt", None)
                .unwrap();
        let parent = VerifiedDirectory::open_existing(&root).unwrap();
        let mut received = false;
        let mut observer = |event| {
            if let crate::fs_safety::FileOperationEvent::Published(receipt) = event {
                received = true;
                assert_eq!(
                    receipt.method,
                    crate::fs_safety::AtomicMoveMethod::CrossVolumeCopyCommit
                );
                assert_eq!(
                    receipt.identity,
                    identity::capture_identity(&target, None).unwrap()
                );
                assert_ne!(receipt.identity.platform_file_id, expected.platform_file_id);
                for path in [&claim_path, &target] {
                    assert!(OpenOptions::new().write(true).open(path).is_err());
                }
                return Err(AtomicMoveError::Io(io::Error::other(
                    "injected journal failure",
                )));
            }
            Ok(())
        };
        let result = copy_commit_claim(
            &mut claim,
            parent,
            target.file_name().unwrap(),
            None,
            Some(&mut observer),
        );
        assert!(received);
        assert!(result.unwrap_err().is_post_commit());
        assert_eq!(fs::read(&claim_path).unwrap(), b"bound object");
        assert_eq!(fs::read(&target).unwrap(), b"bound object");
        drop(claim);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn copy_commit_reports_each_persistable_filesystem_phase_in_order() {
        let root = fixture("phases");
        let source_parent = root.join("source");
        let target_parent_path = root.join("target");
        fs::create_dir(&source_parent).expect("source parent");
        fs::create_dir(&target_parent_path).expect("target parent");
        let source = source_parent.join("source.txt");
        let target = target_parent_path.join("target.txt");
        fs::write(&source, b"phase persistence").expect("source");
        let expected = identity::capture_identity(&source, None).expect("source identity");
        let claim_path =
            source_claim::planned_claim_path(&source, "phase-test").expect("claim path");
        let mut claim =
            source_claim::claim_source_at(&source, &expected, &claim_path, "phase-test", None)
                .expect("source claim");
        let target_parent =
            VerifiedDirectory::open_existing(&target_parent_path).expect("target parent handle");
        let mut phases = Vec::new();
        let mut observer = |event: crate::fs_safety::FileOperationEvent| {
            if let crate::fs_safety::FileOperationEvent::Phase(phase) = event {
                phases.push(phase);
            }
            Ok(())
        };

        copy_commit_claim(
            &mut claim,
            target_parent,
            target.file_name().expect("target name"),
            None,
            Some(&mut observer),
        )
        .expect("copy commit");

        assert_eq!(
            phases,
            [
                "copying",
                "target_committed",
                "source_cleanup_pending",
                "completed"
            ]
        );
        assert_eq!(fs::read(&target).expect("target"), b"phase persistence");
        assert!(!source.exists());
        drop(claim);
        assert!(!claim_path.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn staged_directory_move_preserves_nested_empty_tree_and_cleans_claim() {
        let root = fixture("directory-move");
        let source_parent = root.join("source");
        let target_parent_path = root.join("target");
        fs::create_dir(&source_parent).expect("source parent");
        fs::create_dir(&target_parent_path).expect("target parent");
        let source = source_parent.join("资料");
        fs::create_dir_all(source.join("嵌套").join("empty")).expect("nested empty tree");
        fs::write(source.join("根.txt"), b"root file bytes").expect("root file");
        fs::write(source.join("嵌套").join("内容.bin"), b"nested file bytes").expect("nested file");
        let claim_path =
            source_claim::planned_claim_path(&source, "directory-move-test").expect("claim path");
        let expected = identity::capture_namespace_identity_only(&source, None)
            .expect("directory namespace identity");
        let mut claim = source_claim::claim_source_at(
            &source,
            &expected,
            &claim_path,
            "directory-move-test",
            None,
        )
        .expect("directory source claim");
        let target_parent =
            VerifiedDirectory::open_existing(&target_parent_path).expect("target parent handle");
        let mut phases = Vec::new();
        let mut progress_events = Vec::new();
        let mut observer = |event: crate::fs_safety::FileOperationEvent| {
            match event {
                crate::fs_safety::FileOperationEvent::CopySession(_)
                | crate::fs_safety::FileOperationEvent::Published(_) => {}
                crate::fs_safety::FileOperationEvent::DurableRange(_)
                | crate::fs_safety::FileOperationEvent::ReplacementPrepared { .. } => {
                    unreachable!()
                }
                crate::fs_safety::FileOperationEvent::Phase(phase) => phases.push(phase),
                crate::fs_safety::FileOperationEvent::Progress(progress) => {
                    progress_events.push(progress)
                }
            }
            Ok(())
        };

        copy_commit_claim(
            &mut claim,
            target_parent,
            std::ffi::OsStr::new("资料"),
            None,
            Some(&mut observer),
        )
        .expect("staged directory move");

        let target = target_parent_path.join("资料");
        assert_eq!(
            fs::read(target.join("根.txt")).expect("root target"),
            b"root file bytes"
        );
        assert_eq!(
            fs::read(target.join("嵌套").join("内容.bin")).expect("nested target"),
            b"nested file bytes"
        );
        assert!(target.join("嵌套").join("empty").is_dir());
        assert!(!source.exists());
        drop(claim);
        assert!(!claim_path.exists());
        assert_eq!(
            phases,
            [
                "copying",
                "target_committed",
                "source_cleanup_pending",
                "completed"
            ]
        );
        let copied = progress_events
            .iter()
            .rfind(|progress| progress.stage == "copying")
            .expect("final copying progress");
        assert_eq!(copied.processed_items, 4);
        assert_eq!(
            copied.processed_bytes,
            b"root file bytes".len() as u64 + b"nested file bytes".len() as u64
        );
        assert_eq!(copied.total_items, Some(4));
        assert_eq!(copied.total_bytes, Some(copied.processed_bytes));
        let retired = progress_events
            .iter()
            .rfind(|progress| progress.stage == "source_retirement")
            .expect("final source-retirement progress");
        assert_eq!(retired.processed_items, 4);
        assert_eq!(retired.total_items, Some(4));
        assert_eq!(retired.processed_bytes, copied.processed_bytes);
        assert_eq!(retired.total_bytes, Some(copied.processed_bytes));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn staged_directory_move_cancel_before_publish_restores_source_and_removes_stage() {
        let root = fixture("directory-cancel");
        let source_parent = root.join("source");
        let target_parent_path = root.join("target");
        fs::create_dir(&source_parent).expect("source parent");
        fs::create_dir(&target_parent_path).expect("target parent");
        let source = source_parent.join("tree");
        fs::create_dir(&source).expect("source directory");
        fs::write(source.join("one.txt"), b"one").expect("first file");
        fs::write(source.join("two.txt"), b"two").expect("second file");
        let claim_path =
            source_claim::planned_claim_path(&source, "directory-cancel-test").expect("claim path");
        let expected = identity::capture_namespace_identity_only(&source, None)
            .expect("directory namespace identity");
        let mut claim = source_claim::claim_source_at(
            &source,
            &expected,
            &claim_path,
            "directory-cancel-test",
            None,
        )
        .expect("directory source claim");
        let target_parent =
            VerifiedDirectory::open_existing(&target_parent_path).expect("target parent handle");
        let _serial = super::super::atomic_move::test_faults::lock();
        super::super::atomic_move::test_faults::set_fault(Some(
            super::super::atomic_move::test_faults::AtomicFaultPoint::CancelDirectoryCopyAfterEntry,
        ));
        let result = copy_commit_claim(
            &mut claim,
            target_parent,
            std::ffi::OsStr::new("tree"),
            None,
            None,
        );
        super::super::atomic_move::test_faults::set_fault(None);

        assert!(matches!(result, Err(AtomicMoveError::Cancelled)));
        assert_eq!(
            fs::read(source.join("one.txt")).expect("source restored"),
            b"one"
        );
        assert!(!target_parent_path.join("tree").exists());
        assert!(!claim_path.exists());
        drop(claim);
        let _ = fs::remove_dir_all(root);
    }

    fn run_directory_copy_tree_verification_fault(
        label: &str,
        point: super::super::atomic_move::test_faults::AtomicFaultPoint,
    ) -> (Result<(), AtomicMoveError>, PathBuf, PathBuf, PathBuf) {
        let root = fixture(label);
        let source_parent = root.join("source");
        let target_parent_path = root.join("target");
        fs::create_dir(&source_parent).expect("source parent");
        fs::create_dir(&target_parent_path).expect("target parent");
        let source = source_parent.join("tree");
        fs::create_dir(&source).expect("source directory");
        fs::write(source.join("payload.bin"), b"same-size source payload").expect("source payload");
        let expected = identity::capture_namespace_identity_only(&source, None)
            .expect("directory namespace identity");
        let target_parent =
            VerifiedDirectory::open_existing(&target_parent_path).expect("target parent handle");
        let _serial = super::super::atomic_move::test_faults::lock();
        super::super::atomic_move::test_faults::set_fault(Some(point));
        let result = copy_commit_source_preserving_path(
            &source,
            Some(&expected),
            target_parent,
            std::ffi::OsStr::new("tree"),
            None,
            None,
        );
        super::super::atomic_move::test_faults::set_fault(None);
        (result, root, source, target_parent_path.join("tree"))
    }

    #[test]
    fn directory_tree_verification_rejects_same_size_source_content_change() {
        let (result, root, source, target) = run_directory_copy_tree_verification_fault(
            "directory-same-size-source-change",
            super::super::atomic_move::test_faults::AtomicFaultPoint::
                MutateDirectorySourceSameSizeAfterCopy,
        );

        assert!(matches!(
            result,
            Err(AtomicMoveError::CopyVerificationFailed)
        ));
        assert_eq!(
            fs::metadata(source.join("payload.bin"))
                .expect("source metadata")
                .len(),
            b"same-size source payload".len() as u64
        );
        assert_ne!(
            fs::read(source.join("payload.bin")).expect("mutated source"),
            b"same-size source payload"
        );
        assert!(!target.exists(), "changed source content must not publish");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn directory_tree_verification_rejects_same_size_staging_tamper() {
        let (result, root, source, target) = run_directory_copy_tree_verification_fault(
            "directory-same-size-staging-tamper",
            super::super::atomic_move::test_faults::AtomicFaultPoint::
                TamperDirectoryStagingSameSizeBeforeVerify,
        );

        assert!(matches!(
            result,
            Err(AtomicMoveError::CopyVerificationFailed)
        ));
        assert_eq!(
            fs::read(source.join("payload.bin")).expect("retained source"),
            b"same-size source payload"
        );
        assert!(
            !target.exists(),
            "tampered staging content must not publish"
        );
        assert!(fs::read_dir(target.parent().expect("target parent"))
            .expect("inspect staging cleanup")
            .all(|entry| !entry
                .expect("read target parent entry")
                .file_name()
                .to_string_lossy()
                .starts_with(".fylura-stage-")));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn ordinary_file_copy_rejects_rebound_stage_writer_before_verification() {
        let root = fixture("file-stage-writer");
        let source = root.join("source");
        let destination = root.join("destination");
        fs::create_dir(&destination).unwrap();
        fs::write(&source, b"original").unwrap();
        let parent = VerifiedDirectory::open_existing(&destination).unwrap();
        let expected = identity::capture_identity(&source, None).unwrap();
        let mut blocked = None;
        let mut observer = |event| {
            if let crate::fs_safety::FileOperationEvent::Progress(progress) = event {
                if progress.stage == "copying" && progress.processed_items == 1 && blocked.is_none()
                {
                    let stage = fs::read_dir(&destination)
                        .unwrap()
                        .next()
                        .unwrap()
                        .unwrap()
                        .path();
                    assert!(stage
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with(".fylura-stage-"));
                    blocked = Some(fs::write(stage, b"incoming").is_err());
                }
            }
            Ok(())
        };
        copy_commit_source_preserving_path(
            &source,
            Some(&expected),
            parent,
            std::ffi::OsStr::new("published"),
            None,
            Some(&mut observer),
        )
        .unwrap();
        assert_eq!(fs::read(&source).unwrap(), b"original");
        assert_eq!(
            fs::read(destination.join("published")).unwrap(),
            b"original"
        );
        assert_eq!(blocked, Some(true));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn directory_copy_rejects_rebound_stage_after_verification() {
        check_directory_stage_binding(false);
    }

    #[test]
    fn directory_move_rejects_rebound_stage_even_with_matching_contents() {
        check_directory_stage_binding(true);
    }

    fn check_directory_stage_binding(moving: bool) {
        let root = fixture("directory-stage-binding");
        let source = root.join("source");
        let destination = root.join("destination");
        let displaced = root.join("displaced");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&destination).unwrap();
        fs::write(source.join("data"), b"original").unwrap();
        let parent = VerifiedDirectory::open_existing(&destination).unwrap();
        let expected = identity::capture_namespace_identity_only(&source, None).unwrap();
        let name = std::ffi::OsStr::new("published");
        let point = if moving {
            "publishing"
        } else {
            "verify_source"
        };
        let incoming = if moving { b"original" } else { b"incoming" };
        let mut replacement = None;
        let mut observer = |event| {
            if let crate::fs_safety::FileOperationEvent::Progress(progress) = event {
                if progress.stage == point && replacement.is_none() {
                    let stage = fs::read_dir(&destination)
                        .unwrap()
                        .next()
                        .unwrap()
                        .unwrap()
                        .path();
                    assert!(stage
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with(".fylura-stage-"));
                    fs::rename(&stage, &displaced).unwrap();
                    fs::create_dir(&stage).unwrap();
                    fs::write(stage.join("data"), incoming).unwrap();
                    replacement = Some(stage);
                }
            }
            Ok(())
        };
        let result = if moving {
            let claim_path = source_claim::planned_claim_path(&source, "stage-binding").unwrap();
            let mut claim = source_claim::claim_source_at(
                &source,
                &expected,
                &claim_path,
                "stage-binding",
                None,
            )
            .unwrap();
            copy_commit_claim(&mut claim, parent, name, None, Some(&mut observer))
        } else {
            copy_commit_source_preserving_path(
                &source,
                Some(&expected),
                parent,
                name,
                None,
                Some(&mut observer),
            )
        };
        let stage = replacement.expect("observer must have displaced the verified directory");
        assert!(
            matches!(result, Err(AtomicMoveError::StagingIdentityChanged)),
            "{result:?}"
        );
        assert_eq!(fs::read(source.join("data")).unwrap(), b"original");
        assert_eq!(fs::read(displaced.join("data")).unwrap(), b"original");
        assert_eq!(fs::read(stage.join("data")).unwrap(), incoming);
        assert!(!destination.join(name).exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn staged_directory_move_source_cleanup_fault_keeps_both_recoverable_copies() {
        let root = fixture("directory-cleanup-fault");
        let source_parent = root.join("source");
        let target_parent_path = root.join("target");
        fs::create_dir(&source_parent).expect("source parent");
        fs::create_dir(&target_parent_path).expect("target parent");
        let source = source_parent.join("tree");
        fs::create_dir(&source).expect("source directory");
        fs::write(source.join("file.txt"), b"recoverable bytes").expect("source file");
        let claim_path = source_claim::planned_claim_path(&source, "directory-cleanup-test")
            .expect("claim path");
        let expected = identity::capture_namespace_identity_only(&source, None)
            .expect("directory namespace identity");
        let mut claim = source_claim::claim_source_at(
            &source,
            &expected,
            &claim_path,
            "directory-cleanup-test",
            None,
        )
        .expect("directory source claim");
        let target_parent =
            VerifiedDirectory::open_existing(&target_parent_path).expect("target parent handle");
        let _serial = super::super::atomic_move::test_faults::lock();
        super::super::atomic_move::test_faults::set_fault(Some(
            super::super::atomic_move::test_faults::AtomicFaultPoint::SourceCleanup,
        ));
        let result = copy_commit_claim(
            &mut claim,
            target_parent,
            std::ffi::OsStr::new("tree"),
            None,
            None,
        );
        super::super::atomic_move::test_faults::set_fault(None);

        assert!(matches!(
            result,
            Err(AtomicMoveError::TargetCommittedSourceCleanupPending)
        ));
        assert_eq!(
            fs::read(target_parent_path.join("tree").join("file.txt")).expect("target"),
            b"recoverable bytes"
        );
        assert!(claim_path.exists());
        assert!(!source.exists());
        drop(claim);
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(windows)]
    fn mutate_claimed_directory_after_target_commit(
        point: source_claim::ClaimTestPoint,
        _source: &std::path::Path,
        claim: &std::path::Path,
    ) {
        if point == source_claim::ClaimTestPoint::AfterTargetCommitBeforeSourceCleanup {
            fs::write(
                claim.join("nested").join("file.txt"),
                b"changed after publish",
            )
            .expect("mutate claimed source after target commit");
        }
    }

    #[test]
    #[cfg(windows)]
    fn source_tree_mutation_after_target_commit_preserves_claim_and_target() {
        let _serial = source_claim::lock_claim_test_hooks();
        let root = fixture("directory-source-mutation-after-commit");
        let source_parent = root.join("source");
        let target_parent_path = root.join("target");
        fs::create_dir(&source_parent).expect("source parent");
        fs::create_dir(&target_parent_path).expect("target parent");
        let source = source_parent.join("tree");
        fs::create_dir_all(source.join("nested")).expect("nested source");
        fs::write(source.join("nested").join("file.txt"), b"stable source").expect("source file");
        let target = target_parent_path.join("tree");
        let claim_path =
            source_claim::planned_claim_path(&source, "directory-mutation-after-commit")
                .expect("claim path");
        let expected = identity::capture_namespace_identity_only(&source, None)
            .expect("directory namespace identity");
        let mut claim = source_claim::claim_source_at(
            &source,
            &expected,
            &claim_path,
            "directory-mutation-after-commit",
            None,
        )
        .expect("source claim");
        let target_parent =
            VerifiedDirectory::open_existing(&target_parent_path).expect("target parent handle");

        source_claim::set_claim_test_hook(Some(mutate_claimed_directory_after_target_commit));
        let result = copy_commit_claim(
            &mut claim,
            target_parent,
            std::ffi::OsStr::new("tree"),
            None,
            None,
        );
        source_claim::set_claim_test_hook(None);

        assert!(
            matches!(
                result,
                Err(AtomicMoveError::TargetCommittedSourceDeleteFailed(_))
            ),
            "{result:?}"
        );
        assert_eq!(
            fs::read(target.join("nested").join("file.txt")).expect("committed target"),
            b"stable source"
        );
        assert_eq!(
            fs::read(claim_path.join("nested").join("file.txt")).expect("retained claim"),
            b"changed after publish"
        );
        assert!(!source.exists());
        drop(claim);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn native_cross_volume_directory_move_runs_when_an_isolated_volume_is_available() {
        use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};

        let source_root = fixture("native-cross-volume-source");
        let source_identity = identity::capture_namespace_identity_only(&source_root, None)
            .expect("source volume identity");
        let drive_mask = unsafe { GetLogicalDrives() };
        let Some(target_fixture) = (b'A'..=b'Z').find_map(|letter| {
            if drive_mask & (1 << (letter - b'A')) == 0 {
                return None;
            }
            let drive_root = PathBuf::from(format!("{}:\\", letter as char));
            let wide = source_claim::windows_wide_path(&drive_root);
            // DRIVE_REMOVABLE and DRIVE_FIXED are the only filesystem classes
            // this destructive fixture accepts; network and optical targets
            // remain outside the automated native volume test.
            if !matches!(unsafe { GetDriveTypeW(wide.as_ptr()) }, 2 | 3) {
                return None;
            }
            let volume = identity::capture_namespace_identity_only(&drive_root, None).ok()?;
            if volume.platform_volume_id == source_identity.platform_volume_id {
                return None;
            }
            let fixture = drive_root.join(format!("Fylura-QA-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&fixture).ok().map(|_| fixture)
        }) else {
            eprintln!("UNVERIFIED: no writable independent local volume was available");
            let _ = fs::remove_dir_all(source_root);
            return;
        };

        let source = source_root.join("source tree");
        fs::create_dir_all(source.join("嵌套").join("empty")).expect("nested empty directory");
        fs::write(source.join("根.txt"), b"cross-volume source content").expect("root file");
        fs::write(source.join("嵌套").join("內容.bin"), b"nested content").expect("nested file");
        let target_parent_path = target_fixture.join("destination");
        fs::create_dir(&target_parent_path).expect("target parent");
        let target_parent =
            VerifiedDirectory::open_existing(&target_parent_path).expect("verified target");
        let target = target_parent_path.join("source tree");
        let claim_path = source_claim::planned_claim_path(&source, "native-cross-volume")
            .expect("source claim path");
        let expected = identity::capture_namespace_identity_only(&source, None)
            .expect("directory namespace identity");
        let mut phases = Vec::new();
        let mut observer = |event: crate::fs_safety::FileOperationEvent| {
            if let crate::fs_safety::FileOperationEvent::Phase(phase) = event {
                phases.push(phase);
            }
            Ok(())
        };

        crate::fs_safety::atomic_move::atomic_move_with_verified_destination_for_transfer(
            &source,
            &target,
            Some(&expected),
            Some(&claim_path),
            None,
            Some(&mut observer),
            super::super::atomic_move::AtomicMoveOperation::Move,
            None,
            Some(target_parent.identity()),
        )
        .expect("native cross-volume directory move");

        assert!(!source.exists());
        assert!(!claim_path.exists());
        assert_eq!(
            fs::read(target.join("根.txt")).expect("root file"),
            b"cross-volume source content"
        );
        assert_eq!(
            fs::read(target.join("嵌套").join("內容.bin")).expect("nested file"),
            b"nested content"
        );
        assert!(target.join("嵌套").join("empty").is_dir());
        assert!(phases.contains(&"source_cleanup_pending".to_string()));
        let _ = fs::remove_dir_all(source_root);
        let _ = fs::remove_dir_all(target_fixture);
    }

    #[test]
    fn staging_path_replacement_is_detected_and_replacement_is_never_committed() {
        let root = fixture("replacement");
        let parent = VerifiedDirectory::open_existing(&root).expect("parent");
        let mut staging =
            StagingFile::create(&parent, std::ffi::OsStr::new("target.txt")).expect("staging");
        staging
            .handle
            .write_all(b"original staging")
            .expect("write");
        staging.handle.sync_all().expect("sync");
        let expected = identity::capture_identity_from_handle(&staging.handle, &staging.path, None)
            .expect("identity");
        staging.verified_identity = Some(expected);
        let displaced = root.join("displaced-stage");
        fs::rename(&staging.path, &displaced).expect("displace staging");
        fs::write(&staging.path, b"replacement staging").expect("replacement");

        assert!(matches!(
            staging.verify_path_binding(None),
            Err(AtomicMoveError::StagingIdentityChanged)
        ));
        assert!(!root.join("target.txt").exists());
        assert_eq!(
            fs::read(&staging.path).expect("replacement"),
            b"replacement staging"
        );
        drop(staging);
        assert!(!displaced.exists());
        let _ = fs::remove_dir_all(root);
    }

    fn run_post_commit_fault(
        label: &str,
        point: super::super::atomic_move::test_faults::AtomicFaultPoint,
    ) -> (Result<(), AtomicMoveError>, PathBuf, PathBuf, PathBuf) {
        let root = fixture(label);
        let source = root.join("source.txt");
        let target = root.join("target.txt");
        fs::write(&source, b"post-commit payload").expect("source");
        let claim = source_claim::planned_claim_path(&source, label).expect("claim path");
        super::super::atomic_move::test_faults::set_fault(Some(point));
        let result = copy_commit_move_with_claim_path(&source, &target, None, Some(&claim), None);
        super::super::atomic_move::test_faults::set_fault(None);
        (result, root, target, claim)
    }

    #[test]
    fn durability_fault_after_commit_never_reports_rollback() {
        let _serial = super::super::atomic_move::test_faults::lock();
        let (result, root, target, claim) = run_post_commit_fault(
            "durability-fault",
            super::super::atomic_move::test_faults::AtomicFaultPoint::TargetDurability,
        );
        assert!(matches!(
            result,
            Err(AtomicMoveError::TargetCommittedDurabilityUnknown)
        ));
        assert_eq!(
            fs::read(target).expect("committed target"),
            b"post-commit payload"
        );
        assert!(claim.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn identity_fault_after_commit_never_reports_rollback() {
        let _serial = super::super::atomic_move::test_faults::lock();
        let (result, root, target, claim) = run_post_commit_fault(
            "identity-fault",
            super::super::atomic_move::test_faults::AtomicFaultPoint::TargetIdentity,
        );
        assert!(matches!(
            result,
            Err(AtomicMoveError::TargetCommittedIdentityMismatch)
        ));
        assert_eq!(
            fs::read(target).expect("committed target"),
            b"post-commit payload"
        );
        assert!(claim.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cleanup_fault_after_commit_is_source_cleanup_pending() {
        let _serial = super::super::atomic_move::test_faults::lock();
        let (result, root, target, claim) = run_post_commit_fault(
            "cleanup-fault",
            super::super::atomic_move::test_faults::AtomicFaultPoint::SourceCleanup,
        );
        assert!(matches!(
            result,
            Err(AtomicMoveError::TargetCommittedSourceCleanupPending)
        ));
        assert_eq!(
            fs::read(target).expect("committed target"),
            b"post-commit payload"
        );
        assert!(claim.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(windows)]
    fn mutate_claimed_file_dacl_after_target_commit(
        point: source_claim::ClaimTestPoint,
        _source: &std::path::Path,
        claim: &std::path::Path,
    ) {
        if point == source_claim::ClaimTestPoint::AfterTargetCommitBeforeSourceCleanup {
            let result = std::process::Command::new("icacls")
                .arg(claim.join("nested").join("file.txt"))
                .args(["/grant", "*S-1-5-32-545:(W)"])
                .output()
                .expect("change the claimed source DACL after publication");
            assert!(
                result.status.success(),
                "could not mutate the claimed source DACL: {}",
                String::from_utf8_lossy(&result.stderr).trim()
            );
        }
    }

    #[test]
    #[cfg(windows)]
    fn source_dacl_change_does_not_block_standard_move_cleanup() {
        let _serial = source_claim::lock_claim_test_hooks();
        let root = fixture("directory-dacl-mutation-after-commit");
        let source_parent = root.join("source");
        let target_parent_path = root.join("target");
        fs::create_dir(&source_parent).expect("source parent");
        fs::create_dir(&target_parent_path).expect("target parent");
        let source = source_parent.join("tree");
        fs::create_dir_all(source.join("nested")).expect("nested source");
        fs::write(source.join("nested").join("file.txt"), b"stable source").expect("source file");
        let target = target_parent_path.join("tree");
        let claim_path = source_claim::planned_claim_path(&source, "directory-dacl-after-commit")
            .expect("claim path");
        let expected = identity::capture_namespace_identity_only(&source, None)
            .expect("directory namespace identity");
        let mut claim = source_claim::claim_source_at(
            &source,
            &expected,
            &claim_path,
            "directory-dacl-after-commit",
            None,
        )
        .expect("source claim");
        let target_parent =
            VerifiedDirectory::open_existing(&target_parent_path).expect("target parent handle");

        source_claim::set_claim_test_hook(Some(mutate_claimed_file_dacl_after_target_commit));
        let result = copy_commit_claim(
            &mut claim,
            target_parent,
            std::ffi::OsStr::new("tree"),
            None,
            None,
        );
        source_claim::set_claim_test_hook(None);

        assert!(
            result.is_ok(),
            "cross-volume Move uses destination inheritance and must not depend on copying or preserving the source DACL: {result:?}"
        );
        assert_eq!(
            fs::read(target.join("nested").join("file.txt")).expect("committed target"),
            b"stable source"
        );
        assert!(
            !source.exists(),
            "source cleanup occurs only after the verified target commit"
        );
        assert!(
            claim.is_deleted(),
            "the verified claim handle must be retired"
        );
        // Windows keeps a delete-pending directory visible while its claim
        // handle remains open. Production drops this claim as the transfer
        // returns; match that lifetime before asserting namespace removal.
        drop(claim);
        assert!(
            !claim_path.exists(),
            "the successful Move must retire its private source claim"
        );
        let _ = fs::remove_dir_all(root);
    }
}
