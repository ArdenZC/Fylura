//! Lightweight, read-only filesystem identity for File Library analysis.
//!
//! This module deliberately does not compute a content or sample hash.  The
//! mutation identity in `identity.rs` remains the authority for preview,
//! operation-journal and restore safety.  The value here is only used to
//! collapse path rows which point at the same physical object and to validate
//! the dedupe fingerprint cache.

use std::{fs, io, path::Path, time::UNIX_EPOCH};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhysicalPlatform {
    Windows,
    MacOs,
    Unix,
    Other,
}

impl PhysicalPlatform {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::MacOs => "macos",
            Self::Unix => "unix",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhysicalFileIdentity {
    pub size: u64,
    pub modified_ns: Option<i64>,
    /// Stable creation/birth time where the platform exposes it. This is not
    /// a content timestamp; it prevents a recycled inode/file index from
    /// silently inheriting an earlier source lineage.
    pub created_ns: Option<i64>,
    pub platform_kind: PhysicalPlatform,
    pub platform_volume_id: Option<String>,
    pub platform_file_id: Option<String>,
    pub physical_key: Option<String>,
    pub link_count: Option<u64>,
}

#[derive(Debug, Error)]
pub enum PhysicalIdentityError {
    #[error("source_missing")]
    Missing,
    #[error("symlink_or_reparse_point")]
    UnsupportedLink,
    #[error("unsupported_file_type")]
    UnsupportedType,
    #[error("physical identity io: {0}")]
    Io(#[from] io::Error),
}

pub fn capture_physical_identity(
    path: &Path,
) -> Result<PhysicalFileIdentity, PhysicalIdentityError> {
    let (metadata, identity) = capture_managed_observation(path)?;
    if !metadata.is_file() {
        return Err(PhysicalIdentityError::UnsupportedType);
    }
    Ok(identity)
}

/// Captures a native object identity for a regular file or directory without
/// following symlinks/reparse points. Managed Scan includes directories in
/// its path model, so their native identity must be proven by the same rule.
pub fn capture_source_object_identity(
    path: &Path,
) -> Result<PhysicalFileIdentity, PhysicalIdentityError> {
    // Namespace metadata for a known non-redirecting Cloud Files object is
    // valid identity evidence; byte-read eligibility remains separate.
    capture_observation(path, ObservationMode::Namespace).map(|(_, id)| id)
}

/// Browse and cleanup callers require an ordinary object here.
pub(crate) fn capture_managed_observation(
    path: &Path,
) -> Result<(fs::Metadata, PhysicalFileIdentity), PhysicalIdentityError> {
    capture_observation(path, ObservationMode::Ordinary)
}

/// Managed Scan and Watcher can publish metadata for a fully local Cloud
/// Files object. Recheck locality on the handle supplying the native ID.
pub(crate) fn capture_library_observation(
    path: &Path,
) -> Result<(fs::Metadata, PhysicalFileIdentity), PhysicalIdentityError> {
    capture_observation(path, ObservationMode::Local)
}

/// Read-only evidence for Dedupe and Analysis. This checks local availability
/// on the metadata handle and never relaxes mutation or content-read gates.
pub(crate) fn capture_analysis_identity(
    path: &Path,
) -> Result<PhysicalFileIdentity, PhysicalIdentityError> {
    let (metadata, identity) = capture_library_observation(path)?;
    if !metadata.is_file() {
        return Err(PhysicalIdentityError::UnsupportedType);
    }
    Ok(identity)
}

// Namespace evidence may identify a placeholder, but cannot authorize I/O.
// All Windows fields, including the provider tag, come from one no-recall handle.
#[derive(Clone, Copy)]
enum ObservationMode {
    Ordinary,
    #[cfg(windows)]
    Search,
    Local,
    Namespace,
}

/// Search needs current READ_DATA / LIST_DIRECTORY rights as well as a
/// local, non-redirecting handle. No payload bytes are consumed.
#[cfg(windows)]
pub(crate) fn capture_search_observation(
    path: &Path,
) -> Result<(fs::Metadata, PhysicalFileIdentity), PhysicalIdentityError> {
    capture_observation(path, ObservationMode::Search)
}

fn capture_observation(
    path: &Path,
    mode: ObservationMode,
) -> Result<(fs::Metadata, PhysicalFileIdentity), PhysicalIdentityError> {
    #[cfg(windows)]
    let file = open_attributes(path, matches!(mode, ObservationMode::Search))
        .map_err(physical_io_error)?;
    #[cfg(windows)]
    let metadata = file.metadata()?;
    #[cfg(not(windows))]
    let metadata = fs::symlink_metadata(path).map_err(physical_io_error)?;
    if metadata.file_type().is_symlink() {
        return Err(PhysicalIdentityError::UnsupportedLink);
    }
    #[cfg(windows)]
    {
        use crate::platform::windows::cloud_metadata;
        if matches!(mode, ObservationMode::Local | ObservationMode::Search)
            && cloud_metadata::metadata_needs_download(&metadata)
        {
            return Err(PhysicalIdentityError::Io(io::Error::new(
                io::ErrorKind::WouldBlock,
                "cloud_file_requires_download",
            )));
        }
        if is_reparse_point(&metadata)
            && !match mode {
                ObservationMode::Ordinary => false,
                ObservationMode::Local | ObservationMode::Search => {
                    cloud_metadata::local_cloud_handle(&file, metadata.is_dir())
                }
                ObservationMode::Namespace => {
                    cloud_metadata::handle_tag(&file).is_ok_and(cloud_metadata::is_cloud_tag)
                }
            }
        {
            return Err(PhysicalIdentityError::UnsupportedLink);
        }
    }
    #[cfg(not(windows))]
    let _ = mode;
    if !metadata.is_file() && !metadata.is_dir() {
        return Err(PhysicalIdentityError::UnsupportedType);
    }
    #[cfg(windows)]
    let native = windows_identity(&file);
    #[cfg(not(windows))]
    let native = platform_identity(path, &metadata);
    let identity = identity_from_metadata(&metadata, native);
    Ok((metadata, identity))
}

fn physical_io_error(error: io::Error) -> PhysicalIdentityError {
    if error.kind() == io::ErrorKind::NotFound {
        PhysicalIdentityError::Missing
    } else {
        PhysicalIdentityError::Io(error)
    }
}

/// Read-only Browse/explicit OS-launch identity. Known Cloud Files tags are
/// non-name-surrogate metadata objects, not links. This grants no byte-read,
/// mutation, scan or provider-materialization capability.
pub(crate) fn capture_browse_identity(
    path: &Path,
) -> Result<PhysicalFileIdentity, PhysicalIdentityError> {
    capture_source_object_identity(path)
}

type NativeIdentity = (
    PhysicalPlatform,
    Option<String>,
    Option<String>,
    Option<u64>,
);

fn identity_from_metadata(
    metadata: &fs::Metadata,
    (platform_kind, volume_id, file_id, link_count): NativeIdentity,
) -> PhysicalFileIdentity {
    let physical_key = match (&volume_id, &file_id) {
        (Some(volume), Some(file)) => Some(format!(
            "{}:v1:{}:{}",
            platform_kind.as_str(),
            stable_identity_component(volume),
            stable_identity_component(file)
        )),
        _ => None,
    };

    PhysicalFileIdentity {
        size: metadata.len(),
        modified_ns: modified_ns(metadata),
        created_ns: created_ns(metadata),
        platform_kind,
        platform_volume_id: volume_id,
        platform_file_id: file_id,
        physical_key,
        link_count,
    }
}

fn created_ns(metadata: &fs::Metadata) -> Option<i64> {
    metadata
        .created()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .and_then(|duration| i128::try_from(duration.as_nanos()).ok())
        .and_then(|value| i64::try_from(value).ok())
}

fn stable_identity_component(value: &str) -> String {
    // Native IDs are numeric on the supported platforms.  Escaping the small
    // set of separators makes the stored key unambiguous even if a future
    // platform returns a textual identifier.
    value
        .replace('%', "%25")
        .replace(':', "%3A")
        .replace('/', "%2F")
        .replace('\\', "%5C")
}

fn modified_ns(metadata: &fs::Metadata) -> Option<i64> {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .and_then(|duration| i128::try_from(duration.as_nanos()).ok())
        .and_then(|value| i64::try_from(value).ok())
}

#[cfg(unix)]
fn platform_identity(
    _path: &Path,
    metadata: &fs::Metadata,
) -> (
    PhysicalPlatform,
    Option<String>,
    Option<String>,
    Option<u64>,
) {
    use std::os::unix::fs::MetadataExt;

    (
        if cfg!(target_os = "macos") {
            PhysicalPlatform::MacOs
        } else {
            PhysicalPlatform::Unix
        },
        Some(metadata.dev().to_string()),
        Some(metadata.ino().to_string()),
        Some(metadata.nlink()),
    )
}

#[cfg(windows)]
fn open_attributes(path: &Path, require_read: bool) -> io::Result<fs::File> {
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES, FILE_READ_DATA,
    };

    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | if require_read { FILE_READ_DATA } else { 0 })
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
        )
        .open(path)
}

/// Bind content extraction to the same object and version before and after a
/// read. A provider tag alone grants neither access nor identity.
pub(crate) fn verify_content_handle(
    path: &Path,
    file: &fs::File,
    expected: &PhysicalFileIdentity,
) -> io::Result<()> {
    let metadata = file.metadata()?;
    #[cfg(windows)]
    let native = windows_identity(file);
    #[cfg(not(windows))]
    let native = platform_identity(path, &metadata);
    let opened = identity_from_metadata(&metadata, native);
    if expected.physical_key.is_none()
        || &opened != expected
        || !capture_library_observation(path).is_ok_and(|(m, id)| m.is_file() && id == opened)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "content_source_changed",
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn windows_identity(file: &fs::File) -> NativeIdentity {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let mut info = unsafe { std::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return (PhysicalPlatform::Windows, None, None, None);
    }
    let file_id = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    (
        PhysicalPlatform::Windows,
        Some(info.dwVolumeSerialNumber.to_string()),
        Some(file_id.to_string()),
        Some(u64::from(info.nNumberOfLinks)),
    )
}

#[cfg(not(any(unix, windows)))]
fn platform_identity(
    _path: &Path,
    _metadata: &fs::Metadata,
) -> (
    PhysicalPlatform,
    Option<String>,
    Option<String>,
    Option<u64>,
) {
    (PhysicalPlatform::Other, None, None, None)
}

#[cfg(windows)]
fn is_reparse_point(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn observations_agree_on_link_identity_and_detect_replacement_with_the_same_path() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&root).unwrap();
        let path = root.join("文件.txt");
        let alias = root.join("alias");
        std::fs::write(&path, b"one").unwrap();
        std::fs::hard_link(&path, &alias).unwrap();
        let id = capture_physical_identity(&path).unwrap();
        assert!(id.physical_key.is_some());
        assert_eq!(capture_analysis_identity(&alias).unwrap(), id);
        assert_eq!(capture_source_object_identity(&path).unwrap(), id);
        assert_eq!(capture_browse_identity(&path).unwrap(), id);
        assert_eq!(capture_library_observation(&path).unwrap().1, id);
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, b"two").unwrap();
        assert_ne!(
            capture_source_object_identity(&path).unwrap().physical_key,
            id.physical_key
        );
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(alias).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
    use std::fs;

    #[cfg(any(windows, unix))]
    #[test]
    fn content_read_rechecks_handle_and_path_even_for_identical_replacement_bytes() {
        let dir =
            crate::path_filter::managed_test_temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("中文.txt");
        fs::write(&path, b"same").unwrap();
        let (_, expected) = capture_library_observation(&path).unwrap();
        #[cfg(windows)]
        let file = crate::platform::windows::cloud_metadata::open_transfer_content(&path).unwrap();
        #[cfg(target_os = "macos")]
        let file = crate::platform::macos::file_semantics::open_content_read(&path).unwrap();
        #[cfg(all(unix, not(target_os = "macos")))]
        let file = fs::File::open(&path).unwrap();
        verify_content_handle(&path, &file, &expected).unwrap();
        fs::rename(&path, dir.join("old")).unwrap();
        fs::write(&path, b"same").unwrap();
        assert!(verify_content_handle(&path, &file, &expected).is_err());
        let replacement = fs::File::open(&path).unwrap();
        assert!(verify_content_handle(&path, &replacement, &expected).is_err());
        drop((file, replacement));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn identity_does_not_read_file_contents_and_is_stable_for_same_inode() {
        let root = std::env::temp_dir().join(format!(
            "zen-canvas-physical-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&root).expect("fixture");
        let first = root.join("first.bin");
        let alias = root.join("alias.bin");
        fs::write(&first, vec![7_u8; 8192]).expect("write");
        #[cfg(unix)]
        std::fs::hard_link(&first, &alias).expect("hardlink");
        #[cfg(windows)]
        std::fs::hard_link(&first, &alias).expect("hardlink");

        let left = capture_physical_identity(&first).expect("left identity");
        let right = capture_physical_identity(&alias).expect("right identity");
        assert_eq!(left.size, right.size);
        assert_eq!(left.physical_key, right.physical_key);
        assert_eq!(left.link_count, right.link_count);
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_is_rejected_without_following_it() {
        let root = std::env::temp_dir().join(format!(
            "zen-canvas-physical-link-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&root).expect("fixture");
        let target = root.join("target");
        let link = root.join("link");
        fs::write(&target, b"fixture").expect("write");
        std::os::unix::fs::symlink(&target, &link).expect("symlink");
        assert!(matches!(
            capture_physical_identity(&link),
            Err(PhysicalIdentityError::UnsupportedLink)
        ));
        let _ = fs::remove_dir_all(root);
    }
}
