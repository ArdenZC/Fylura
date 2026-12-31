//! Windows already returns size, times and attributes in the directory record.
//! Use those values only as sort keys for the non-authoritative listing. At
//! publication, omit stale rows rather than changing keys in a sorted page.
use super::*;
use std::os::windows::fs::MetadataExt;
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

fn ordinary_file(metadata: &fs::Metadata) -> bool {
    let attributes = metadata.file_attributes();
    metadata.is_file()
        && attributes & FILE_ATTRIBUTE_REPARSE_POINT == 0
        && !crate::platform::windows::cloud_metadata::needs_download(attributes)
}

pub(super) fn observe(entry: DirEntry) -> Result<PendingEntry, BrowseError> {
    let metadata = entry.metadata().map_err(map_entry_error)?;
    if !ordinary_file(&metadata) {
        return read_entry(entry);
    }
    let path = entry.path();
    let mut observed = project_entry(entry, path, metadata, None)?;
    observed.from_directory_record = true;
    Ok(observed)
}

pub(super) fn still_current(entry: &mut PendingEntry) -> Result<bool, BrowseError> {
    let (metadata, identity) = match observe_entry_path(&entry.path) {
        Ok(pair) => pair,
        Err(error) if is_skippable_child_error(error) => return Ok(false),
        Err(error) => return Err(error),
    };
    entry.identity = identity;
    Ok(ordinary_file(&metadata)
        && entry.size == Some(metadata.len())
        && entry.modified_at == filesystem_time_seconds(&metadata, false)
        && entry.created_at == filesystem_time_seconds(&metadata, true)
        && entry.is_hidden == is_hidden_entry(&entry.name, &metadata))
}
