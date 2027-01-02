use std::{
    ffi::OsStr,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    sync::atomic::{AtomicBool, Ordering as AtomicOrdering},
    time::UNIX_EPOCH,
};
use thiserror::Error;

const SAMPLE_SIZE: u64 = 1024 * 1024;
const HASH_BUFFER_SIZE: usize = 1024 * 1024;
pub const DIRECTORY_IDENTITY_BUFFER_BATCH_SIZE: usize = 5000;
pub const DIRECTORY_IDENTITY_DEPTH_LIMIT: usize = 64;
pub const DIRECTORY_ENTRY_NAME_MEMORY_BUDGET_BYTES: usize = 64 * 1024 * 1024;

/// Bounds directory-name storage kept by active traversal frames.
#[derive(Default)]
pub struct DirectoryEntryNameBudget {
    used_bytes: usize,
}

impl DirectoryEntryNameBudget {
    pub fn reserve(&mut self, name_bytes: usize) -> Option<usize> {
        let reserved = name_bytes.checked_add(128)?;
        let next = self.used_bytes.checked_add(reserved)?;
        if next > DIRECTORY_ENTRY_NAME_MEMORY_BUDGET_BYTES {
            return None;
        }
        self.used_bytes = next;
        Some(reserved)
    }

    pub fn release(&mut self, reserved: usize) {
        self.used_bytes = self.used_bytes.saturating_sub(reserved);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ExpectedFileIdentity {
    pub size: u64,
    pub modified_ns: Option<i128>,
    pub platform_volume_id: Option<String>,
    pub platform_file_id: Option<String>,
    pub sample_hash: Option<String>,
    pub full_hash: Option<String>,
}

/// Namespace facts used to bind a mutation to one filesystem object without
/// reading its bytes.  Content verification is intentionally a separate
/// decision because rename, move, trash, restore, and delete do not need an
/// O(file-size) read before their PREPARED journal row is durable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamespaceIdentity {
    pub size: u64,
    pub modified_ns: Option<i128>,
    pub platform_volume_id: Option<String>,
    pub platform_file_id: Option<String>,
}

/// Optional byte-equivalence evidence used by copy/duplicate, cross-volume
/// staging, and recovery.  A missing hash is meaningful: it says that this
/// operation has not requested content verification yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentVerificationIdentity {
    pub sample_hash: Option<String>,
    pub full_hash: Option<String>,
}

impl NamespaceIdentity {
    fn into_expected(self) -> ExpectedFileIdentity {
        ExpectedFileIdentity {
            size: self.size,
            modified_ns: self.modified_ns,
            platform_volume_id: self.platform_volume_id,
            platform_file_id: self.platform_file_id,
            sample_hash: None,
            full_hash: None,
        }
    }
}

#[derive(Debug, Error)]
pub enum IdentityError {
    #[error("source_missing")]
    SourceMissing,
    #[error("symlink_or_reparse_point")]
    Symlink,
    #[error("unsupported_file_type")]
    UnsupportedFileType,
    #[error("directory_manifest_name_encoding_failed")]
    DirectoryManifestNameEncodingFailed,
    #[error("identity_cancelled")]
    Cancelled,
    #[error("content_read_rejected: {0}")]
    ContentReadRejected(&'static str),
    #[error("io: {0}")]
    Io(#[from] io::Error),
}

pub fn capture_identity(
    path: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<ExpectedFileIdentity, IdentityError> {
    ensure_supported_entry(path)?;
    if is_cancelled(cancel) {
        return Err(IdentityError::Cancelled);
    }
    #[cfg(windows)]
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            IdentityError::SourceMissing
        } else {
            IdentityError::Io(error)
        }
    })?;
    #[cfg(not(windows))]
    let (metadata, expected) =
        super::physical::capture_library_observation(path).map_err(|error| {
            use super::physical::PhysicalIdentityError as P;
            match error {
                P::Missing => IdentityError::SourceMissing,
                P::UnsupportedLink => IdentityError::Symlink,
                P::UnsupportedType => IdentityError::UnsupportedFileType,
                P::Io(error) => IdentityError::Io(error),
            }
        })?;
    let (size, sample_hash, full_hash) = if metadata.is_file() {
        #[cfg(windows)]
        {
            let handle = crate::platform::windows::cloud_metadata::open_transfer_content(path)?;
            return capture_identity_from_handle(&handle, path, cancel);
        }
        #[cfg(not(windows))]
        with_hash_file(path, |file| {
            super::physical::verify_content_handle(path, &file, &expected)?;
            let hashes = hash_file_reader(file.try_clone()?, metadata.len(), cancel)?;
            super::physical::verify_content_handle(path, &file, &expected)?;
            Ok(hashes)
        })?
    } else if metadata.is_dir() {
        hash_directory(path, cancel)?
    } else {
        return Err(IdentityError::UnsupportedFileType);
    };
    let (platform_volume_id, platform_file_id) = platform_ids(path, &metadata);
    Ok(ExpectedFileIdentity {
        size,
        modified_ns: modified_ns(&metadata),
        platform_volume_id,
        platform_file_id,
        sample_hash: Some(sample_hash),
        full_hash: Some(full_hash),
    })
}

/// Captures only namespace metadata.  Unlike `capture_identity`, this never
/// opens a regular file for content reads and never walks a directory tree.
#[cfg(windows)]
pub fn capture_namespace_identity_only(
    path: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<ExpectedFileIdentity, IdentityError> {
    if is_cancelled(cancel) {
        return Err(IdentityError::Cancelled);
    }
    let handle = windows_identity_handle(path).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            IdentityError::SourceMissing
        } else {
            IdentityError::Io(e)
        }
    })?;
    capture_namespace_identity_from_handle(&handle, path, cancel)
}

#[cfg(not(windows))]
pub fn capture_namespace_identity_only(
    path: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<ExpectedFileIdentity, IdentityError> {
    if is_cancelled(cancel) {
        return Err(IdentityError::Cancelled);
    }
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            IdentityError::SourceMissing
        } else {
            IdentityError::Io(error)
        }
    })?;
    if !(metadata.is_file() || metadata.is_dir() || metadata.file_type().is_symlink()) {
        return Err(IdentityError::UnsupportedFileType);
    }
    Ok(NamespaceIdentity {
        size: metadata.len(),
        modified_ns: modified_ns(&metadata),
        platform_volume_id: platform_volume_id(path, &metadata),
        platform_file_id: platform_file_id(path, &metadata),
    }
    .into_expected())
}

/// After verification through the still-open claim handle, check the
/// directory entry against that handle. This function never authorizes an
/// independent copy, a new claim, or historical recovery.
pub(crate) fn verified_claim_path_matches(
    verified: &ExpectedFileIdentity,
    path: &Path,
    cancel: Option<&AtomicBool>,
    retained_regular_file: bool,
) -> Result<bool, IdentityError> {
    #[cfg(windows)]
    if retained_regular_file
        && verified.full_hash.is_some()
        && verified.modified_ns.is_some()
        && verified
            .platform_file_id
            .as_deref()
            .is_some_and(|id| !id.is_empty() && id != "0")
        && verified
            .platform_volume_id
            .as_deref()
            .is_some_and(|id| !id.is_empty() && id != "0")
    {
        ensure_supported_entry(path)?;
        let actual = capture_namespace_identity_only(path, cancel)?;
        return Ok(verified.platform_volume_id == actual.platform_volume_id
            && verified.platform_file_id == actual.platform_file_id
            && verified.size == actual.size
            && verified.modified_ns == actual.modified_ns);
    }
    #[cfg(not(windows))]
    let _ = retained_regular_file;
    let observed = if verified.full_hash.is_some() || verified.sample_hash.is_some() {
        capture_namespace_identity(path, cancel)
    } else {
        capture_namespace_identity_only(path, cancel)
    }?;
    Ok(identity_matches(verified, &observed))
}

pub fn identity_matches(expected: &ExpectedFileIdentity, actual: &ExpectedFileIdentity) -> bool {
    identity_components_match(expected, actual)
        && modified_time_matches(expected.modified_ns, actual.modified_ns)
}

/// Recovery can observe a filesystem move whose timestamp was refreshed by
/// the operating system or by the crash-recovery fixture itself. Permit only
/// a small forward adjustment while still rejecting stale or older replacements.
pub fn recovery_identity_matches(
    expected: &ExpectedFileIdentity,
    actual: &ExpectedFileIdentity,
) -> bool {
    identity_components_match(expected, actual)
        && recovery_modified_time_matches(expected.modified_ns, actual.modified_ns)
}

fn identity_components_match(
    expected: &ExpectedFileIdentity,
    actual: &ExpectedFileIdentity,
) -> bool {
    let platform_matches = optional_identity_field_matches(
        expected.platform_volume_id.as_deref(),
        actual.platform_volume_id.as_deref(),
    ) && optional_identity_field_matches(
        expected.platform_file_id.as_deref(),
        actual.platform_file_id.as_deref(),
    );
    let content_matches = optional_identity_field_matches(
        expected.sample_hash.as_deref(),
        actual.sample_hash.as_deref(),
    ) && optional_identity_field_matches(
        expected.full_hash.as_deref(),
        actual.full_hash.as_deref(),
    );
    expected.size == actual.size && platform_matches && content_matches
}

fn modified_time_matches(expected: Option<i128>, actual: Option<i128>) -> bool {
    expected.is_none_or(|expected| actual == Some(expected))
}

fn recovery_modified_time_matches(expected: Option<i128>, actual: Option<i128>) -> bool {
    const MAX_FORWARD_ADJUSTMENT_NS: i128 = 5_000_000_000;

    match (expected, actual) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(expected), Some(actual)) => {
            actual == expected
                || (actual > expected && actual - expected <= MAX_FORWARD_ADJUSTMENT_NS)
        }
    }
}

fn optional_identity_field_matches(expected: Option<&str>, actual: Option<&str>) -> bool {
    expected.is_none() || expected == actual
}

pub fn content_identity_matches(
    expected: &ExpectedFileIdentity,
    actual: &ExpectedFileIdentity,
) -> bool {
    expected.size == actual.size
        && expected
            .sample_hash
            .as_deref()
            .is_none_or(|expected| actual.sample_hash.as_deref() == Some(expected))
        && expected
            .full_hash
            .as_deref()
            .is_none_or(|expected| actual.full_hash.as_deref() == Some(expected))
}

pub fn ensure_supported_entry(path: &Path) -> Result<(), IdentityError> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            IdentityError::SourceMissing
        } else {
            IdentityError::Io(error)
        }
    })?;
    if metadata.file_type().is_symlink() || is_reparse_point(path, &metadata) {
        return Err(IdentityError::Symlink);
    }
    if !metadata.is_file() && !metadata.is_dir() {
        return Err(IdentityError::UnsupportedFileType);
    }
    Ok(())
}

// Share the same platform-specific opening and materialization checks for
// ordinary identity capture and bounded, full-hash-only comparisons.
fn with_hash_file<T>(
    path: &Path,
    read: impl FnOnce(File) -> Result<T, IdentityError>,
) -> Result<T, IdentityError> {
    #[cfg(target_os = "macos")]
    {
        let file = crate::platform::macos::file_semantics::open_content_read(path)
            .map_err(IdentityError::ContentReadRejected)?;
        read(file)
    }

    #[cfg(not(target_os = "macos"))]
    {
        #[cfg(windows)]
        {
            let file = crate::platform::windows::cloud_metadata::open_transfer_content(path)?;
            crate::platform::windows::cloud_metadata::with_transfer_content_read(&file, || {
                read(file.try_clone()?)
            })
        }
        #[cfg(not(windows))]
        {
            let file = File::open(path)?;
            read(file)
        }
    }
}

/// Captures the physical identity of a namespace object without following a
/// final symlink.  Regular files and directories retain the existing complete
/// content identity; a symlink is represented by its lstat size/time and
/// platform device/inode because following its target would violate mutation
/// semantics.
pub fn capture_namespace_identity(
    path: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<ExpectedFileIdentity, IdentityError> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            IdentityError::SourceMissing
        } else {
            IdentityError::Io(error)
        }
    })?;
    if metadata.file_type().is_symlink() {
        #[cfg(not(target_os = "macos"))]
        return Err(IdentityError::Symlink);
        #[cfg(target_os = "macos")]
        {
            if is_cancelled(cancel) {
                return Err(IdentityError::Cancelled);
            }
            let target = fs::read_link(path)?;
            let target = raw_os_name_bytes(target.as_os_str())?;
            let mut hasher = blake3::Hasher::new();
            hasher.update(b"symlink\0");
            hasher.update(&(target.len() as u64).to_le_bytes());
            hasher.update(&target);
            let hash = hasher.finalize().to_hex().to_string();
            return Ok(ExpectedFileIdentity {
                size: metadata.len(),
                modified_ns: modified_ns(&metadata),
                platform_volume_id: platform_volume_id(path, &metadata),
                platform_file_id: platform_file_id(path, &metadata),
                sample_hash: Some(hash.clone()),
                full_hash: Some(hash),
            });
        }
    }
    capture_identity(path, cancel)
}

fn file_hasher(size: u64) -> blake3::Hasher {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"file\0");
    hasher.update(&size.to_le_bytes());
    hasher
}

/// Establish read permission and sharing without consuming any file bytes.
/// A deferred digest never substitutes for a denied read handle.
pub(crate) fn probe_file_read(path: &Path) -> Result<(), IdentityError> {
    ensure_supported_entry(path)?;
    with_hash_file(path, |file| {
        if !file.metadata()?.is_file() {
            return Err(IdentityError::UnsupportedFileType);
        }
        Ok(())
    })
}

/// Reads at most the admitted size, without the sample hash's tail reread.
/// A changing file or an interrupted read must never publish a partial digest.
pub(crate) fn bounded_file_hash(
    path: &Path,
    expected: &super::physical::PhysicalFileIdentity,
    stopped: impl Fn() -> bool,
) -> Result<String, IdentityError> {
    ensure_supported_entry(path)?;
    let size = expected.size;
    with_hash_file(path, |mut file| {
        super::physical::verify_content_handle(path, &file, expected)?;
        let before = file.metadata()?;
        if !before.is_file() || before.len() != size {
            return Err(IdentityError::UnsupportedFileType);
        }
        let mut hasher = file_hasher(size);
        let mut buffer = vec![0; size.min(HASH_BUFFER_SIZE as u64) as usize];
        let mut remaining = size;
        while remaining > 0 {
            if stopped() {
                return Err(IdentityError::Cancelled);
            }
            let len = remaining.min(buffer.len() as u64) as usize;
            let n = file.read(&mut buffer[..len])?;
            if n == 0 {
                return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
            }
            hasher.update(&buffer[..n]);
            remaining -= n as u64;
        }
        if stopped() {
            return Err(IdentityError::Cancelled);
        }
        let after = file.metadata()?;
        if before.modified()? != after.modified()? || after.len() != size {
            return Err(io::Error::from(io::ErrorKind::InvalidData).into());
        }
        super::physical::verify_content_handle(path, &file, expected)?;
        Ok(hasher.finalize().to_hex().to_string())
    })
}

fn hash_file_reader(
    mut file: File,
    size: u64,
    cancel: Option<&AtomicBool>,
) -> Result<(u64, String, String), IdentityError> {
    file.seek(SeekFrom::Start(0))?;
    let mut full_hasher = file_hasher(size);
    let mut first = Vec::with_capacity(SAMPLE_SIZE.min(size) as usize);
    let mut small = if size <= SAMPLE_SIZE * 2 {
        Some(Vec::with_capacity(size as usize))
    } else {
        None
    };
    let mut buffer = vec![0_u8; HASH_BUFFER_SIZE];
    loop {
        if is_cancelled(cancel) {
            return Err(IdentityError::Cancelled);
        }
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        let chunk = &buffer[..read];
        full_hasher.update(chunk);
        if first.len() < SAMPLE_SIZE as usize {
            let take = (SAMPLE_SIZE as usize - first.len()).min(read);
            first.extend_from_slice(&chunk[..take]);
        }
        if let Some(small) = small.as_mut() {
            small.extend_from_slice(chunk);
        }
    }
    let mut sample_hasher = blake3::Hasher::new();
    sample_hasher.update(b"sample-file\0");
    sample_hasher.update(&size.to_le_bytes());
    if let Some(small) = small {
        sample_hasher.update(&small);
    } else {
        sample_hasher.update(&first);
        file.seek(SeekFrom::End(-(SAMPLE_SIZE as i64)))?;
        let mut last = vec![0_u8; SAMPLE_SIZE as usize];
        file.read_exact(&mut last)?;
        sample_hasher.update(&last);
    }
    Ok((
        size,
        sample_hasher.finalize().to_hex().to_string(),
        full_hasher.finalize().to_hex().to_string(),
    ))
}

pub(crate) fn capture_identity_from_handle(
    handle: &File,
    path_hint: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<ExpectedFileIdentity, IdentityError> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };

        let mut info = unsafe { std::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>() };
        if unsafe { GetFileInformationByHandle(handle.as_raw_handle(), &mut info) } == 0 {
            return Err(IdentityError::Io(io::Error::last_os_error()));
        }
        let file_id =
            (u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow)).to_string();
        let volume_id = info.dwVolumeSerialNumber.to_string();
        let metadata = handle.metadata()?;
        let is_directory = info.dwFileAttributes
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY
            != 0;
        let (size, sample_hash, full_hash) = if is_directory {
            hash_directory(path_hint, cancel)?
        } else {
            let size = (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow);
            crate::platform::windows::cloud_metadata::with_transfer_content_read(handle, || {
                hash_file_reader(handle.try_clone()?, size, cancel)
            })?
        };
        Ok(ExpectedFileIdentity {
            size,
            modified_ns: modified_ns(&metadata),
            platform_volume_id: Some(volume_id),
            platform_file_id: Some(file_id),
            sample_hash: Some(sample_hash),
            full_hash: Some(full_hash),
        })
    }

    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::MetadataExt;

        let metadata = handle.metadata()?;
        let (size, sample_hash, full_hash) = if metadata.is_file() {
            hash_file_reader(handle.try_clone()?, metadata.len(), cancel)?
        } else if metadata.is_dir() {
            hash_directory(path_hint, cancel)?
        } else {
            return Err(IdentityError::UnsupportedFileType);
        };
        Ok(ExpectedFileIdentity {
            size,
            modified_ns: modified_ns(&metadata),
            platform_volume_id: Some(metadata.dev().to_string()),
            platform_file_id: Some(metadata.ino().to_string()),
            sample_hash: Some(sample_hash),
            full_hash: Some(full_hash),
        })
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = handle;
        capture_identity(path_hint, cancel)
    }
}

/// Captures namespace metadata from a retained source descriptor without
/// reading content.  The path hint is used only for the non-descriptor
/// fallback and for platform metadata that is not exposed by the standard
/// descriptor API.
pub(crate) fn capture_namespace_identity_from_handle(
    handle: &File,
    _path_hint: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<ExpectedFileIdentity, IdentityError> {
    if is_cancelled(cancel) {
        return Err(IdentityError::Cancelled);
    }

    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };

        let mut info = unsafe { std::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>() };
        if unsafe { GetFileInformationByHandle(handle.as_raw_handle(), &mut info) } == 0 {
            return Err(IdentityError::Io(io::Error::last_os_error()));
        }
        let metadata = handle.metadata()?;
        if !(metadata.is_file() || metadata.is_dir() || metadata.file_type().is_symlink()) {
            return Err(IdentityError::UnsupportedFileType);
        }
        Ok(NamespaceIdentity {
            size: (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow),
            modified_ns: modified_ns(&metadata),
            platform_volume_id: Some(info.dwVolumeSerialNumber.to_string()),
            platform_file_id: Some(
                (u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow)).to_string(),
            ),
        }
        .into_expected())
    }

    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = handle.metadata()?;
        Ok(NamespaceIdentity {
            size: metadata.len(),
            modified_ns: modified_ns(&metadata),
            platform_volume_id: Some(metadata.dev().to_string()),
            platform_file_id: Some(metadata.ino().to_string()),
        }
        .into_expected())
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = handle;
        capture_namespace_identity_only(_path_hint, cancel)
    }
}

fn hash_directory(
    path: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<(u64, String, String), IdentityError> {
    let metadata = fs::symlink_metadata(path)?;
    let root_volume = platform_volume_id(path, &metadata);
    #[cfg(target_os = "macos")]
    {
        let mut entry_count = 0usize;
        hash_directory_at(path, cancel, 0, root_volume.as_deref(), &mut entry_count)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut name_budget = DirectoryEntryNameBudget::default();
        hash_directory_at(path, cancel, 0, root_volume.as_deref(), &mut name_budget)
    }
}

#[cfg(not(target_os = "macos"))]
fn hash_directory_at(
    path: &Path,
    cancel: Option<&AtomicBool>,
    depth: usize,
    root_volume: Option<&str>,
    name_budget: &mut DirectoryEntryNameBudget,
) -> Result<(u64, String, String), IdentityError> {
    if depth >= DIRECTORY_IDENTITY_DEPTH_LIMIT {
        return Err(IdentityError::ContentReadRejected(
            "directory_depth_limit_exceeded",
        ));
    }
    #[cfg(windows)]
    if crate::platform::windows::cloud_metadata::path_needs_download(
        path,
        &fs::symlink_metadata(path)?,
    ) {
        return Err(IdentityError::ContentReadRejected(
            "cloud_file_requires_download",
        ));
    }
    let mut entries_with_names = Vec::new();
    let mut reserved_name_bytes = 0usize;
    for entry in fs::read_dir(path)? {
        if is_cancelled(cancel) {
            return Err(IdentityError::Cancelled);
        }
        let entry = entry?;
        let name = entry.file_name();
        let raw_name = raw_os_name_bytes(&name)?;
        let retained_name_bytes =
            raw_name
                .len()
                .checked_mul(2)
                .ok_or(IdentityError::ContentReadRejected(
                    "directory_entry_memory_budget_exceeded",
                ))?;
        let reserved =
            name_budget
                .reserve(retained_name_bytes)
                .ok_or(IdentityError::ContentReadRejected(
                    "directory_entry_memory_budget_exceeded",
                ))?;
        if entries_with_names.try_reserve(1).is_err() {
            name_budget.release(reserved);
            return Err(IdentityError::ContentReadRejected(
                "directory_entry_buffer_allocation_failed",
            ));
        }
        reserved_name_bytes = reserved_name_bytes.saturating_add(reserved);
        entries_with_names.push((raw_name, entry));
    }
    entries_with_names.sort_by(|(left_name, left), (right_name, right)| {
        left_name
            .cmp(right_name)
            .then_with(|| left.path().cmp(&right.path()))
    });
    let mut size = 0_u64;
    let mut sample_hasher = blake3::Hasher::new();
    let mut full_hasher = blake3::Hasher::new();
    sample_hasher.update(b"directory\0");
    full_hasher.update(b"directory\0");
    for (raw_name, entry) in entries_with_names {
        if is_cancelled(cancel) {
            return Err(IdentityError::Cancelled);
        }
        let child_path = entry.path();
        let child_metadata = fs::symlink_metadata(&child_path)?;
        let (child_volume, child_file_id) = platform_ids(&child_path, &child_metadata);
        if root_volume.is_some() && child_volume.as_deref() != root_volume {
            return Err(IdentityError::ContentReadRejected(
                "nested_volume_entry_unsupported",
            ));
        }
        let child = if child_metadata.is_dir() {
            let (size, sample_hash, full_hash) =
                hash_directory_at(&child_path, cancel, depth + 1, root_volume, name_budget)?;
            ExpectedFileIdentity {
                size,
                modified_ns: modified_ns(&child_metadata),
                platform_volume_id: child_volume,
                platform_file_id: child_file_id,
                sample_hash: Some(sample_hash),
                full_hash: Some(full_hash),
            }
        } else {
            capture_namespace_identity(&child_path, cancel)?
        };
        let kind = if child_metadata.file_type().is_symlink() {
            b"symlink\0".as_slice()
        } else if child_metadata.is_dir() {
            b"dir\0".as_slice()
        } else {
            b"file\0".as_slice()
        };
        size = size.saturating_add(child.size);
        update_directory_entry(
            &mut sample_hasher,
            &raw_name,
            kind,
            child.size,
            child.sample_hash.as_deref().unwrap_or_default().as_bytes(),
        );
        update_directory_entry(
            &mut full_hasher,
            &raw_name,
            kind,
            child.size,
            child.full_hash.as_deref().unwrap_or_default().as_bytes(),
        );
    }
    name_budget.release(reserved_name_bytes);
    Ok((
        size,
        sample_hasher.finalize().to_hex().to_string(),
        full_hasher.finalize().to_hex().to_string(),
    ))
}

#[cfg(target_os = "macos")]
fn hash_directory_at(
    path: &Path,
    cancel: Option<&AtomicBool>,
    depth: usize,
    root_volume: Option<&str>,
    entry_count: &mut usize,
) -> Result<(u64, String, String), IdentityError> {
    if depth >= DIRECTORY_IDENTITY_DEPTH_LIMIT {
        return Err(IdentityError::ContentReadRejected(
            "directory_depth_limit_exceeded",
        ));
    }

    // Preserve the sorted v1 identity for directories up to the former limit.
    // Once a directory exceeds that bound, switch to a commutative v2
    // manifest, keeping only the first bounded batch of names in memory.
    let mut iterator = fs::read_dir(path)?;
    let mut pending = Vec::with_capacity(DIRECTORY_IDENTITY_BUFFER_BATCH_SIZE);
    let mut total_size = 0_u64;
    loop {
        if is_cancelled(cancel) {
            return Err(IdentityError::Cancelled);
        }
        let Some(entry) = iterator.next() else {
            break;
        };
        let entry = entry?;
        *entry_count = (*entry_count).saturating_add(1);
        let child_name = entry.file_name();
        if pending.len() < DIRECTORY_IDENTITY_BUFFER_BATCH_SIZE {
            pending.push(child_name);
            continue;
        }

        let mut sample_manifest = OrderIndependentDigest::default();
        let mut full_manifest = OrderIndependentDigest::default();
        for name in pending.drain(..) {
            let raw_name = raw_os_name_bytes(&name)?;
            let child_path = path.join(&name);
            let child = hash_directory_child(&child_path, cancel, depth, root_volume, entry_count)?;
            total_size = total_size.saturating_add(child.size);
            update_unordered_directory_entry(
                &mut sample_manifest,
                &raw_name,
                child.kind,
                child.size,
                &child.sample_hash,
            );
            update_unordered_directory_entry(
                &mut full_manifest,
                &raw_name,
                child.kind,
                child.size,
                &child.full_hash,
            );
        }
        let child_path = path.join(&child_name);
        let raw_name = raw_os_name_bytes(&child_name)?;
        let child = hash_directory_child(&child_path, cancel, depth, root_volume, entry_count)?;
        total_size = total_size.saturating_add(child.size);
        update_unordered_directory_entry(
            &mut sample_manifest,
            &raw_name,
            child.kind,
            child.size,
            &child.sample_hash,
        );
        update_unordered_directory_entry(
            &mut full_manifest,
            &raw_name,
            child.kind,
            child.size,
            &child.full_hash,
        );

        for entry in iterator {
            if is_cancelled(cancel) {
                return Err(IdentityError::Cancelled);
            }
            let entry = entry?;
            *entry_count = (*entry_count).saturating_add(1);
            let child_name = entry.file_name();
            let name = raw_os_name_bytes(&child_name)?;
            let child_path = path.join(&child_name);
            let child = hash_directory_child(&child_path, cancel, depth, root_volume, entry_count)?;
            total_size = total_size.saturating_add(child.size);
            update_unordered_directory_entry(
                &mut sample_manifest,
                &name,
                child.kind,
                child.size,
                &child.sample_hash,
            );
            update_unordered_directory_entry(
                &mut full_manifest,
                &name,
                child.kind,
                child.size,
                &child.full_hash,
            );
        }
        return Ok((
            total_size,
            sample_manifest.finalize_hex(b"directory-sample-v2\0"),
            full_manifest.finalize_hex(b"directory-full-v2\0"),
        ));
    }

    pending.sort();
    let mut size = 0_u64;
    let mut sample_hasher = blake3::Hasher::new();
    let mut full_hasher = blake3::Hasher::new();
    sample_hasher.update(b"directory\0");
    full_hasher.update(b"directory\0");
    for child_name in pending {
        if is_cancelled(cancel) {
            return Err(IdentityError::Cancelled);
        }
        let raw_name = raw_os_name_bytes(&child_name)?;
        let child_path = path.join(&child_name);
        let child = hash_directory_child(&child_path, cancel, depth, root_volume, entry_count)?;
        size = size.saturating_add(child.size);
        update_directory_entry(
            &mut sample_hasher,
            &raw_name,
            child.kind,
            child.size,
            &child.sample_hash,
        );
        update_directory_entry(
            &mut full_hasher,
            &raw_name,
            child.kind,
            child.size,
            &child.full_hash,
        );
    }
    Ok((
        size,
        sample_hasher.finalize().to_hex().to_string(),
        full_hasher.finalize().to_hex().to_string(),
    ))
}

#[cfg(target_os = "macos")]
struct DirectoryChildIdentity {
    size: u64,
    kind: &'static [u8],
    sample_hash: Vec<u8>,
    full_hash: Vec<u8>,
}

#[cfg(target_os = "macos")]
fn hash_directory_child(
    child_path: &Path,
    cancel: Option<&AtomicBool>,
    parent_depth: usize,
    root_volume: Option<&str>,
    entry_count: &mut usize,
) -> Result<DirectoryChildIdentity, IdentityError> {
    let child_metadata = fs::symlink_metadata(child_path)?;
    let (child_volume, child_file_id) = platform_ids(child_path, &child_metadata);
    if root_volume.is_some() && child_volume.as_deref() != root_volume {
        return Err(IdentityError::ContentReadRejected(
            "nested_volume_entry_unsupported",
        ));
    }
    let (child, kind) = if child_metadata.is_dir() {
        let (size, sample_hash, full_hash) = hash_directory_at(
            child_path,
            cancel,
            parent_depth + 1,
            root_volume,
            entry_count,
        )?;
        (
            ExpectedFileIdentity {
                size,
                modified_ns: modified_ns(&child_metadata),
                platform_volume_id: child_volume,
                platform_file_id: child_file_id,
                sample_hash: Some(sample_hash),
                full_hash: Some(full_hash),
            },
            b"dir\0".as_slice(),
        )
    } else {
        let child = capture_namespace_identity(child_path, cancel)?;
        let kind = if child_metadata.file_type().is_symlink() {
            b"symlink\0".as_slice()
        } else {
            b"file\0".as_slice()
        };
        (child, kind)
    };
    Ok(DirectoryChildIdentity {
        size: child.size,
        kind,
        sample_hash: child.sample_hash.unwrap_or_default().into_bytes(),
        full_hash: child.full_hash.unwrap_or_default().into_bytes(),
    })
}

#[cfg(target_os = "macos")]
fn update_unordered_directory_entry(
    digest: &mut OrderIndependentDigest,
    raw_name: &[u8],
    kind: &[u8],
    size: u64,
    child_hash: &[u8],
) {
    let mut entry = blake3::Hasher::new();
    update_directory_entry(&mut entry, raw_name, kind, size, child_hash);
    digest.update_hash(entry.finalize());
}

/// A bounded-memory multiset digest for directory manifests whose filesystem
/// enumeration order is not stable. Every member is independently hashed;
/// sum and xor accumulators preserve multiplicity without storing the members.
#[derive(Default)]
pub(crate) struct OrderIndependentDigest {
    sum: [u64; 4],
    xor: [u64; 4],
    count: u64,
}

impl OrderIndependentDigest {
    pub(crate) fn update_bytes(&mut self, bytes: &[u8]) {
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"manifest-member-v1\0");
        hasher.update(bytes);
        self.update_hash(hasher.finalize());
    }

    fn update_hash(&mut self, hash: blake3::Hash) {
        for (index, chunk) in hash.as_bytes().chunks_exact(8).enumerate() {
            let mut bytes = [0_u8; 8];
            bytes.copy_from_slice(chunk);
            let value = u64::from_le_bytes(bytes);
            self.sum[index] = self.sum[index].wrapping_add(value);
            self.xor[index] ^= value;
        }
        self.count = self.count.saturating_add(1);
    }

    pub(crate) fn finalize_hex(&self, domain: &[u8]) -> String {
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"order-independent-manifest-v1\0");
        hasher.update(domain);
        hasher.update(&self.count.to_le_bytes());
        for value in self.sum.iter().chain(self.xor.iter()) {
            hasher.update(&value.to_le_bytes());
        }
        hasher.finalize().to_hex().to_string()
    }
}

fn update_directory_entry(
    hasher: &mut blake3::Hasher,
    raw_name: &[u8],
    kind: &[u8],
    size: u64,
    child_hash: &[u8],
) {
    hasher.update(b"entry\0");
    hasher.update(&(raw_name.len() as u64).to_le_bytes());
    hasher.update(raw_name);
    hasher.update(&(kind.len() as u64).to_le_bytes());
    hasher.update(kind);
    hasher.update(&size.to_le_bytes());
    hasher.update(&(child_hash.len() as u64).to_le_bytes());
    hasher.update(child_hash);
}

fn raw_os_name_bytes(name: &OsStr) -> Result<Vec<u8>, IdentityError> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        return Ok(name.as_bytes().to_vec());
    }

    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        return Ok(name
            .encode_wide()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>());
    }

    #[allow(unreachable_code)]
    Err(IdentityError::DirectoryManifestNameEncodingFailed)
}

fn modified_ns(metadata: &fs::Metadata) -> Option<i128> {
    metadata
        .modified()
        .ok()
        .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
        .map(|value| value.as_nanos() as i128)
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(AtomicOrdering::Acquire))
}

#[cfg(unix)]
fn platform_volume_id(_path: &Path, metadata: &fs::Metadata) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    Some(metadata.dev().to_string())
}

#[cfg(windows)]
fn platform_volume_id(path: &Path, _metadata: &fs::Metadata) -> Option<String> {
    windows_file_identity(path).map(|(volume, _)| volume)
}

#[cfg(not(any(unix, windows)))]
fn platform_volume_id(_path: &Path, _metadata: &fs::Metadata) -> Option<String> {
    None
}

#[cfg(unix)]
fn platform_file_id(_path: &Path, metadata: &fs::Metadata) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    Some(metadata.ino().to_string())
}

#[cfg(windows)]
fn platform_ids(path: &Path, _metadata: &fs::Metadata) -> (Option<String>, Option<String>) {
    windows_file_identity(path)
        .map(|(volume, file)| (Some(volume), Some(file)))
        .unwrap_or_default()
}
#[cfg(not(windows))]
fn platform_ids(path: &Path, metadata: &fs::Metadata) -> (Option<String>, Option<String>) {
    (
        platform_volume_id(path, metadata),
        platform_file_id(path, metadata),
    )
}

#[cfg(not(any(unix, windows)))]
fn platform_file_id(_path: &Path, _metadata: &fs::Metadata) -> Option<String> {
    None
}

#[cfg(windows)]
fn windows_identity_handle(path: &Path) -> io::Result<File> {
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES,
    };
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
        )
        .open(path)
}
#[cfg(windows)]
fn windows_file_identity(path: &Path) -> Option<(String, String)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let file = windows_identity_handle(path).ok()?;
    let mut info = unsafe { std::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>() };
    let success = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    if success == 0 {
        return None;
    }
    let file_index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    Some((
        info.dwVolumeSerialNumber.to_string(),
        file_index.to_string(),
    ))
}

#[cfg(windows)]
fn is_reparse_point(path: &Path, metadata: &fs::Metadata) -> bool {
    crate::platform::windows::cloud_metadata::unsupported_reparse(path, metadata)
}

#[cfg(not(windows))]
fn is_reparse_point(_path: &Path, _metadata: &fs::Metadata) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf, sync::atomic::AtomicBool};

    fn fixture(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "zen-canvas-identity-{name}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&path).expect("fixture");
        path
    }

    #[test]
    fn full_hash_detects_middle_change_when_sample_hash_matches() {
        let root = fixture("middle-change");
        let path = root.join("large.bin");
        let mut bytes = vec![b'a'; (SAMPLE_SIZE as usize * 3).max(3_000_000)];
        fs::write(&path, &bytes).expect("write");
        let first = capture_identity(&path, None).expect("identity");
        let middle = bytes.len() / 2;
        bytes[middle] = b'b';
        fs::write(&path, &bytes).expect("rewrite");
        let second = capture_identity(&path, None).expect("identity");
        assert_eq!(first.sample_hash, second.sample_hash);
        assert_ne!(first.full_hash, second.full_hash);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn bounded_hash_rejects_equal_bytes_with_a_replaced_file_id() {
        let root = fixture("bounded-rebinding");
        let path = root.join("input.txt");
        let kept = root.join("kept.txt");
        fs::write(&path, b"same").unwrap();
        let expected = crate::fs_safety::capture_source_object_identity(&path).unwrap();
        fs::rename(&path, &kept).unwrap();
        fs::copy(&kept, &path).unwrap();
        let mut stale = crate::fs_safety::capture_source_object_identity(&path).unwrap();
        stale.platform_file_id = expected.platform_file_id;
        stale.physical_key = expected.physical_key;
        assert!(bounded_file_hash(&path, &stale, || false).is_err());
        fs::remove_file(&path).unwrap();
        fs::remove_file(&kept).unwrap();
        fs::remove_dir(&root).unwrap();
    }

    #[test]
    fn tree_sync_bounded_hash_matches_identity_and_interrupts_between_blocks() {
        let root = fixture("bounded");
        let path = root.join("large.bin");
        let size = 3 * HASH_BUFFER_SIZE + 1;
        fs::write(&path, vec![b'a'; size]).unwrap();
        let mut observed = crate::fs_safety::capture_source_object_identity(&path).unwrap();
        let expected = capture_identity(&path, None).unwrap();
        assert_eq!(
            Some(bounded_file_hash(&path, &observed, || false).unwrap()),
            expected.full_hash
        );
        observed.size -= 1;
        assert!(bounded_file_hash(&path, &observed, || false).is_err());
        observed.size += 2;
        assert!(bounded_file_hash(&path, &observed, || false).is_err());
        observed.size -= 1;
        let checks = std::cell::Cell::new(0);
        assert!(matches!(
            bounded_file_hash(&path, &observed, || {
                checks.set(checks.get() + 1);
                checks.get() == 2
            }),
            Err(IdentityError::Cancelled)
        ));
        assert_eq!(checks.get(), 2);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cancellation_is_fail_closed() {
        let root = fixture("cancel");
        let path = root.join("file");
        fs::write(&path, b"fixture").expect("write");
        let cancel = AtomicBool::new(true);
        assert!(matches!(
            capture_identity(&path, Some(&cancel)),
            Err(IdentityError::Cancelled)
        ));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn namespace_identity_defers_content_verification() {
        let root = fixture("namespace-only");
        let path = root.join("file");
        fs::write(
            &path,
            b"content that must not be hashed for namespace identity",
        )
        .expect("write");

        let identity = capture_namespace_identity_only(&path, None).expect("namespace identity");

        assert!(identity.sample_hash.is_none());
        assert!(identity.full_hash.is_none());
        assert_eq!(identity.size, fs::metadata(&path).expect("metadata").len());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn directory_identity_accepts_more_than_the_old_entry_limit() {
        let root = fixture("entry-limit-removed");
        for index in 0..5_001 {
            fs::write(root.join(format!("entry-{index:04}")), b"").expect("entry");
        }

        let identity =
            capture_identity(&root, None).expect("directory identity above 5,000 entries");
        assert!(identity.full_hash.is_some());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn directory_identity_streams_past_the_former_entry_limit() {
        let root = fixture("streamed-entry-limit");
        for index in 0..=DIRECTORY_IDENTITY_BUFFER_BATCH_SIZE {
            fs::write(root.join(format!("entry-{index:04}")), index.to_le_bytes()).expect("entry");
        }

        let identity = capture_identity(&root, None).expect("large directory identity");
        assert!(identity.full_hash.is_some());
        assert_eq!(
            identity.size,
            (DIRECTORY_IDENTITY_BUFFER_BATCH_SIZE as u64 + 1) * std::mem::size_of::<usize>() as u64
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn order_independent_manifest_keeps_order_and_multiplicity() {
        let mut first = OrderIndependentDigest::default();
        first.update_bytes(b"alpha");
        first.update_bytes(b"beta");
        first.update_bytes(b"alpha");

        let mut reordered = OrderIndependentDigest::default();
        reordered.update_bytes(b"alpha");
        reordered.update_bytes(b"alpha");
        reordered.update_bytes(b"beta");

        let mut missing_duplicate = OrderIndependentDigest::default();
        missing_duplicate.update_bytes(b"alpha");
        missing_duplicate.update_bytes(b"beta");

        assert_eq!(first.finalize_hex(b"test"), reordered.finalize_hex(b"test"));
        assert_ne!(
            first.finalize_hex(b"test"),
            missing_duplicate.finalize_hex(b"test")
        );
    }

    #[test]
    fn directory_identity_stops_at_the_bounded_depth_limit() {
        let root = fixture("depth-limit");
        let mut current = root.clone();
        for _ in 0..DIRECTORY_IDENTITY_DEPTH_LIMIT {
            current = current.join("d");
            fs::create_dir(&current).expect("nested directory");
        }

        assert!(matches!(
            capture_identity(&root, None),
            Err(IdentityError::ContentReadRejected(
                "directory_depth_limit_exceeded"
            ))
        ));
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn directory_manifest_preserves_non_utf8_names_without_lossy_collisions() {
        use std::os::unix::ffi::OsStringExt;

        let root = fixture("raw-directory-names");
        let invalid = root.join("invalid");
        let replacement = root.join("replacement");
        fs::create_dir_all(&invalid).expect("invalid fixture");
        fs::create_dir_all(&replacement).expect("replacement fixture");
        fs::write(
            invalid.join(std::ffi::OsString::from_vec(vec![0xff])),
            b"same",
        )
        .expect("invalid name");
        fs::write(replacement.join("\u{fffd}"), b"same").expect("replacement name");

        let invalid_identity = capture_identity(&invalid, None).expect("invalid identity");
        let replacement_identity =
            capture_identity(&replacement, None).expect("replacement identity");
        assert_ne!(invalid_identity.full_hash, replacement_identity.full_hash);

        let _ = fs::remove_dir_all(root);
    }
}
