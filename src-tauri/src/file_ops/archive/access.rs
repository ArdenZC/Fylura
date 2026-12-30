//! ZIP is an explicit file operation. Check local availability when
//! planning, then bind the reader to that exact physical source.
use super::{File, Path, Read, SourceEntry};
use crate::file_ops::FileIdentityFingerprint;
use crate::file_workspace::integration::storage;
use std::io::{self, Seek, SeekFrom};
#[cfg(target_os = "macos")]
use std::os::darwin::fs::MetadataExt;

#[cfg(test)]
thread_local! {
    // These fixture-only limits can only further restrict real access.
    pub(super) static OFFLINE: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
    pub(super) static FREE_BYTES: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

pub(super) fn check_destination(path: &Path, bytes: u64) -> Result<(), String> {
    #[cfg(test)]
    if let Some(available) = FREE_BYTES.get() {
        storage::check_capacity(
            &storage::VolumeState {
                available_bytes: Some(available),
                ..Default::default()
            },
            bytes,
        )?;
    }
    storage::check_destination(path, bytes)
}

// Use the conservative raw DEFLATE bound for unknown stream parameters.
// ZIP inputs have already passed the aggregate 100 GiB admission limit.
pub(super) fn deflate_bound(size: u64) -> u64 {
    let sync_markers = size / super::DEFLATE_FLUSH_INTERVAL;
    size + size.div_ceil(8) + size.div_ceil(64) + 5 + 6 * sync_markers
}

pub(super) fn check_creation_space(parent: &Path, entries: &[SourceEntry]) -> Result<(), String> {
    // Budget the end records, local and central headers, both copies of
    // each name, and ZIP64 extras. This is an advisory check, not a quota
    // reservation. The OS can still refuse writes after the preflight.
    const END_RECORDS: u64 = 22 + 56 + 20;
    const ENTRY_HEADERS: u64 = 30 + 46 + 20 + 28;
    let required = entries.iter().try_fold(END_RECORDS, |bytes, entry| {
        let payload = entry
            .file_identity
            .as_ref()
            .map_or(0, |id| deflate_bound(id.size));
        bytes
            .checked_add(ENTRY_HEADERS + 2 * entry.archive_name.len() as u64 + payload)
            .ok_or("storage_insufficient_space")
    })?;
    check_destination(parent, required)
}

#[cfg(any(target_os = "macos", test))]
fn check_dataless(flags: u32) -> io::Result<()> {
    const SF_DATALESS: u32 = 0x4000_0000;
    if flags & SF_DATALESS != 0 {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "cloud_file_requires_download",
        ));
    }
    Ok(())
}

pub(crate) fn check_source_ready(path: &Path) -> Result<(), String> {
    let metadata = std::fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if metadata.file_type().is_symlink() {
        return Err("zip_symlink_source_unsupported".into());
    }
    #[cfg(test)]
    if OFFLINE.with_borrow(|item| item.as_deref() == Some(path)) {
        return Err("cloud_file_requires_download".into());
    }
    #[cfg(windows)]
    {
        use crate::platform::windows::cloud_metadata;
        if cloud_metadata::path_needs_download(path, &metadata) {
            return Err("cloud_file_requires_download".into());
        }
        if cloud_metadata::unsupported_reparse(path, &metadata) {
            return Err("zip_symlink_source_unsupported".into());
        }
    }
    #[cfg(target_os = "macos")]
    {
        use crate::platform::macos::{file_semantics, MacContentAvailability};
        check_dataless(metadata.st_flags()).map_err(|error| error.to_string())?;
        if metadata.is_dir() {
            let semantics = file_semantics::inspect_with_metadata(path, &metadata);
            if !matches!(
                semantics.content_availability,
                MacContentAvailability::Local
            ) {
                return Err("cloud_file_requires_download".into());
            }
        } else {
            let eligibility = file_semantics::content_read_eligibility(path);
            if !eligibility.is_eligible() {
                return Err(eligibility.reason().into());
            }
        }
    }
    Ok(())
}

pub(super) struct Input(File);

impl Input {
    pub(super) fn open(path: &Path, expected: &FileIdentityFingerprint) -> Result<Self, String> {
        check_source_ready(path)?;
        #[cfg(windows)]
        let file = crate::platform::windows::cloud_metadata::open_transfer_content(path)
            .map_err(|error| error.to_string())?;
        #[cfg(target_os = "macos")]
        let file = crate::platform::macos::file_semantics::open_content_read(path)?;
        #[cfg(not(any(windows, target_os = "macos")))]
        let file = File::open(path).map_err(|error| error.to_string())?;
        let actual =
            crate::fs_safety::identity::capture_namespace_identity_from_handle(&file, path, None)
                .map_err(|error| error.to_string())?;
        if actual.platform_volume_id != expected.platform_volume_id
            || actual.platform_file_id != expected.platform_file_id
            || actual.modified_ns != expected.modified_ns
            || actual.size != expected.size
            || super::super::file_namespace_fingerprint(path)? != *expected
        {
            return Err("transfer_source_changed".into());
        }
        Ok(Self(file))
    }
}

impl Read for Input {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        #[cfg(windows)]
        {
            crate::platform::windows::cloud_metadata::with_transfer_content_read(&self.0, || {
                (&self.0).read(buffer)
            })
        }
        #[cfg(not(windows))]
        {
            #[cfg(target_os = "macos")]
            check_dataless(self.0.metadata()?.st_flags())?;
            let count = self.0.read(buffer)?;
            #[cfg(target_os = "macos")]
            check_dataless(self.0.metadata()?.st_flags())?;
            Ok(count)
        }
    }
}

impl Seek for Input {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.0.seek(position)
    }
}

#[cfg(test)]
#[test]
fn dataless_flag_refuses_byte_access_even_with_other_flags_set() {
    assert!(check_dataless(0x8000).is_ok());
    assert_eq!(
        check_dataless(0x4000_8000).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}
