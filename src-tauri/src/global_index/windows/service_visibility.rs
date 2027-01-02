//! The volume reader runs as SYSTEM. Only the identity which sent the
//! original request can authorize disclosing a particular MFT/USN row.
use super::IndexServiceEvent;
use crate::global_index::models::{stable_entry_id, GlobalEntryInput};
use std::fs::OpenOptions;
use std::os::windows::{
    fs::OpenOptionsExt,
    io::{AsRawHandle, OwnedHandle},
};
use windows_sys::Win32::Security::{ImpersonateLoggedOnUser, RevertToSelf};
use windows_sys::Win32::Storage::FileSystem::{
    FileIdInfo, GetFileInformationByHandleEx, GetFinalPathNameByHandleW, FILE_ATTRIBUTE_DIRECTORY,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_ID_INFO, FILE_READ_ATTRIBUTES, FILE_READ_DATA, VOLUME_NAME_GUID,
};

struct Revert;

impl Drop for Revert {
    fn drop(&mut self) {
        if unsafe { RevertToSelf() } == 0 {
            // Never resume privileged work in an unknown security context.
            std::process::abort();
        }
    }
}

pub(super) fn project(
    event: IndexServiceEvent,
    client: &OwnedHandle,
    previous: &mut Option<String>,
) -> Result<Option<IndexServiceEvent>, String> {
    match event {
        IndexServiceEvent::FindEntryByIdentity {
            lookup_id,
            volume_id,
            platform_file_id,
            parent_platform_file_id,
            name,
        } => {
            // Delete/rename lookups happen before there is a readable path.
            // Never put the old filename on the pipe, even for a lookup miss.
            let entry_id = stable_entry_id(
                &volume_id,
                &platform_file_id,
                &parent_platform_file_id,
                &name,
                "",
            );
            Ok(Some(IndexServiceEvent::FindEntryById {
                lookup_id,
                volume_id,
                entry_id,
            }))
        }
        IndexServiceEvent::Entries { entries } => {
            if unsafe { ImpersonateLoggedOnUser(client.as_raw_handle()) } == 0 {
                return Err("index_service_client_impersonation_failed".into());
            }
            let revert = Revert;
            #[cfg(feature = "native-qa")]
            let started = std::time::Instant::now();
            let filtered = filter_batch(entries, previous.take(), readable);
            drop(revert);
            #[cfg(feature = "native-qa")]
            if let Some(IndexServiceEvent::Entries { entries }) = &filtered {
                crate::global_index::qa_trace::record(&format!(
                    "index_service_visibility visible_rows={} batch_us={}",
                    entries.len(),
                    started.elapsed().as_micros()
                ));
            }
            Ok(filtered)
        }
        IndexServiceEvent::SourceState {
            volume_id,
            status,
            error,
        } => {
            // Recovery follows the typed status, never a provider's free-form
            // diagnostic (which may include paths from the SYSTEM scan).
            Ok(Some(IndexServiceEvent::SourceState {
                volume_id,
                error: error.map(|_| status.clone()),
                status,
            }))
        }
        IndexServiceEvent::Sources { mut sources } => {
            // Discovery for the UI is performed in the desktop process.
            // Service admission only needs identity and checkpoint evidence.
            for source in &mut sources {
                source.entry_count = 0;
                source.last_error = None;
                source.display_name.clone_from(&source.mount_path);
            }
            Ok(Some(IndexServiceEvent::Sources { sources }))
        }
        // Require an explicit disclosure decision for future wire events.
        event @ (IndexServiceEvent::EntryStale { .. }
        | IndexServiceEvent::ReconcileDirectory { .. }
        | IndexServiceEvent::VolumeEntriesStale { .. }
        | IndexServiceEvent::Checkpoint { .. }
        | IndexServiceEvent::SourceProvider { .. }
        | IndexServiceEvent::ResolveParentPath { .. }
        | IndexServiceEvent::FindEntryById { .. }) => Ok(Some(event)),
    }
}

fn filter_batch(
    mut entries: Vec<GlobalEntryInput>,
    previous: Option<String>,
    allow: impl FnMut(&mut GlobalEntryInput) -> bool,
) -> Option<IndexServiceEvent> {
    // USN upserts are singletons following a lookup. Revoke the already
    // admitted row if the client lost access since the previous checkpoint.
    let stale = previous.filter(|id| entries.len() == 1 && entries[0].entry_id() == *id);
    entries.retain_mut(allow);
    if entries.is_empty() {
        stale.map(|entry_id| IndexServiceEvent::EntryStale { entry_id })
    } else {
        Some(IndexServiceEvent::Entries { entries })
    }
}

pub(crate) fn readable(entry: &mut GlobalEntryInput) -> bool {
    refresh_entry(entry, false)
}

// A rename may carry attributes copied from a much older observation. Do
// not treat a now-reparsed object as evidence for its original subtree.
pub(crate) fn readable_for_rename(entry: &mut GlobalEntryInput) -> bool {
    refresh_entry(entry, true)
}

pub(crate) fn readable_rename_parent(path: &str, volume: &str, id: &str) -> bool {
    use std::os::windows::fs::MetadataExt;
    readable_metadata(path, volume, id, true)
        .is_some_and(|metadata| metadata.file_attributes() & 0x400 == 0)
}

fn refresh_entry(entry: &mut GlobalEntryInput, rename: bool) -> bool {
    let Some(metadata) = readable_metadata(
        &entry.path,
        &entry.volume_id,
        &entry.platform_file_id,
        entry.is_directory,
    ) else {
        return false;
    };
    if rename {
        use std::os::windows::fs::MetadataExt;
        let attributes = metadata.file_attributes();
        if attributes & 0x400 != 0 {
            return false;
        }
        entry.file_attributes = i64::from(attributes);
        entry.is_hidden = attributes & 0x2 != 0;
        entry.is_system = attributes & 0x4 != 0;
    }
    entry.size = logical_size(&metadata);
    // A USN record's timestamp describes a change, not file creation.
    entry.created_at_fs = unix_seconds(metadata.created());
    entry.modified_at_fs = unix_seconds(metadata.modified());
    true
}

fn unix_seconds(time: std::io::Result<std::time::SystemTime>) -> Option<i64> {
    let duration = time.ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    i64::try_from(duration.as_secs()).ok()
}

fn logical_size(metadata: &std::fs::Metadata) -> i64 {
    if metadata.is_dir() {
        0
    } else {
        metadata.len().min(i64::MAX as u64) as i64
    }
}

// A file reference is only unique on its own volume. Resolve the GUID from
// this handle, not a second path lookup vulnerable to drive-letter reuse.
fn handle_volume_id(file: &std::fs::File) -> Option<String> {
    let query = |buf: &mut [u16]| unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            VOLUME_NAME_GUID,
        ) as usize
    };
    let mut short = [0u16; 512];
    let count = query(&mut short);
    let mut long;
    let path = if count < short.len() {
        &short[..count]
    } else {
        if count > 32768 {
            return None;
        }
        long = vec![0; count];
        let copied = query(&mut long);
        if copied >= count {
            return None;
        }
        &long[..copied]
    };
    // The first 49 UTF-16 units are the same volume mount-point GUID
    // spelling used by GetVolumeNameForVolumeMountPointW during discovery.
    let prefix = String::from_utf16(path.get(..49)?).ok()?;
    if !prefix.starts_with(r"\\?\Volume{") || !prefix.ends_with(r"}\") {
        return None;
    }
    Some(super::super::volumes::source_id(&prefix))
}

// Also used in the interactive process for old catalogs and ACL changes
// between checkpoints, including ID-only open and reveal.
pub(crate) fn refresh_search_result(
    row: &mut crate::global_index::models::GlobalSearchResult,
) -> bool {
    let Some(metadata) = readable_metadata(
        &row.path,
        &row.volume_id,
        &row.platform_file_id,
        row.is_directory,
    ) else {
        return false;
    };
    row.size = logical_size(&metadata);
    row.created_at_fs = unix_seconds(metadata.created());
    row.modified_at_fs = unix_seconds(metadata.modified());
    true
}

pub(crate) fn readable_size(
    path: &str,
    volume_id: &str,
    platform_file_id: &str,
    is_directory: bool,
) -> Option<i64> {
    readable_metadata(path, volume_id, platform_file_id, is_directory).map(|m| logical_size(&m))
}

/// Bind both fields of the managed job fingerprint to the same readable
/// handle used to verify the volume GUID, file reference and object kind.
pub(crate) fn readable_size_and_mtime(
    path: &str,
    volume_id: &str,
    platform_file_id: &str,
    is_directory: bool,
) -> Option<(i64, i64)> {
    let metadata = readable_metadata(path, volume_id, platform_file_id, is_directory)?;
    Some((logical_size(&metadata), unix_seconds(metadata.modified())?))
}

// Reject non-drive paths, traversal components and alternate data streams
// before opening paths recovered from a previous catalogue or parent lookup.
pub(crate) fn local_drive_path(path: &str) -> bool {
    let local = path.strip_prefix(r"\\?\").unwrap_or(path);
    let bytes = local.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && &bytes[1..3] == b":\\"
        && !local[3..].contains([':', '/', '\0'])
        && !local[3..]
            .split('\\')
            .any(|part| matches!(part, "." | ".."))
}

fn readable_metadata(
    path: &str,
    volume_id: &str,
    platform_file_id: &str,
    is_directory: bool,
) -> Option<std::fs::Metadata> {
    if !local_drive_path(path) {
        return None;
    }
    use std::os::windows::fs::MetadataExt;
    // READ_DATA is LIST_DIRECTORY for directories. READ_ATTRIBUTES alone
    // would disclose files the client cannot read. Never read payload bytes.
    let Ok(file) = OpenOptions::new()
        .access_mode(FILE_READ_DATA | FILE_READ_ATTRIBUTES)
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
        )
        .open(path)
    else {
        return None;
    };
    let mut info = FILE_ID_INFO::default();
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            (&mut info as *mut FILE_ID_INFO).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    } == 0
    {
        return None;
    }
    let bytes = info.FileId.Identifier;
    let matches = match platform_file_id.len() {
        16 => u64::from_str_radix(platform_file_id, 16)
            .is_ok_and(|frn| bytes[..8] == frn.to_le_bytes() && bytes[8..] == [0; 8]),
        32 => u128::from_str_radix(platform_file_id, 16).is_ok_and(|id| bytes == id.to_be_bytes()),
        _ => false,
    };
    if !matches || handle_volume_id(&file)?.as_str() != volume_id {
        return None;
    }
    let Ok(metadata) = file.metadata() else {
        return None;
    };
    if (metadata.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0) != is_directory {
        return None;
    }
    Some(metadata)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str) -> GlobalEntryInput {
        let mut row = GlobalEntryInput::from_path("v", std::path::Path::new(name), "mft");
        row.platform_file_id = "0000000000000001".into();
        row
    }

    #[test]
    fn old_name_is_opaque_and_invalid_token_cannot_disclose_rows() {
        let invalid_token: OwnedHandle = std::fs::File::open(std::env::current_exe().unwrap())
            .unwrap()
            .into();
        let event = IndexServiceEvent::FindEntryByIdentity {
            lookup_id: "lookup".into(),
            volume_id: "v".into(),
            platform_file_id: "0000000000000001".into(),
            parent_platform_file_id: "0000000000000002".into(),
            name: "private.txt".into(),
        };
        let lookup = project(event, &invalid_token, &mut None).unwrap().unwrap();
        assert!(!serde_json::to_string(&lookup)
            .unwrap()
            .contains("private.txt"));
        assert!(matches!(lookup, IndexServiceEvent::FindEntryById { .. }));
        let fault = IndexServiceEvent::SourceState {
            volume_id: "v".into(),
            status: "rebuild_required".into(),
            error: Some("private.txt".into()),
        };
        let event = project(fault, &invalid_token, &mut None).unwrap().unwrap();
        let wire = serde_json::to_string(&event).unwrap();
        assert!(!wire.contains("private.txt"));
        assert!(wire.contains("rebuild_required"));
        let event = IndexServiceEvent::Entries {
            entries: vec![row("private.txt")],
        };
        assert!(project(event, &invalid_token, &mut None).is_err());
    }

    #[test]
    fn discovery_omits_private_labels_counts_and_diagnostics() {
        let unused_token: OwnedHandle = std::fs::File::open(std::env::current_exe().unwrap())
            .unwrap()
            .into();
        let mut volume = crate::global_index::tests::test_volume();
        volume.entry_count = 1729;
        volume.display_name = "private volume label".into();
        volume.last_error = Some("private path".into());
        let event = project(
            IndexServiceEvent::Sources {
                sources: vec![volume.clone()],
            },
            &unused_token,
            &mut None,
        )
        .unwrap()
        .unwrap();
        let IndexServiceEvent::Sources { sources } = event else {
            panic!("expected discovery");
        };
        assert_eq!(sources.len(), 1);
        let source = &sources[0];
        assert_eq!(source.id, volume.id);
        assert_eq!(source.journal_cursor, volume.journal_cursor);
        assert_eq!(source.display_name, volume.mount_path);
        assert_eq!(source.entry_count, 0);
        assert!(source.last_error.is_none());
    }

    #[test]
    fn only_absolute_local_drive_paths_reach_the_handle_check() {
        for path in [r"C:\", r"D:\résumé.txt", r"\\?\C:\资料\index.txt"] {
            assert!(local_drive_path(path), "{path}");
        }
        for path in [
            "",
            "C:relative",
            r"\\server\share",
            r"\\?\UNC\server\data",
            r"\\.\pipe\device",
            r"C:\dir\..\sibling",
            r"C:\file:stream",
            "C:/drive",
            "D:\\bad\0name",
        ] {
            assert!(!local_drive_path(path), "{path}");
        }
    }

    #[test]
    fn denied_metadata_never_reaches_the_wire() {
        let event = filter_batch(vec![row("private"), row("public")], None, |entry| {
            entry.name == "public"
        })
        .unwrap();
        let wire = serde_json::to_string(&event).unwrap();
        assert!(wire.contains("public"));
        assert!(!wire.contains("private"));
        assert!(filter_batch(vec![row("private")], None, |_| false).is_none());
    }

    #[test]
    fn revoked_access_invalidates_only_the_matching_previous_identity() {
        let id = row("private").entry_id();
        let event = filter_batch(vec![row("private")], Some(id.clone()), |_| false);
        assert_eq!(event, Some(IndexServiceEvent::EntryStale { entry_id: id }));
        assert!(
            filter_batch(vec![row("other")], Some(row("private").entry_id()), |_| {
                false
            })
            .is_none()
        );
    }

    #[test]
    fn live_fingerprint_detects_an_edit_with_unchanged_size_and_file_reference() {
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let path = std::env::temp_dir().join(format!("same-length-{}.txt", uuid::Uuid::new_v4()));
        std::fs::write(&path, b"first").unwrap();
        let file = std::fs::File::options()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        let mut details = BY_HANDLE_FILE_INFORMATION::default();
        assert_ne!(
            unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut details) },
            0
        );
        let id = format!(
            "{:08x}{:08x}",
            details.nFileIndexHigh, details.nFileIndexLow
        );
        let volume = handle_volume_id(&file).unwrap();
        let path = path.to_str().unwrap();
        let stamp = |seconds| std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
        file.set_modified(stamp(1_700_000_000)).unwrap();
        assert_eq!(
            readable_size_and_mtime(path, &volume, &id, false),
            Some((5, 1_700_000_000))
        );
        std::fs::write(path, b"other").unwrap();
        file.set_modified(stamp(1_700_000_020)).unwrap();
        assert_eq!(
            readable_size_and_mtime(path, &volume, &id, false),
            Some((5, 1_700_000_020))
        );
        assert_eq!(readable_size_and_mtime(path, &volume, &id, true), None);
        assert_eq!(
            readable_size_and_mtime(path, "wrong-volume", &id, false),
            None
        );
        drop(file);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn actual_file_identity_allows_readers_but_rejects_replacements() {
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let mut entry = row("public");
        entry.path = std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let file = std::fs::File::open(&entry.path).unwrap();
        let mut details = BY_HANDLE_FILE_INFORMATION::default();
        assert_ne!(
            unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut details) },
            0
        );
        entry.platform_file_id = format!(
            "{:08x}{:08x}",
            details.nFileIndexHigh, details.nFileIndexLow
        );
        let mount = &entry.path.strip_prefix(r"\\?\").unwrap_or(&entry.path)[..3];
        let guid = crate::global_index::windows::volumes::volume_guid(mount).unwrap();
        entry.volume_id = crate::global_index::windows::volumes::source_id("other-volume");
        assert!(
            !readable(&mut entry),
            "same FRN on another volume must fail"
        );
        entry.volume_id = crate::global_index::windows::volumes::source_id(&guid);
        assert!(readable(&mut entry));
        assert_eq!(
            entry.created_at_fs,
            unix_seconds(file.metadata().unwrap().created())
        );
        assert_eq!(
            entry.modified_at_fs,
            unix_seconds(file.metadata().unwrap().modified())
        );
        assert_eq!(entry.size as u64, file.metadata().unwrap().len());
        entry.platform_file_id = "ffffffffffffffff".into();
        assert!(!readable(&mut entry));
    }
}
