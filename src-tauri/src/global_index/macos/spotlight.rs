use super::{
    pending::{reserve_callback_items, MAX_PENDING_SPOTLIGHT_ENTRIES},
    KnownEntries, PendingUpdates,
};
use crate::global_index::models::{
    normalize_path, GlobalEntryInput, MACOS_FILE_ATTRIBUTE_CLOUD_NOT_LOCAL,
    MACOS_FILE_ATTRIBUTE_CONTENT_DOWNLOADING, MACOS_FILE_ATTRIBUTE_CONTENT_UNKNOWN,
    MACOS_FILE_ATTRIBUTE_FILE_PROVIDER, MACOS_FILE_ATTRIBUTE_HARD_LINK,
    MACOS_FILE_ATTRIBUTE_ICLOUD, MACOS_FILE_ATTRIBUTE_PACKAGE, PROVIDER_MACOS_SPOTLIGHT,
};
use crate::global_index::wake::{GlobalIndexWakeReason, GlobalIndexWakeSlot};
use crate::platform::macos::run_loop::{LifecycleRunLoop, NativeRunLoopStopSignal};
use block2::RcBlock;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_foundation::{
    NSArray, NSDate, NSMetadataItem, NSMetadataItemFSContentChangeDateKey,
    NSMetadataItemFSCreationDateKey, NSMetadataItemFSNameKey, NSMetadataItemFSSizeKey,
    NSMetadataItemPathKey, NSMetadataItemURLKey, NSMetadataQuery,
    NSMetadataQueryUpdateAddedItemsKey, NSMetadataQueryUpdateChangedItemsKey,
    NSMetadataQueryUpdateRemovedItemsKey, NSNotification, NSNotificationCenter, NSNumber,
    NSObjectProtocol, NSPredicate, NSRunLoop, NSString, NSURL,
};
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub(super) struct SpotlightWatcherHandle {
    stopped: Arc<AtomicBool>,
    stop_signal: Arc<NativeRunLoopStopSignal>,
    thread: Option<JoinHandle<()>>,
    pub(super) starting: Option<std::sync::mpsc::Receiver<()>>,
}

impl SpotlightWatcherHandle {
    pub(super) fn finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    pub(super) fn stop(&mut self) -> Result<(), String> {
        self.stopped.store(true, Ordering::Release);
        self.stop_signal.request_stop();
        super::join_watcher(&mut self.thread, "macos_spotlight_watcher")
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpotlightCollectionSummary {
    pub processed: usize,
    pub path_fallbacks: usize,
    pub skipped: usize,
    pub full_disk_access_required: bool,
    pub external_volume_not_indexed: bool,
}

struct SpotlightMetadataContext {
    physical_root_device: Option<u64>,
    physical_root_volume: crate::platform::macos::MacVolumeSemantics,
    parent_identities: HashMap<PathBuf, String>,
}

impl SpotlightMetadataContext {
    fn new(source_root: &Path) -> Self {
        let physical_root = if source_root == Path::new("/") {
            Path::new("/System/Volumes/Data")
        } else {
            source_root
        };
        Self {
            physical_root_device: fs::symlink_metadata(physical_root)
                .ok()
                .map(|metadata| metadata.dev()),
            physical_root_volume: crate::platform::macos::volume::inspect(physical_root),
            parent_identities: HashMap::new(),
        }
    }

    fn parent_identity(&mut self, parent: &Path) -> String {
        if let Some(identity) = self.parent_identities.get(parent) {
            return identity.clone();
        }
        // Keep this cache bounded for large Spotlight result sets while still
        // sharing parent metadata across each 512-item conversion batch.
        if self.parent_identities.len() >= 512 {
            self.parent_identities.clear();
        }
        let metadata = fs::symlink_metadata(parent).ok();
        let identity = mac_file_identity(parent, metadata.as_ref());
        self.parent_identities
            .insert(parent.to_path_buf(), identity.clone());
        identity
    }

    fn clear_parent_batch(&mut self) {
        self.parent_identities.clear();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpotlightUpdateAction {
    Upsert,
    Stale,
    Reconcile,
}

fn classify_spotlight_update(removed: bool, path_identity_fallback: bool) -> SpotlightUpdateAction {
    if path_identity_fallback {
        SpotlightUpdateAction::Reconcile
    } else if removed {
        SpotlightUpdateAction::Stale
    } else {
        SpotlightUpdateAction::Upsert
    }
}

#[cfg(test)]
pub fn stream_local_computer_entries<F>(
    volume_id: &str,
    cancel: &AtomicBool,
    on_batch: F,
) -> Result<SpotlightCollectionSummary, String>
where
    F: FnMut(&[GlobalEntryInput]) -> Result<(), String>,
{
    stream_source_entries(volume_id, Path::new("/"), cancel, on_batch)
}
pub(super) fn path_in_source(root: &Path, path: &Path) -> bool {
    path.is_absolute()
        && path.starts_with(root)
        && !path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        && (root != Path::new("/")
            || (!path.starts_with("/Volumes") && !path.starts_with("/Network")))
}
pub fn stream_source_entries<F>(
    volume_id: &str,
    source_root: &Path,
    cancel: &AtomicBool,
    mut on_batch: F,
) -> Result<SpotlightCollectionSummary, String>
where
    F: FnMut(&[GlobalEntryInput]) -> Result<(), String>,
{
    super::trace_native_qa_phase("spotlight.initial.cancel_check", "begin");
    if cancel.load(Ordering::Acquire) {
        return Err("macos_spotlight_query_paused".to_string());
    }
    super::trace_native_qa_phase("spotlight.initial.cancel_check", "end");
    super::trace_native_qa_phase("spotlight.initial.volume_identity", "begin");
    if !super::volumes::source_id_matches(volume_id, source_root) {
        return Err("macos_volume_identity_changed".into());
    }
    super::trace_native_qa_phase("spotlight.initial.volume_identity", "end");
    objc2::exception::catch(std::panic::AssertUnwindSafe(|| {
        autoreleasepool(|_| {
            super::trace_native_qa_phase("spotlight.initial.query_create", "begin");
            let query = new_scoped_query(source_root)?;
            super::trace_native_qa_phase("spotlight.initial.query_create", "end");
            super::trace_native_qa_phase("spotlight.initial.start_query", "begin");
            if !query.startQuery() {
                super::trace_native_qa_phase("spotlight.initial.start_query", "unavailable");
                return Err("macos_spotlight_query_unavailable".to_string());
            }
            super::trace_native_qa_phase("spotlight.initial.start_query", "end");
            let run_loop = NSRunLoop::currentRunLoop();
            let gather_started = Instant::now();
            let mut next_heartbeat = gather_started + Duration::from_secs(5);
            super::trace_native_qa_phase("spotlight.initial.gather", "begin");
            loop {
                let gathering = query.isGathering();
                if !gathering {
                    break;
                }
                if cancel.load(Ordering::Acquire) {
                    super::trace_native_qa_phase("spotlight.initial.stop_query", "cancel");
                    query.stopQuery();
                    return Err("macos_spotlight_query_paused".to_string());
                }
                if Instant::now() >= next_heartbeat {
                    super::trace_native_qa_phase("spotlight.initial.gather", "heartbeat");
                    next_heartbeat = Instant::now() + Duration::from_secs(5);
                }
                let deadline = NSDate::dateWithTimeIntervalSinceNow(0.2);
                run_loop.runUntilDate(&deadline);
            }
            #[cfg(feature = "native-qa")]
            let gather_us = gather_started.elapsed().as_micros();
            super::trace_native_qa_phase("spotlight.initial.gather", "end");
            let mut entries = Vec::with_capacity(512);
            let mut summary = SpotlightCollectionSummary::default();
            if !super::volumes::source_id_matches(volume_id, source_root) {
                query.stopQuery();
                return Err("macos_volume_identity_changed".to_string());
            }
            super::trace_native_qa_phase("spotlight.initial.result_iteration", "begin");
            #[cfg(feature = "native-qa")]
            let result_iteration_started = Instant::now();
            #[cfg(feature = "native-qa")]
            let mut sink_write_us = 0u128;
            let mut metadata_context = SpotlightMetadataContext::new(source_root);
            for index in 0..query.resultCount() {
                if cancel.load(Ordering::Acquire) {
                    query.stopQuery();
                    return Err("macos_spotlight_query_paused".to_string());
                }
                let object = query.resultAtIndex(index);
                let Some(path) = path_from_object(&object) else {
                    summary.skipped += 1;
                    continue;
                };
                if !path_in_source(source_root, Path::new(&path)) {
                    continue;
                }
                let Some(entry) = metadata_item_to_entry(
                    volume_id,
                    source_root,
                    &object,
                    &path,
                    &mut metadata_context,
                ) else {
                    summary.skipped += 1;
                    continue;
                };
                summary.processed += 1;
                if has_path_identity(&entry) {
                    summary.path_fallbacks += 1;
                }
                entries.push(entry);
                if entries.len() >= 512 {
                    #[cfg(feature = "native-qa")]
                    let sink_started = Instant::now();
                    let result = on_batch(&entries);
                    #[cfg(feature = "native-qa")]
                    {
                        sink_write_us += sink_started.elapsed().as_micros();
                    }
                    if let Err(error) = result {
                        query.stopQuery();
                        return Err(format!("callback:{error}"));
                    }
                    entries.clear();
                    metadata_context.clear_parent_batch();
                }
            }
            if !entries.is_empty() {
                #[cfg(feature = "native-qa")]
                let sink_started = Instant::now();
                let result = on_batch(&entries);
                #[cfg(feature = "native-qa")]
                {
                    sink_write_us += sink_started.elapsed().as_micros();
                }
                if let Err(error) = result {
                    query.stopQuery();
                    return Err(format!("callback:{error}"));
                }
            }
            if !super::volumes::source_id_matches(volume_id, source_root) {
                query.stopQuery();
                return Err("macos_volume_identity_changed".to_string());
            }
            #[cfg(feature = "native-qa")]
            let result_iteration_us = result_iteration_started.elapsed().as_micros();
            #[cfg(feature = "native-qa")]
            crate::global_index::qa_trace::record(&format!(
                "spotlight_initial_collection processed={} path_fallbacks={} skipped={} gather_us={} result_iteration_us={} conversion_and_filter_us={} sink_write_us={}",
                summary.processed,
                summary.path_fallbacks,
                summary.skipped,
                gather_us,
                result_iteration_us,
                result_iteration_us.saturating_sub(sink_write_us),
                sink_write_us
            ));
            super::trace_native_qa_phase("spotlight.initial.result_iteration", "end");
            super::trace_native_qa_phase("spotlight.initial.stop_query", "begin");
            query.stopQuery();
            super::trace_native_qa_phase("spotlight.initial.stop_query", "end");
            summary.full_disk_access_required =
                source_root == Path::new("/") && full_disk_access_required();
            summary.external_volume_not_indexed =
                source_root != Path::new("/") && summary.processed == 0;
            Ok(summary)
        })
    }))
    .map_err(|exception| format!("macos_spotlight_native_exception:{exception:?}"))?
}

pub fn spawn_update_watcher(
    volume_id: String,
    source_root: PathBuf,
    pending: Arc<Mutex<PendingUpdates>>,
    known_entries: Arc<Mutex<KnownEntries>>,
    stopped: Arc<AtomicBool>,
    wake: Arc<GlobalIndexWakeSlot>,
) -> Result<SpotlightWatcherHandle, String> {
    let stop_signal = Arc::new(NativeRunLoopStopSignal::default());
    let stop_signal_for_thread = stop_signal.clone();
    let (ready, starting) = std::sync::mpsc::sync_channel(1);
    let stopped_for_handle = stopped.clone();
    let thread = thread::Builder::new()
        .name("fylura-macos-spotlight".to_string())
        .spawn(move || {
            let result = objc2::exception::catch(std::panic::AssertUnwindSafe(|| {
                autoreleasepool(|_| {
                    run_update_watcher(
                        &volume_id,
                        &source_root,
                        &pending,
                        &known_entries,
                        &stopped,
                        &wake,
                        (&stop_signal_for_thread, &ready),
                    )
                })
            }));
            stop_signal_for_thread.clear();
            if let Err(exception) = result {
                super::record_async_watcher_error(
                    &pending,
                    &wake,
                    format!("macos_spotlight_realtime_exception:{exception:?}"),
                );
            }
        })
        .map_err(|error| format!("macos_spotlight_thread_start_failed: {error}"))?;
    Ok(SpotlightWatcherHandle {
        starting: Some(starting),
        stopped: stopped_for_handle,
        stop_signal,
        thread: Some(thread),
    })
}

fn run_update_watcher(
    volume_id: &str,
    source_root: &Path,
    pending: &Arc<Mutex<PendingUpdates>>,
    known_entries: &Arc<Mutex<KnownEntries>>,
    stopped: &AtomicBool,
    wake: &Arc<GlobalIndexWakeSlot>,
    (stop_signal, ready): (&NativeRunLoopStopSignal, &std::sync::mpsc::SyncSender<()>),
) {
    super::trace_native_qa_phase("spotlight.realtime.query_create", "begin");
    let query = match new_scoped_query(source_root) {
        Ok(query) => query,
        Err(error) => {
            super::record_async_watcher_error(pending, wake, error);
            return;
        }
    };
    super::trace_native_qa_phase("spotlight.realtime.query_create", "end");
    let center = NSNotificationCenter::defaultCenter();
    let pending_for_block = pending.clone();
    let known_entries_for_block = known_entries.clone();
    let volume_id_for_block = volume_id.to_string();
    let source_root_for_block = source_root.to_path_buf();
    let wake_for_block = wake.clone();
    let update_block = RcBlock::new(move |notification: NonNull<NSNotification>| {
        let notification = unsafe { notification.as_ref() };
        if !super::volumes::source_id_matches(&volume_id_for_block, &source_root_for_block) {
            if let Ok(mut pending) = pending_for_block.lock() {
                pending.append_incremental(Vec::new(), Vec::new(), true);
            }
            wake_for_block.notify(GlobalIndexWakeReason::ProviderChange);
            return;
        }
        let Some(user_info) = notification.userInfo() else {
            return;
        };
        let typed_info = unsafe { user_info.cast_unchecked() };
        let mut entries = Vec::new();
        let mut stale_entry_ids = Vec::new();
        let mut full_reconcile = false;
        let mut remaining = MAX_PENDING_SPOTLIGHT_ENTRIES;
        let mut metadata_context = SpotlightMetadataContext::new(&source_root_for_block);
        collect_update_items(
            typed_info,
            unsafe { NSMetadataQueryUpdateAddedItemsKey },
            &volume_id_for_block,
            &source_root_for_block,
            &known_entries_for_block,
            &mut metadata_context,
            &mut entries,
            &mut stale_entry_ids,
            &mut full_reconcile,
            &mut remaining,
            false,
        );
        collect_update_items(
            typed_info,
            unsafe { NSMetadataQueryUpdateChangedItemsKey },
            &volume_id_for_block,
            &source_root_for_block,
            &known_entries_for_block,
            &mut metadata_context,
            &mut entries,
            &mut stale_entry_ids,
            &mut full_reconcile,
            &mut remaining,
            false,
        );
        collect_update_items(
            typed_info,
            unsafe { NSMetadataQueryUpdateRemovedItemsKey },
            &volume_id_for_block,
            &source_root_for_block,
            &known_entries_for_block,
            &mut metadata_context,
            &mut entries,
            &mut stale_entry_ids,
            &mut full_reconcile,
            &mut remaining,
            true,
        );
        if entries.is_empty() && stale_entry_ids.is_empty() && !full_reconcile {
            return;
        }
        if let Ok(mut pending) = pending_for_block.lock() {
            pending.append_incremental(entries, stale_entry_ids, full_reconcile);
            wake_for_block.notify(GlobalIndexWakeReason::ProviderChange);
        }
    });
    let query_object: &AnyObject = query.as_ref();
    let observer = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(objc2_foundation::NSMetadataQueryDidUpdateNotification),
            Some(query_object),
            None,
            &update_block,
        )
    };
    super::trace_native_qa_phase("spotlight.realtime.start_query", "begin");
    if !query.startQuery() {
        super::trace_native_qa_phase("spotlight.realtime.start_query", "unavailable");
        record_realtime_start_failure(pending, wake);
        let protocol_object: &ProtocolObject<dyn NSObjectProtocol> = observer.as_ref();
        let observer_object: &AnyObject = protocol_object.as_ref();
        unsafe { center.removeObserver(observer_object) };
        return;
    }
    super::trace_native_qa_phase("spotlight.realtime.start_query", "end");
    let lifecycle = match LifecycleRunLoop::new() {
        Ok(lifecycle) => lifecycle,
        Err(error) => {
            super::record_async_watcher_error(pending, wake, error);
            query.stopQuery();
            let protocol_object: &ProtocolObject<dyn NSObjectProtocol> = observer.as_ref();
            let observer_object: &AnyObject = protocol_object.as_ref();
            unsafe { center.removeObserver(observer_object) };
            return;
        }
    };
    stop_signal.install(lifecycle.stop_action());
    if !stopped.load(Ordering::Acquire) && ready.send(()).is_ok() {
        super::trace_native_qa_phase("spotlight.realtime.run_loop", "begin");
        lifecycle.run();
        if !stopped.load(Ordering::Acquire) {
            super::record_async_watcher_error(pending, wake, "macos_spotlight_run_loop_exited");
        }
        super::trace_native_qa_phase("spotlight.realtime.run_loop", "end");
    }
    stop_signal.clear();
    super::trace_native_qa_phase("spotlight.realtime.stop_query", "begin");
    query.stopQuery();
    super::trace_native_qa_phase("spotlight.realtime.stop_query", "end");
    let protocol_object: &ProtocolObject<dyn NSObjectProtocol> = observer.as_ref();
    let observer_object: &AnyObject = protocol_object.as_ref();
    unsafe { center.removeObserver(observer_object) };
}

fn record_realtime_start_failure(pending: &Mutex<PendingUpdates>, wake: &GlobalIndexWakeSlot) {
    super::record_async_watcher_error(
        pending,
        wake,
        "macos_spotlight_realtime_updates_unavailable",
    );
}

fn new_scoped_query(source_root: &Path) -> Result<Retained<NSMetadataQuery>, String> {
    let query = NSMetadataQuery::new();
    // Metadata query strings use Spotlight's own comparison grammar. NSPredicate
    // format strings are a different grammar and can produce a failed query.
    let predicate = NSPredicate::predicateFromMetadataQueryString(&NSString::from_str(
        "kMDItemFSName == \"*\"",
    ))
    .ok_or_else(|| "macos_spotlight_query_predicate_invalid".to_string())?;
    query.setPredicate(Some(&predicate));
    let root = NSURL::fileURLWithPath(&NSString::from_str(&source_root.to_string_lossy()));
    let scope: &AnyObject = root.as_ref();
    let scopes: Retained<NSArray<AnyObject>> = NSArray::from_slice(&[scope]);
    unsafe { query.setSearchScopes(&scopes) };
    Ok(query)
}

#[cfg(test)]
mod scoped_query_tests {
    use super::new_scoped_query;
    use std::path::Path;

    #[test]
    fn scoped_query_constructs_a_spotlight_metadata_predicate() {
        objc2::rc::autoreleasepool(|_| {
            new_scoped_query(Path::new("/Volumes/Fylura-Spotlight-Test"))
                .expect("construct scoped Spotlight query");
        });
    }
}

fn full_disk_access_required() -> bool {
    let Some(home) = crate::platform::macos::file_provider::native_home_directory() else {
        return false;
    };
    [
        home.join("Library/Mail"),
        home.join("Library/Messages"),
        home.join("Library/Safari"),
        home.join("Library/Calendars"),
    ]
    .iter()
    .any(|path| match fs::symlink_metadata(path) {
        Err(error) => error.kind() == std::io::ErrorKind::PermissionDenied,
        Ok(metadata) if metadata.is_dir() => match fs::read_dir(path) {
            Err(error) => error.kind() == std::io::ErrorKind::PermissionDenied,
            Ok(_) => false,
        },
        Ok(_) => false,
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "native metadata notifications keep callback state explicit for validation"
)]
fn collect_update_items(
    user_info: &objc2_foundation::NSDictionary<NSString, AnyObject>,
    key: &NSString,
    volume_id: &str,
    source_root: &Path,
    known_entries: &Arc<Mutex<KnownEntries>>,
    metadata_context: &mut SpotlightMetadataContext,
    entries: &mut Vec<GlobalEntryInput>,
    stale_entry_ids: &mut Vec<String>,
    full_reconcile: &mut bool,
    remaining: &mut usize,
    removed: bool,
) {
    if *full_reconcile {
        return;
    }
    let Some(value) = user_info.objectForKey(key) else {
        return;
    };
    let Ok(items) = value.downcast::<NSArray>() else {
        *full_reconcile = true;
        return;
    };
    let count = items.count();
    if !reserve_callback_items(remaining, count) {
        *full_reconcile = true;
        return;
    }
    for index in 0..count {
        if *full_reconcile {
            return;
        }
        let object = items.objectAtIndex(index);
        let path = path_from_object(&object);
        let normalized_path = path.as_deref().map(normalize_path);
        if normalized_path
            .as_deref()
            .is_some_and(|p| !path_in_source(source_root, Path::new(p)))
        {
            continue;
        }
        if removed {
            // Missing or reused paths cannot authorize retiring the current
            // object based on metadata from a delayed removal notification.
            if let Some(entry_id) = normalized_path.as_deref().and_then(|path| {
                if !matches!(fs::symlink_metadata(path), Err(error) if error.kind()==std::io::ErrorKind::NotFound) {
                    return None;
                }
                known_entries
                    .lock()
                    .ok()
                    .and_then(|known| known.current_entry_id_for_path(path))
            }) {
                stale_entry_ids.push(entry_id);
                continue;
            }
            *full_reconcile = true;
            return;
        }
        if let Some(entry) = object.downcast_ref::<NSMetadataItem>() {
            let Some(path) = path.as_deref() else {
                *full_reconcile = true;
                continue;
            };
            match metadata_item_to_entry(
                volume_id,
                source_root,
                entry.as_ref(),
                path,
                metadata_context,
            ) {
                Some(input) => {
                    match classify_spotlight_update(removed, has_path_identity(&input)) {
                        SpotlightUpdateAction::Upsert => {
                            let previous = known_entries
                                .lock()
                                .ok()
                                .and_then(|known| known.current_entry_id_for_path(&input.path));
                            // Transitioning between one and many links can change the
                            // row keys of *other* names. Re-observe those names too.
                            if previous.as_ref().is_some_and(|id| *id != input.entry_id())
                                || (previous.is_none()
                                    && input.file_attributes & MACOS_FILE_ATTRIBUTE_HARD_LINK != 0)
                            {
                                *full_reconcile = true;
                            } else {
                                entries.push(input);
                            }
                        }
                        SpotlightUpdateAction::Stale => stale_entry_ids.push(input.entry_id()),
                        SpotlightUpdateAction::Reconcile => *full_reconcile = true,
                    }
                }
                None => *full_reconcile = true,
            }
            continue;
        }
        *full_reconcile = true;
    }
}

fn metadata_item_to_entry(
    volume_id: &str,
    source_root: &Path,
    object: &AnyObject,
    path: &str,
    metadata_context: &mut SpotlightMetadataContext,
) -> Option<GlobalEntryInput> {
    let item = object.downcast_ref::<NSMetadataItem>()?;
    if path.trim().is_empty() {
        return None;
    }
    let path = path.to_string();
    let path_buf = PathBuf::from(&path);
    if !path_in_source(source_root, &path_buf) {
        return None;
    }
    let metadata = std::fs::symlink_metadata(&path_buf).ok();
    // A path scope may contain a nested mount. Admit metadata only from the
    // explicitly enabled physical volume; missing identity remains partial.
    if let (Some(candidate), Some(root_device)) = (&metadata, metadata_context.physical_root_device)
    {
        if candidate.dev() != root_device {
            return None;
        }
    }
    let is_directory = metadata.as_ref().is_some_and(std::fs::Metadata::is_dir);
    let semantics = if let Some(metadata) = &metadata {
        let cached_volume = (metadata_context.physical_root_volume.is_local == Some(true))
            .then_some(&metadata_context.physical_root_volume);
        crate::platform::macos::file_semantics::inspect_with_metadata_and_volume(
            &path_buf,
            metadata,
            cached_volume,
        )
    } else {
        crate::platform::macos::file_semantics::inspect(&path_buf)
    };
    let mut file_attributes = 0;
    if metadata
        .as_ref()
        .is_some_and(|m| m.is_file() && m.nlink() > 1)
    {
        file_attributes |= MACOS_FILE_ATTRIBUTE_HARD_LINK;
    }
    if semantics.is_package {
        file_attributes |= MACOS_FILE_ATTRIBUTE_PACKAGE;
    }
    match semantics.backing_kind {
        crate::platform::macos::MacCloudBacking::ICloud => {
            file_attributes |= MACOS_FILE_ATTRIBUTE_ICLOUD;
        }
        crate::platform::macos::MacCloudBacking::FileProvider => {
            file_attributes |= MACOS_FILE_ATTRIBUTE_FILE_PROVIDER;
        }
        crate::platform::macos::MacCloudBacking::Local
        | crate::platform::macos::MacCloudBacking::Unknown => {}
    }
    if !semantics.content_availability.is_local()
        && !matches!(
            semantics.content_availability,
            crate::platform::macos::MacContentAvailability::Unknown
        )
    {
        file_attributes |= MACOS_FILE_ATTRIBUTE_CLOUD_NOT_LOCAL;
    }
    match semantics.content_availability {
        crate::platform::macos::MacContentAvailability::Downloading => {
            file_attributes |= MACOS_FILE_ATTRIBUTE_CONTENT_DOWNLOADING;
        }
        crate::platform::macos::MacContentAvailability::Unknown
        | crate::platform::macos::MacContentAvailability::MetadataOnly => {
            file_attributes |= MACOS_FILE_ATTRIBUTE_CONTENT_UNKNOWN;
        }
        crate::platform::macos::MacContentAvailability::BoundaryReadable => {
            file_attributes |= MACOS_FILE_ATTRIBUTE_CONTENT_UNKNOWN;
        }
        crate::platform::macos::MacContentAvailability::Local
        | crate::platform::macos::MacContentAvailability::NotLocal => {}
    }
    let name = metadata_string(item, unsafe { NSMetadataItemFSNameKey })
        .or_else(|| {
            path_buf
                .file_name()
                .map(|value| value.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| path.clone());
    let extension = path_buf
        .extension()
        .map(|value| value.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let size = metadata_number(item, unsafe { NSMetadataItemFSSizeKey })
        .or_else(|| metadata.as_ref().map(|value| value.len() as i64))
        .unwrap_or_default();
    let platform_file_id = mac_file_identity(&path_buf, metadata.as_ref());
    let parent_platform_file_id = path_buf
        .parent()
        .map(|parent| metadata_context.parent_identity(parent))
        .unwrap_or_default();
    Some(GlobalEntryInput {
        volume_id: volume_id.to_string(),
        platform_file_id,
        parent_platform_file_id,
        name,
        path,
        extension,
        is_directory,
        size: if is_directory { 0 } else { size },
        created_at_fs: metadata_date(item, unsafe { NSMetadataItemFSCreationDateKey }),
        modified_at_fs: metadata_date(item, unsafe { NSMetadataItemFSContentChangeDateKey }),
        file_attributes,
        is_hidden: path_buf
            .file_name()
            .is_some_and(|value| value.to_string_lossy().starts_with('.')),
        is_system: false,
        source_provider: PROVIDER_MACOS_SPOTLIGHT.to_string(),
        last_seen_at: crate::global_index::models::unix_now(),
    })
}

fn mac_file_identity(path: &Path, metadata: Option<&std::fs::Metadata>) -> String {
    metadata
        .map(|metadata| format!("mac:dev:{:x}:ino:{:x}", metadata.dev(), metadata.ino()))
        .unwrap_or_else(|| format!("path:{}", normalize_path(&path.to_string_lossy())))
}

fn has_path_identity(entry: &GlobalEntryInput) -> bool {
    entry.platform_file_id.starts_with("path:")
        || entry.parent_platform_file_id.starts_with("path:")
}

fn metadata_string(item: &NSMetadataItem, key: &NSString) -> Option<String> {
    item.valueForAttribute(key)
        .and_then(|value| value.downcast::<NSString>().ok())
        .map(|value| value.to_string())
}

fn metadata_url_path(item: &NSMetadataItem, key: &NSString) -> Option<String> {
    item.valueForAttribute(key)
        .and_then(|value| value.downcast::<NSURL>().ok())
        .and_then(|value| value.path())
        .map(|value| value.to_string())
}

fn metadata_number(item: &NSMetadataItem, key: &NSString) -> Option<i64> {
    item.valueForAttribute(key)
        .and_then(|value| value.downcast::<NSNumber>().ok())
        .map(|value| value.as_i64())
}

fn metadata_date(item: &NSMetadataItem, key: &NSString) -> Option<i64> {
    item.valueForAttribute(key)
        .and_then(|value| value.downcast::<NSDate>().ok())
        .map(|value| value.timeIntervalSince1970().max(0.0) as i64)
}

fn path_from_object(object: &AnyObject) -> Option<String> {
    if let Some(value) = object.downcast_ref::<NSString>() {
        return Some(value.to_string());
    }
    if let Some(value) = object.downcast_ref::<NSURL>() {
        return value.path().map(|path| path.to_string());
    }
    if let Some(value) = object.downcast_ref::<NSMetadataItem>() {
        return metadata_string(value, unsafe { NSMetadataItemPathKey })
            .or_else(|| metadata_url_path(value, unsafe { NSMetadataItemURLKey }));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::super::super::models::normalize_path;
    use super::{
        classify_spotlight_update, mac_file_identity, record_realtime_start_failure,
        stream_local_computer_entries, SpotlightUpdateAction,
    };
    use std::path::Path;
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, Mutex};

    #[test]
    fn macos_paths_use_platform_normalization() {
        assert_eq!(normalize_path("/Users/test/"), "/Users/test");
    }

    #[test]
    fn macos_identity_prefers_device_and_inode_when_metadata_exists() {
        let path = Path::new(file!());
        let metadata = std::fs::symlink_metadata(path).expect("test source metadata");
        assert!(mac_file_identity(path, Some(&metadata)).starts_with("mac:dev:"));
    }

    #[test]
    fn macos_spotlight_notifications_map_add_update_delete_and_fallbacks() {
        assert_eq!(
            classify_spotlight_update(false, false),
            SpotlightUpdateAction::Upsert
        );
        assert_eq!(
            classify_spotlight_update(true, false),
            SpotlightUpdateAction::Stale
        );
        assert_eq!(
            classify_spotlight_update(false, true),
            SpotlightUpdateAction::Reconcile
        );
        assert_eq!(
            classify_spotlight_update(true, true),
            SpotlightUpdateAction::Reconcile
        );
    }

    #[test]
    fn realtime_start_failure_uses_shared_error_and_wake_invariant() {
        let pending = Arc::new(Mutex::new(super::super::PendingUpdates::default()));
        let wake = Arc::new(crate::global_index::wake::GlobalIndexWakeSlot::default());

        record_realtime_start_failure(&pending, &wake);

        assert_eq!(wake.snapshot().notifications, 1);
        assert_eq!(
            pending
                .lock()
                .expect("pending updates")
                .last_error
                .as_deref(),
            Some("macos_spotlight_realtime_updates_unavailable")
        );
    }

    #[test]
    fn macos_spotlight_cancellation_is_observed_before_batching() {
        let cancel = AtomicBool::new(true);
        let mut batches = 0;
        let result = stream_local_computer_entries("test", &cancel, |_| {
            batches += 1;
            Ok(())
        });
        match result {
            Err(error) => assert!(
                error == "macos_spotlight_query_paused"
                    || error == "macos_spotlight_query_unavailable",
                "unexpected cancellation result: {error}"
            ),
            Ok(summary) => assert_eq!(summary.processed, 0),
        }
        assert_eq!(batches, 0);
    }

    #[test]
    #[ignore = "requires a live macOS Spotlight database"]
    fn macos_spotlight_live_initial_collection_is_batched() {
        let cancel = AtomicBool::new(false);
        let mut batches = Vec::new();
        let summary = stream_local_computer_entries("test", &cancel, |batch| {
            assert!(!batch.is_empty());
            assert!(batch.len() <= 512);
            batches.push(batch.len());
            Ok(())
        })
        .expect("Spotlight initial collection");
        assert_eq!(summary.processed, batches.iter().sum::<usize>());
        assert!(summary.processed > 0, "Spotlight returned no local results");
    }
}
