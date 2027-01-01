use super::mft::{
    device_io_control_bytes, mft_integrity_error, open_volume, parse_mft_page, query_journal,
    MftRecord,
};
use super::{mft, volumes::volume_device_path};
use crate::global_index::coordinator::{
    DirectoryReconciliation, GlobalIndexError, GlobalIndexSink,
};
use crate::global_index::models::{
    GlobalEntry, GlobalEntryInput, GlobalSourceDescriptor, PROVIDER_WINDOWS_MFT_USN,
};
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_HANDLE_EOF, HANDLE};
use windows_sys::Win32::System::Ioctl::{
    FSCTL_READ_USN_JOURNAL, READ_USN_JOURNAL_DATA_V0, USN_REASON_BASIC_INFO_CHANGE,
    USN_REASON_CLOSE, USN_REASON_DATA_EXTEND, USN_REASON_DATA_OVERWRITE,
    USN_REASON_DATA_TRUNCATION, USN_REASON_EA_CHANGE, USN_REASON_FILE_CREATE,
    USN_REASON_FILE_DELETE, USN_REASON_HARD_LINK_CHANGE, USN_REASON_RENAME_NEW_NAME,
    USN_REASON_RENAME_OLD_NAME, USN_REASON_SECURITY_CHANGE,
};

const READ_BUFFER_SIZE: usize = 1024 * 1024;
const CHANGE_REASONS: u32 = USN_REASON_DATA_OVERWRITE
    | USN_REASON_DATA_EXTEND
    | USN_REASON_DATA_TRUNCATION
    | USN_REASON_BASIC_INFO_CHANGE
    | USN_REASON_EA_CHANGE
    | USN_REASON_SECURITY_CHANGE
    | USN_REASON_FILE_CREATE
    | USN_REASON_FILE_DELETE
    | USN_REASON_RENAME_OLD_NAME
    | USN_REASON_RENAME_NEW_NAME
    | USN_REASON_HARD_LINK_CHANGE
    | USN_REASON_CLOSE;

pub(crate) struct UsnSyncResult {
    pub(crate) directory_path_changed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UsnChangeAction {
    Stale,
    Upsert,
    Ignore,
}

pub(crate) fn sync_volume(
    source: &GlobalSourceDescriptor,
    sink: &mut dyn GlobalIndexSink,
    cancel: &AtomicBool,
) -> Result<UsnSyncResult, GlobalIndexError> {
    let handle = open_volume(&source.volume.mount_path)?;
    let result = sync_with_handle(source, handle, sink, cancel);
    unsafe {
        CloseHandle(handle);
    }
    result
}

fn sync_with_handle(
    source: &GlobalSourceDescriptor,
    handle: HANDLE,
    sink: &mut dyn GlobalIndexSink,
    cancel: &AtomicBool,
) -> Result<UsnSyncResult, GlobalIndexError> {
    let journal = query_journal(handle)?;
    let saved_cursor = validate_checkpoint(
        source,
        sink,
        journal.UsnJournalID,
        journal.FirstUsn,
        journal.NextUsn,
    )?;
    let Some(saved_cursor) = saved_cursor else {
        sink.checkpoint(
            &source.volume.id,
            Some(&journal.UsnJournalID.to_string()),
            Some(&journal.NextUsn.to_string()),
        )?;
        return Ok(UsnSyncResult {
            directory_path_changed: false,
        });
    };

    let mut cursor = saved_cursor;
    if cursor == journal.NextUsn {
        sink.checkpoint(
            &source.volume.id,
            Some(&journal.UsnJournalID.to_string()),
            Some(&cursor.to_string()),
        )?;
        return Ok(UsnSyncResult {
            directory_path_changed: false,
        });
    }
    let mut tail = RenameTail::default();
    let mut output = vec![0u8; READ_BUFFER_SIZE];
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(GlobalIndexError::Paused);
        }
        let input = READ_USN_JOURNAL_DATA_V0 {
            StartUsn: cursor,
            ReasonMask: CHANGE_REASONS,
            ReturnOnlyOnClose: 0,
            Timeout: 0,
            BytesToWaitFor: 0,
            UsnJournalID: journal.UsnJournalID,
        };
        let input_bytes = unsafe {
            std::slice::from_raw_parts(
                (&input as *const READ_USN_JOURNAL_DATA_V0).cast::<u8>(),
                std::mem::size_of::<READ_USN_JOURNAL_DATA_V0>(),
            )
        };
        let bytes = match unsafe {
            device_io_control_bytes(handle, FSCTL_READ_USN_JOURNAL, input_bytes, &mut output)
        } {
            Ok(bytes) => bytes,
            Err(error) if mft::is_win32_error(&error, ERROR_HANDLE_EOF) => break,
            Err(error) => return classify_read_error(&source.volume.id, sink, error),
        };
        // The volume may grow between QUERY_USN_JOURNAL and READ_USN_JOURNAL.
        // Accept an advanced boundary only after proving it on the same journal.
        let upper = if bytes >= 8
            && i64::from_le_bytes(output[..8].try_into().unwrap()) > journal.NextUsn
        {
            let current = query_journal(handle)?;
            if current.UsnJournalID != journal.UsnJournalID || current.FirstUsn > cursor {
                return require_rebuild(&source.volume.id, sink, "USN journal changed during read");
            }
            current.NextUsn
        } else {
            journal.NextUsn
        };
        let (next_cursor, records) =
            parse_sync_page(&source.volume.id, sink, &output[..bytes], cursor, upper)?;

        if apply_page(source, sink, records, cancel, &mut tail)? {
            return Ok(UsnSyncResult {
                directory_path_changed: true,
            });
        }
        cursor = next_cursor as i64;
        if cursor <= saved_cursor || cursor >= journal.NextUsn {
            break;
        }
    }
    // No durable checkpoint may consume the first half of a rename.
    if matches!(tail, RenameTail::Old(_)) {
        return Ok(UsnSyncResult {
            directory_path_changed: true,
        });
    }
    sink.checkpoint(
        &source.volume.id,
        Some(&journal.UsnJournalID.to_string()),
        Some(&cursor.to_string()),
    )?;
    Ok(UsnSyncResult {
        directory_path_changed: false,
    })
}

// Only adjacent records from the same validated journal read can pair.
// Keep one event between buffers. Never persist this as a second cursor.
#[derive(Default)]
enum RenameTail {
    #[default]
    None,
    Old(MftRecord),
    New(MftRecord),
}

#[cfg(test)]
fn apply_records(
    source: &GlobalSourceDescriptor,
    sink: &mut dyn GlobalIndexSink,
    records: Vec<MftRecord>,
    cancel: &AtomicBool,
) -> Result<bool, GlobalIndexError> {
    let mut tail = RenameTail::default();
    Ok(apply_page(source, sink, records, cancel, &mut tail)? || matches!(tail, RenameTail::Old(_)))
}

fn apply_page(
    source: &GlobalSourceDescriptor,
    sink: &mut dyn GlobalIndexSink,
    records: Vec<MftRecord>,
    cancel: &AtomicBool,
    tail: &mut RenameTail,
) -> Result<bool, GlobalIndexError> {
    for record in records {
        if cancel.load(Ordering::Acquire) {
            return Err(GlobalIndexError::Paused);
        }
        match std::mem::take(tail) {
            RenameTail::Old(old) => {
                if !rename_pair(&old, &record)
                    || !try_directory_pair(source, sink, &old, &record, cancel)?
                {
                    return Ok(true);
                }
                *tail = RenameTail::New(record);
                continue;
            }
            RenameTail::New(new)
                if record.reason == (USN_REASON_RENAME_NEW_NAME | USN_REASON_CLOSE)
                    && record.file_reference == new.file_reference
                    && record.parent_reference == new.parent_reference
                    && record.attributes == new.attributes
                    && record.name == new.name =>
            {
                continue
            }
            _ => {}
        }
        if directory_rename(&record) {
            if record.reason != USN_REASON_RENAME_OLD_NAME {
                return Ok(true);
            }
            *tail = RenameTail::Old(record);
            continue;
        }
        match classify_usn_change(record.reason) {
            UsnChangeAction::Stale => {
                if let Some(entry) = sink.find_entry_by_identity(
                    &source.volume.id,
                    &record.file_reference,
                    &record.parent_reference,
                    &record.name,
                )? {
                    sink.mark_entry_stale(&entry.id)?;
                }
                continue;
            }
            UsnChangeAction::Ignore => continue,
            UsnChangeAction::Upsert => {}
        }
        let existing = sink.find_entry_by_identity(
            &source.volume.id,
            &record.file_reference,
            &record.parent_reference,
            &record.name,
        )?;
        let Some(path) = resolve_change_path(source, sink, &record)? else {
            // A missing parent is not the volume root. The service cannot
            // project this row to the client without a verified path.
            if let Some(entry) = existing {
                sink.mark_entry_stale(&entry.id)?;
            }
            return require_rebuild(
                &source.volume.id,
                sink,
                "USN parent could not be resolved before checkpoint",
            );
        };
        let input = change_to_entry(source, &record, path, existing.as_ref());
        sink.write_batch(std::slice::from_ref(&input))?;
    }
    Ok(false)
}

fn directory_rename(record: &MftRecord) -> bool {
    record.attributes & 0x10 != 0
        && record.reason & (USN_REASON_RENAME_OLD_NAME | USN_REASON_RENAME_NEW_NAME) != 0
}

fn rename_pair(old: &MftRecord, new: &MftRecord) -> bool {
    old.reason == USN_REASON_RENAME_OLD_NAME
        && new.reason & !USN_REASON_CLOSE == USN_REASON_RENAME_NEW_NAME
        && new.attributes & 0x10 != 0
        && (old.attributes | new.attributes) & 0x400 == 0
        && !mft::is_ntfs_root_reference(&old.file_reference)
        && old.file_reference == new.file_reference
        && (old.parent_reference != new.parent_reference || old.name != new.name)
        && [old, new].into_iter().all(|record| {
            record.file_reference != record.parent_reference
                && !matches!(record.name.as_str(), "" | "." | "..")
                && !record.name.contains([':', '\\', '/', '\0', '\u{fffd}'])
        })
}

fn try_directory_pair(
    source: &GlobalSourceDescriptor,
    sink: &mut dyn GlobalIndexSink,
    old: &MftRecord,
    new: &MftRecord,
    cancel: &AtomicBool,
) -> Result<bool, GlobalIndexError> {
    let volume = &source.volume;
    let Some(new_path) = resolve_change_path(source, sink, new)? else {
        return Ok(false);
    };
    // A move can cross a protected boundary without changing the basename.
    // Never infer its old location from the destination parent.
    let old_path = if old.parent_reference == new.parent_reference {
        std::path::Path::new(&new_path)
            .with_file_name(&old.name)
            .to_string_lossy()
            .into_owned()
    } else if let Some(path) = resolve_change_path(source, sink, old)? {
        path
    } else {
        return Ok(false);
    };
    let old_entry = sink.find_entry_by_identity(
        &volume.id,
        &old.file_reference,
        &old.parent_reference,
        &old.name,
    )?;
    let root = std::path::Path::new(&volume.mount_path);
    let path = std::path::Path::new(&new_path);
    // The system-reserved boundary is independent of the user's scope
    // mode. Never skip a legacy visible entry or a boundary crossing.
    let reserved =
        |path: &std::path::Path| crate::global_index::coverage::reserved_tree(path, root, true);
    if reserved(path) || reserved(std::path::Path::new(&old_path)) {
        return Ok(reserved(path)
            && reserved(std::path::Path::new(&old_path))
            && old_entry
                .as_ref()
                .is_none_or(|row| row.is_stale && row.path == old_path));
    }
    let matches_record = |entry: &GlobalEntry, record: &MftRecord, path: &str| {
        entry.is_directory
            && entry.volume_id == volume.id
            && entry.platform_file_id == record.file_reference
            && entry.parent_platform_file_id == record.parent_reference
            && entry.name == record.name
            && entry.path == path
    };
    let Some(previous) = old_entry.filter(|entry| matches_record(entry, old, &old_path)) else {
        return Ok(false);
    };
    // The service projects this through the original caller's token. Reading
    // it back forces the pending batch to commit before resolving descendants.
    let input = change_to_entry(source, new, new_path, Some(&previous));
    sink.write_batch(std::slice::from_ref(&input))?;
    let updated = sink.find_entry_by_identity(
        &volume.id,
        &new.file_reference,
        &new.parent_reference,
        &new.name,
    )?;
    let Some(updated) = updated.filter(|entry| {
        matches_record(entry, new, &input.path) && entry.is_stale == previous.is_stale
    }) else {
        return Ok(false);
    };
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(GlobalIndexError::Paused);
        }
        match sink.reconcile_directory(&volume.id, &previous.id, &updated.id)? {
            DirectoryReconciliation::Pending => continue,
            DirectoryReconciliation::Applied => return Ok(true),
            DirectoryReconciliation::RebuildRequired => return Ok(false),
        }
    }
}

pub(crate) fn require_rebuild<T>(
    volume_id: &str,
    sink: &mut dyn GlobalIndexSink,
    message: impl Into<String>,
) -> Result<T, GlobalIndexError> {
    let message = message.into();
    sink.set_source_state(
        volume_id,
        crate::global_index::models::INDEX_STATUS_REBUILD_REQUIRED,
        Some(&message),
    )?;
    Err(GlobalIndexError::RebuildRequired(message))
}

pub(super) fn validate_checkpoint(
    source: &GlobalSourceDescriptor,
    sink: &mut dyn GlobalIndexSink,
    journal_id: u64,
    first_usn: i64,
    next_usn: i64,
) -> Result<Option<i64>, GlobalIndexError> {
    if source
        .volume
        .journal_id
        .as_deref()
        .is_some_and(|saved| saved != journal_id.to_string())
    {
        return require_rebuild(
            &source.volume.id,
            sink,
            "USN Journal ID changed; a volume rebuild is required",
        );
    }
    let cursor = source.volume.journal_cursor.as_deref().and_then(|value| {
        value
            .parse::<i64>()
            .ok()
            .filter(|v| *v >= 0 && v.to_string() == value)
    });
    if (source.volume.last_full_index_at.is_some()
        || source.volume.journal_cursor.is_some()
        || source.volume.journal_id.is_some())
        && (cursor.is_none() || source.volume.journal_id.is_none())
    {
        return require_rebuild(&source.volume.id, sink, "USN checkpoint missing or invalid");
    }
    if cursor.is_some_and(|cursor| cursor < first_usn || cursor > next_usn) {
        return require_rebuild(
            &source.volume.id,
            sink,
            "USN Journal cursor is outside the available history",
        );
    }
    Ok(cursor)
}

pub(super) fn parse_sync_page(
    volume_id: &str,
    sink: &mut dyn GlobalIndexSink,
    page: &[u8],
    cursor: i64,
    next_usn: i64,
) -> Result<(u64, Vec<MftRecord>), GlobalIndexError> {
    if page.len() < 8 {
        return require_rebuild(
            volume_id,
            sink,
            mft_integrity_error("USN page is shorter than the continuation cursor").to_string(),
        );
    }
    let (next_cursor, records) = match parse_mft_page(page) {
        Ok(parsed) => parsed,
        Err(error) => {
            return require_rebuild(
                volume_id,
                sink,
                format!("USN journal data could not be parsed: {error}"),
            )
        }
    };
    if next_cursor as i64 <= cursor || next_cursor as i64 > next_usn {
        return require_rebuild(
            volume_id,
            sink,
            "USN journal cursor is not continuous; a volume rebuild is required",
        );
    }
    Ok((next_cursor, records))
}

fn classify_usn_change(reason: u32) -> UsnChangeAction {
    // Ordinary file reasons accumulate through CLOSE. DELETE is terminal,
    // but an accumulated old-name bit must never retire the new spelling.
    // Directory renames are handled separately by the proven-pair path.
    if reason & USN_REASON_FILE_DELETE != 0 {
        UsnChangeAction::Stale
    } else if reason & USN_REASON_RENAME_NEW_NAME != 0 {
        UsnChangeAction::Upsert
    } else if reason & USN_REASON_RENAME_OLD_NAME != 0 {
        UsnChangeAction::Stale
    } else if reason & (CHANGE_REASONS & !USN_REASON_RENAME_OLD_NAME) != 0 {
        UsnChangeAction::Upsert
    } else {
        UsnChangeAction::Ignore
    }
}

pub(super) fn classify_read_error<T>(
    volume_id: &str,
    sink: &mut dyn GlobalIndexSink,
    error: GlobalIndexError,
) -> Result<T, GlobalIndexError> {
    if is_journal_history_error(&error) {
        require_rebuild(
            volume_id,
            sink,
            format!("USN journal history is no longer readable: {error}"),
        )
    } else {
        Err(error)
    }
}

fn is_journal_history_error(error: &GlobalIndexError) -> bool {
    matches!(error, GlobalIndexError::WindowsIo(1181 | 1178 | 1179))
}

fn resolve_change_path(
    source: &GlobalSourceDescriptor,
    sink: &mut dyn GlobalIndexSink,
    record: &MftRecord,
) -> Result<Option<String>, GlobalIndexError> {
    let parent = if mft::is_ntfs_root_reference(&record.parent_reference) {
        source.volume.mount_path.clone()
    } else if let Some(path) = mft::extend_parent(
        &source.volume.mount_path,
        source.volume.filesystem_type.eq_ignore_ascii_case("NTFS"),
        &record.parent_reference,
    ) {
        path
    } else if let Some(path) =
        sink.resolve_parent_path(&source.volume.id, &record.parent_reference)?
    {
        path
    } else {
        return Ok(None);
    };
    if parent.ends_with(['\\', '/']) {
        Ok(Some(format!("{parent}{}", record.name)))
    } else {
        Ok(Some(format!(r"{parent}\{}", record.name)))
    }
}

fn change_to_entry(
    source: &GlobalSourceDescriptor,
    record: &MftRecord,
    path: String,
    existing: Option<&GlobalEntry>,
) -> GlobalEntryInput {
    let is_directory = record.attributes & 0x10 != 0;
    let extension = if is_directory {
        String::new()
    } else {
        std::path::Path::new(&record.name)
            .extension()
            .map(|value| value.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    };
    GlobalEntryInput {
        volume_id: source.volume.id.clone(),
        platform_file_id: record.file_reference.clone(),
        parent_platform_file_id: record.parent_reference.clone(),
        name: record.name.clone(),
        path,
        extension,
        is_directory,
        size: existing.map(|value| value.size).unwrap_or_default(),
        created_at_fs: existing
            .and_then(|value| value.created_at_fs)
            .or(record.timestamp),
        modified_at_fs: record
            .timestamp
            .or_else(|| existing.and_then(|value| value.modified_at_fs)),
        file_attributes: i64::from(record.attributes),
        is_hidden: record.attributes & 0x2 != 0,
        is_system: record.attributes & 0x4 != 0,
        source_provider: PROVIDER_WINDOWS_MFT_USN.to_string(),
        last_seen_at: crate::global_index::models::unix_now(),
    }
}

#[allow(dead_code)]
fn _volume_path_for_diagnostics(source: &GlobalSourceDescriptor) -> String {
    volume_device_path(&source.volume.mount_path)
}

#[allow(dead_code)]
fn _last_error() -> u32 {
    unsafe { GetLastError() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::global_index::models::GlobalVolume;
    use crate::global_index::windows::mft::MftRecord;

    fn directory(name: &str, reason: u32) -> MftRecord {
        MftRecord {
            file_reference: "000100000000001e".into(),
            parent_reference: "0005000000000005".into(),
            name: name.into(),
            attributes: 0x10,
            reason,
            timestamp: Some(11),
        }
    }

    #[test]
    fn adjacent_directory_pair_and_close_reconcile_once_without_rebuilding() {
        use super::super::service::p1_tests::{owned_entry, source, Sink};
        let descriptor = GlobalSourceDescriptor { volume: source() };
        let old = directory("old", USN_REASON_RENAME_OLD_NAME);
        let new = directory("新目录", USN_REASON_RENAME_NEW_NAME);
        let close = directory("新目录", USN_REASON_RENAME_NEW_NAME | USN_REASON_CLOSE);
        for (ancestor, split) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut previous = owned_entry();
            previous.is_directory = true;
            previous.is_stale = ancestor;
            previous.platform_file_id = old.file_reference.clone();
            previous.parent_platform_file_id = old.parent_reference.clone();
            previous.name = old.name.clone();
            previous.path = r"Z:\old".into();
            let mut current = previous.clone();
            current.name = new.name.clone();
            current.id = "renamed".into();
            current.path = r"Z:\新目录".into();
            let mut sink = Sink::default();
            sink.set_lookup(previous);
            sink.renamed = Some(current);
            if split {
                let mut tail = RenameTail::default();
                let cancel = AtomicBool::new(false);
                for event in [old.clone(), new.clone(), close.clone()] {
                    assert!(
                        !apply_page(&descriptor, &mut sink, vec![event], &cancel, &mut tail)
                            .unwrap()
                    );
                }
                assert!(matches!(tail, RenameTail::None));
            } else {
                assert!(!apply_records(
                    &descriptor,
                    &mut sink,
                    vec![old.clone(), new.clone(), close.clone()],
                    &AtomicBool::new(false)
                )
                .unwrap());
            }
            assert_eq!((sink.batch_writes, sink.reconciled), (1, 1));
        }
    }

    #[test]
    fn unproven_directory_change_leaves_checkpoint_for_recovery() {
        use super::super::service::p1_tests::{source, Sink};
        let descriptor = GlobalSourceDescriptor { volume: source() };
        let old = directory("old", USN_REASON_RENAME_OLD_NAME);
        let new = directory("new", USN_REASON_RENAME_NEW_NAME);
        let mut moved = new.clone();
        moved.parent_reference = "0001000000000010".into();
        let mut foreign = new.clone();
        foreign.file_reference = "0001000000000011".into();
        for page in [
            vec![old.clone()],
            vec![new.clone()],
            vec![old.clone(), foreign],
            vec![old.clone(), moved],
            vec![old, new],
        ] {
            let mut sink = Sink::default();
            assert!(apply_records(&descriptor, &mut sink, page, &AtomicBool::new(false)).unwrap());
            assert_eq!((sink.writes, sink.reconciled), (0, 0));
        }
    }

    #[test]
    fn directory_move_with_same_name_uses_both_parent_references_and_finishes_all_pages() {
        use super::super::service::p1_tests::{owned_entry, source, Sink};
        let descriptor = GlobalSourceDescriptor { volume: source() };
        let mut old = directory("相册", USN_REASON_RENAME_OLD_NAME);
        old.parent_reference = "0001000000000041".into();
        let mut new = directory("相册", USN_REASON_RENAME_NEW_NAME);
        new.parent_reference = "0001000000000042".into();
        let mut previous = owned_entry();
        previous.is_directory = true;
        previous.platform_file_id = old.file_reference.clone();
        previous.parent_platform_file_id = old.parent_reference.clone();
        previous.name = old.name.clone();
        previous.path = r"Z:\a\相册".into();
        let mut current = previous.clone();
        current.id = "new".into();
        current.parent_platform_file_id = new.parent_reference.clone();
        current.path = r"Z:\b\相册".into();
        let mut sink = Sink::default();
        sink.parents
            .insert(old.parent_reference.clone(), r"Z:\a".into());
        sink.parents
            .insert(new.parent_reference.clone(), r"Z:\b".into());
        sink.set_lookup(previous.clone());
        sink.renamed = Some(current);
        sink.pending_pages = 3;
        assert!(!apply_records(
            &descriptor,
            &mut sink,
            vec![old.clone(), new.clone()],
            &AtomicBool::new(false)
        )
        .unwrap());
        assert_eq!(
            (sink.batch_writes, sink.reconciled, sink.pending_pages),
            (1, 1, 0)
        );

        let mut invalid = Sink::default();
        invalid.parents = sink.parents;
        previous.path = r"Z:\different\相册".into();
        invalid.set_lookup(previous);
        assert!(apply_records(
            &descriptor,
            &mut invalid,
            vec![old, new],
            &AtomicBool::new(false)
        )
        .unwrap());
        assert_eq!((invalid.batch_writes, invalid.reconciled), (0, 0));
    }

    #[test]
    fn directory_move_skips_only_when_both_actual_parents_are_reserved() {
        use super::super::service::p1_tests::{source, Sink};
        let descriptor = GlobalSourceDescriptor { volume: source() };
        let mut old = directory("cache", USN_REASON_RENAME_OLD_NAME);
        old.parent_reference = "0001000000000041".into();
        let mut new = directory("cache", USN_REASON_RENAME_NEW_NAME);
        new.parent_reference = "0001000000000042".into();
        for (from, to, rebuild) in [
            (r"Z:\$Recycle.Bin\a", r"Z:\$Recycle.Bin\b", false),
            (r"Z:\work", r"Z:\$Recycle.Bin\b", true),
            (r"Z:\$Recycle.Bin\a", r"Z:\work", true),
        ] {
            let mut sink = Sink::default();
            sink.parents
                .insert(old.parent_reference.clone(), from.into());
            sink.parents.insert(new.parent_reference.clone(), to.into());
            assert_eq!(
                apply_records(
                    &descriptor,
                    &mut sink,
                    vec![old.clone(), new.clone()],
                    &AtomicBool::new(false)
                )
                .unwrap(),
                rebuild
            );
            assert_eq!((sink.writes, sink.reconciled), (0, 0));
        }
    }

    #[test]
    fn accumulated_file_close_keeps_new_name_and_never_resurrects_deletions() {
        use super::super::service::p1_tests::{owned_entry, source, Sink};
        let descriptor = GlobalSourceDescriptor { volume: source() };
        let reason = USN_REASON_RENAME_NEW_NAME
            | USN_REASON_RENAME_OLD_NAME
            | USN_REASON_CLOSE
            | USN_REASON_DATA_OVERWRITE;
        let mut file = directory("new.txt", reason);
        file.attributes = 0;
        let mut sink = Sink::default();
        sink.set_lookup(owned_entry());
        let cancel = AtomicBool::new(false);
        assert!(!apply_records(&descriptor, &mut sink, vec![file.clone()], &cancel).unwrap());
        assert_eq!(sink.batch_writes, 1);
        file.reason |= USN_REASON_FILE_DELETE | USN_REASON_FILE_CREATE;
        assert!(!apply_records(&descriptor, &mut sink, vec![file.clone()], &cancel).unwrap());
        assert_eq!(sink.batch_writes, 1);
        file.reason = USN_REASON_RENAME_NEW_NAME;
        file.parent_reference = "unresolved".into();
        assert!(matches!(
            apply_records(&descriptor, &mut sink, vec![file], &cancel),
            Err(GlobalIndexError::RebuildRequired(_))
        ));
        assert_eq!(sink.batch_writes, 1);
    }

    #[test]
    fn classifies_create_delete_and_rename_records_without_silent_drops() {
        assert_eq!(
            classify_usn_change(USN_REASON_FILE_DELETE),
            UsnChangeAction::Stale
        );
        assert_eq!(
            classify_usn_change(USN_REASON_RENAME_OLD_NAME),
            UsnChangeAction::Stale
        );
        assert_eq!(
            classify_usn_change(USN_REASON_FILE_CREATE),
            UsnChangeAction::Upsert
        );
        assert_eq!(
            classify_usn_change(USN_REASON_RENAME_NEW_NAME),
            UsnChangeAction::Upsert
        );
        assert_eq!(classify_usn_change(0), UsnChangeAction::Ignore);
    }

    #[test]
    fn change_to_entry_preserves_existing_size_without_reading_contents() {
        let source = GlobalSourceDescriptor {
            volume: GlobalVolume {
                id: "volume".to_string(),
                platform: "windows".to_string(),
                stable_volume_id: "stable".to_string(),
                display_name: "C".to_string(),
                mount_path: "C:\\".to_string(),
                filesystem_type: "NTFS".to_string(),
                drive_kind: "fixed".to_string(),
                enabled: true,
                scope_authorization_state: "authorized".to_string(),
                provider: PROVIDER_WINDOWS_MFT_USN.to_string(),
                index_status: "ready".to_string(),
                last_error: None,
                journal_id: None,
                journal_cursor: None,
                last_full_index_at: None,
                last_incremental_sync_at: None,
                entry_count: 1,
                created_at: 0,
                updated_at: 0,
            },
        };
        let existing = GlobalEntry {
            id: "entry".to_string(),
            volume_id: "volume".to_string(),
            platform_file_id: "1".to_string(),
            parent_platform_file_id: "0".to_string(),
            name: "a.txt".to_string(),
            name_normalized: "a.txt".to_string(),
            path: "C:\\a.txt".to_string(),
            path_normalized: "c:/a.txt".to_string(),
            extension: "txt".to_string(),
            is_directory: false,
            size: 42,
            created_at_fs: Some(1),
            modified_at_fs: Some(2),
            file_attributes: 0,
            is_hidden: false,
            is_system: false,
            is_stale: false,
            source_provider: PROVIDER_WINDOWS_MFT_USN.to_string(),
            last_seen_at: 3,
        };
        let record = MftRecord {
            file_reference: "1".to_string(),
            parent_reference: "0".to_string(),
            name: "a.txt".to_string(),
            timestamp: Some(4),
            reason: USN_REASON_DATA_EXTEND,
            attributes: 0,
        };
        let input = change_to_entry(&source, &record, "C:\\a.txt".to_string(), Some(&existing));
        assert_eq!(input.size, 42);
        assert_eq!(input.modified_at_fs, Some(4));
    }

    #[test]
    fn journal_history_errors_are_rebuild_signals() {
        for code in [1181, 1178, 1179] {
            assert!(is_journal_history_error(&GlobalIndexError::WindowsIo(code)));
        }
        assert!(!is_journal_history_error(&GlobalIndexError::WindowsIo(5)));
        assert!(!is_journal_history_error(&GlobalIndexError::Provider(
            "Win32 error 1181".into()
        )));
    }
}
