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
    FileIdInfo, GetFileInformationByHandleEx, FILE_ATTRIBUTE_DIRECTORY, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_READ_ATTRIBUTES,
    FILE_READ_DATA,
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
            let _revert = Revert;
            Ok(filter_batch(entries, previous.take(), readable))
        }
        other => Ok(Some(other)),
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

fn readable(entry: &mut GlobalEntryInput) -> bool {
    let Some(size) = readable_size(&entry.path, &entry.platform_file_id, entry.is_directory) else {
        return false;
    };
    entry.size = size;
    true
}

// Also used in the interactive process for old catalogs and ACL changes
// between checkpoints. Bind the size and identity to the same open handle.
pub(crate) fn readable_size(path: &str, platform_file_id: &str, is_directory: bool) -> Option<i64> {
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
    if !matches {
        return None;
    }
    let Ok(metadata) = file.metadata() else {
        return None;
    };
    if (metadata.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0) != is_directory {
        return None;
    }
    Some(if is_directory {
        0
    } else {
        metadata.len().min(i64::MAX as u64) as i64
    })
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
        let event = IndexServiceEvent::Entries {
            entries: vec![row("private.txt")],
        };
        assert!(project(event, &invalid_token, &mut None).is_err());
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
        assert!(readable(&mut entry));
        assert_eq!(entry.size as u64, file.metadata().unwrap().len());
        entry.platform_file_id = "ffffffffffffffff".into();
        assert!(!readable(&mut entry));
    }
}
