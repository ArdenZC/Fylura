use super::PendingUpdates;
use crate::global_index::wake::{GlobalIndexWakeReason, GlobalIndexWakeSlot};
use crate::platform::macos::run_loop::{LifecycleRunLoop, NativeRunLoopStopSignal};
use fsevent_sys::core_foundation::{
    kCFAllocatorDefault, kCFRunLoopDefaultMode, kCFStringEncodingUTF8, kCFTypeArrayCallBacks,
    CFArrayAppendValue, CFArrayCreateMutable, CFRelease, CFRunLoopGetCurrent,
    CFStringCreateWithCString,
};
use fsevent_sys::{
    kFSEventStreamCreateFlagFileEvents, kFSEventStreamCreateFlagNoDefer,
    kFSEventStreamCreateFlagUseCFTypes, kFSEventStreamCreateFlagWatchRoot,
    kFSEventStreamEventFlagEventIdsWrapped, kFSEventStreamEventFlagKernelDropped,
    kFSEventStreamEventFlagMount, kFSEventStreamEventFlagMustScanSubDirs,
    kFSEventStreamEventFlagRootChanged, kFSEventStreamEventFlagUnmount,
    kFSEventStreamEventFlagUserDropped, kFSEventStreamEventIdSinceNow, FSEventStreamContext,
    FSEventStreamCreate, FSEventStreamEventFlags, FSEventStreamInvalidate, FSEventStreamRef,
    FSEventStreamRelease, FSEventStreamScheduleWithRunLoop, FSEventStreamStart, FSEventStreamStop,
    FSEventStreamUnscheduleFromRunLoop,
};
use libc::c_void;
use std::ffi::CString;
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread::{self, JoinHandle};

pub struct FseventsHandle {
    stop: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
    stop_signal: Arc<NativeRunLoopStopSignal>,
    thread: Option<JoinHandle<()>>,
    pub(super) starting: Option<std::sync::mpsc::Receiver<()>>,
}

impl FseventsHandle {
    pub(super) fn finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    pub fn stop(&mut self) -> Result<(), String> {
        self.stop.store(true, Ordering::Release);
        self.stopped.store(true, Ordering::Release);
        self.stop_signal.request_stop();
        super::join_watcher(&mut self.thread, "macos_fsevents_watcher")
    }
}

pub fn start_reconcile_watcher(
    root: &Path,
    pending: Arc<Mutex<PendingUpdates>>,
    stopped: Arc<AtomicBool>,
    wake: Arc<GlobalIndexWakeSlot>,
    since_event_id: Option<u64>,
) -> Result<FseventsHandle, String> {
    let root = root
        .to_str()
        .ok_or_else(|| "macos_fsevents_root_not_utf8".to_string())?
        .to_string();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_for_thread = stop.clone();
    let stopped_for_handle = stopped.clone();
    let stop_signal = Arc::new(NativeRunLoopStopSignal::default());
    let stop_signal_for_thread = stop_signal.clone();
    let (ready, starting) = std::sync::mpsc::sync_channel(1);
    let thread = thread::Builder::new()
        .name("fylura-macos-fsevents".to_string())
        .spawn(move || {
            run_fsevents(
                &root,
                pending,
                stopped,
                stop_for_thread,
                (stop_signal_for_thread, ready),
                wake,
                since_event_id,
            )
        })
        .map_err(|error| format!("macos_fsevents_thread_start_failed: {error}"))?;
    Ok(FseventsHandle {
        starting: Some(starting),
        stop,
        stopped: stopped_for_handle,
        stop_signal,
        thread: Some(thread),
    })
}

struct FseventInfo {
    pending: Arc<Mutex<PendingUpdates>>,
    stopped: Arc<AtomicBool>,
    wake: Arc<GlobalIndexWakeSlot>,
}

extern "C" fn fsevent_callback(
    _stream: FSEventStreamRef,
    client_info: *mut c_void,
    num_events: usize,
    _event_paths: *mut c_void,
    event_flags: *const FSEventStreamEventFlags,
    event_ids: *const u64,
) {
    if client_info.is_null() {
        return;
    }
    let info = unsafe { &*(client_info as *const FseventInfo) };
    if info.stopped.load(Ordering::Acquire) || num_events == 0 {
        return;
    }
    let needs_full_reconcile = if event_flags.is_null() {
        true
    } else {
        let flags = unsafe { std::slice::from_raw_parts(event_flags, num_events) };
        flags.iter().copied().any(fsevent_requires_full_reconcile)
    };
    if let Ok(mut pending) = info.pending.lock() {
        // Normal file events are delivered by NSMetadataQueryDidUpdate. Keep
        // FSEvents as the durable gap/overflow signal so a busy directory
        // does not cause a full local-computer Spotlight query every cycle.
        pending.full_reconcile |= needs_full_reconcile;
        if !event_ids.is_null() {
            let ids = unsafe { std::slice::from_raw_parts(event_ids, num_events) };
            pending.last_event_id = ids.iter().copied().max().or(pending.last_event_id);
        }
    }
    if needs_full_reconcile {
        info.wake.notify(GlobalIndexWakeReason::ProviderChange);
    }
}

fn fsevent_requires_full_reconcile(flags: FSEventStreamEventFlags) -> bool {
    flags
        & (kFSEventStreamEventFlagMustScanSubDirs
            | kFSEventStreamEventFlagUserDropped
            | kFSEventStreamEventFlagKernelDropped
            | kFSEventStreamEventFlagEventIdsWrapped
            | kFSEventStreamEventFlagRootChanged
            | kFSEventStreamEventFlagMount
            | kFSEventStreamEventFlagUnmount)
        != 0
}

fn record_startup_failure(
    pending: &Mutex<PendingUpdates>,
    wake: &GlobalIndexWakeSlot,
    error: &'static str,
) {
    super::record_async_watcher_error(pending, wake, error);
}

fn run_fsevents(
    root: &str,
    pending: Arc<Mutex<PendingUpdates>>,
    stopped: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    (stop_signal, ready): (
        Arc<NativeRunLoopStopSignal>,
        std::sync::mpsc::SyncSender<()>,
    ),
    wake: Arc<GlobalIndexWakeSlot>,
    since_event_id: Option<u64>,
) {
    let Ok(path) = CString::new(root) else {
        record_startup_failure(&pending, &wake, "macos_fsevents_root_not_utf8");
        return;
    };
    unsafe {
        let lifecycle = match LifecycleRunLoop::new() {
            Ok(lifecycle) => lifecycle,
            Err(error) => {
                record_startup_failure(&pending, &wake, error);
                return;
            }
        };
        let path_ref =
            CFStringCreateWithCString(kCFAllocatorDefault, path.as_ptr(), kCFStringEncodingUTF8);
        if path_ref.is_null() {
            record_startup_failure(&pending, &wake, "macos_fsevents_stream_unavailable");
            return;
        }
        let paths = CFArrayCreateMutable(kCFAllocatorDefault, 1, &kCFTypeArrayCallBacks);
        if paths.is_null() {
            CFRelease(path_ref);
            record_startup_failure(&pending, &wake, "macos_fsevents_stream_unavailable");
            return;
        }
        CFArrayAppendValue(paths, path_ref);
        CFRelease(path_ref);
        let info = Box::new(FseventInfo {
            pending,
            stopped,
            wake,
        });
        let context = FSEventStreamContext {
            version: 0,
            info: Box::into_raw(info).cast(),
            retain: None,
            release: None,
            copy_description: None,
        };
        let stream = FSEventStreamCreate(
            kCFAllocatorDefault,
            fsevent_callback,
            &context,
            paths,
            since_event_id.unwrap_or(kFSEventStreamEventIdSinceNow),
            0.25,
            kFSEventStreamCreateFlagUseCFTypes
                | kFSEventStreamCreateFlagFileEvents
                | kFSEventStreamCreateFlagNoDefer
                | kFSEventStreamCreateFlagWatchRoot,
        );
        CFRelease(paths);
        if stream.is_null() {
            let info = &*context.info.cast::<FseventInfo>();
            record_startup_failure(
                &info.pending,
                &info.wake,
                "macos_fsevents_stream_unavailable",
            );
            drop(Box::from_raw(context.info.cast::<FseventInfo>()));
            return;
        }
        let run_loop = CFRunLoopGetCurrent();
        FSEventStreamScheduleWithRunLoop(stream, run_loop, kCFRunLoopDefaultMode);
        super::trace_native_qa_phase("fsevents.stream_start", "begin");
        if FSEventStreamStart(stream) == 0 {
            super::trace_native_qa_phase("fsevents.stream_start", "unavailable");
            let info = &*context.info.cast::<FseventInfo>();
            record_startup_failure(
                &info.pending,
                &info.wake,
                "macos_fsevents_stream_start_failed",
            );
            FSEventStreamUnscheduleFromRunLoop(stream, run_loop, kCFRunLoopDefaultMode);
            FSEventStreamInvalidate(stream);
            FSEventStreamRelease(stream);
            drop(Box::from_raw(context.info.cast::<FseventInfo>()));
            return;
        }
        super::trace_native_qa_phase("fsevents.stream_start", "end");
        stop_signal.install(lifecycle.stop_action());
        if !stop.load(Ordering::Acquire) && ready.send(()).is_ok() {
            super::trace_native_qa_phase("fsevents.run_loop", "begin");
            lifecycle.run();
            let info = &*context.info.cast::<FseventInfo>();
            if !stop.load(Ordering::Acquire) && !info.stopped.load(Ordering::Acquire) {
                super::record_async_watcher_error(
                    &info.pending,
                    &info.wake,
                    "macos_fsevents_run_loop_exited",
                );
            }
            super::trace_native_qa_phase("fsevents.run_loop", "end");
        }
        stop_signal.clear();
        super::trace_native_qa_phase("fsevents.stream_stop", "begin");
        FSEventStreamStop(stream);
        FSEventStreamUnscheduleFromRunLoop(stream, run_loop, kCFRunLoopDefaultMode);
        FSEventStreamInvalidate(stream);
        FSEventStreamRelease(stream);
        drop(Box::from_raw(context.info.cast::<FseventInfo>()));
        super::trace_native_qa_phase("fsevents.stream_stop", "end");
    }
}

#[cfg(test)]
mod tests {
    use super::{
        fsevent_callback, fsevent_requires_full_reconcile, record_startup_failure, FseventInfo,
    };
    use crate::global_index::wake::GlobalIndexWakeSlot;
    use fsevent_sys::{
        kFSEventStreamEventFlagEventIdsWrapped, kFSEventStreamEventFlagKernelDropped,
        kFSEventStreamEventFlagMount, kFSEventStreamEventFlagMustScanSubDirs,
        kFSEventStreamEventFlagRootChanged, kFSEventStreamEventFlagUnmount,
        kFSEventStreamEventFlagUserDropped,
    };
    use std::sync::{atomic::AtomicBool, Arc, Mutex};

    #[test]
    fn dropped_history_flags_are_reconcile_signals() {
        let flags = kFSEventStreamEventFlagMustScanSubDirs
            | kFSEventStreamEventFlagUserDropped
            | kFSEventStreamEventFlagKernelDropped
            | kFSEventStreamEventFlagEventIdsWrapped;
        assert!(fsevent_requires_full_reconcile(flags));
    }

    #[test]
    fn root_and_mount_lifecycle_flags_require_reconcile() {
        assert!(fsevent_requires_full_reconcile(
            kFSEventStreamEventFlagRootChanged
        ));
        assert!(fsevent_requires_full_reconcile(
            kFSEventStreamEventFlagMount
        ));
        assert!(fsevent_requires_full_reconcile(
            kFSEventStreamEventFlagUnmount
        ));
    }

    #[test]
    fn normal_file_events_are_left_to_spotlight_incremental_updates() {
        assert!(!fsevent_requires_full_reconcile(0));
    }

    #[test]
    fn fsevents_callback_records_checkpoint_and_reconcile_signal() {
        let pending = Arc::new(Mutex::new(super::super::PendingUpdates::default()));
        let stopped = Arc::new(AtomicBool::new(false));
        let wake = Arc::new(GlobalIndexWakeSlot::default());
        let info = FseventInfo {
            pending: pending.clone(),
            stopped,
            wake: wake.clone(),
        };
        let flags = [kFSEventStreamEventFlagMustScanSubDirs];
        let event_ids = [42_u64];
        fsevent_callback(
            std::ptr::null_mut(),
            (&info as *const FseventInfo).cast_mut().cast(),
            1,
            std::ptr::null_mut(),
            flags.as_ptr(),
            event_ids.as_ptr(),
        );
        let pending = pending.lock().expect("pending updates");
        assert!(pending.full_reconcile);
        assert_eq!(pending.last_event_id, Some(42));
        assert_eq!(wake.snapshot().notifications, 1);
    }

    #[test]
    fn fsevents_callback_keeps_normal_file_event_incremental() {
        let pending = Arc::new(Mutex::new(super::super::PendingUpdates::default()));
        let stopped = Arc::new(AtomicBool::new(false));
        let wake = Arc::new(GlobalIndexWakeSlot::default());
        let info = FseventInfo {
            pending: pending.clone(),
            stopped,
            wake: wake.clone(),
        };
        let flags = [0];
        let event_ids = [7_u64];
        fsevent_callback(
            std::ptr::null_mut(),
            (&info as *const FseventInfo).cast_mut().cast(),
            1,
            std::ptr::null_mut(),
            flags.as_ptr(),
            event_ids.as_ptr(),
        );
        let pending = pending.lock().expect("pending updates");
        assert!(!pending.full_reconcile);
        assert_eq!(pending.last_event_id, Some(7));
        assert_eq!(wake.snapshot().notifications, 0);
    }

    #[test]
    fn fsevents_callback_stops_mutating_after_shutdown() {
        let pending = Arc::new(Mutex::new(super::super::PendingUpdates::default()));
        let stopped = Arc::new(AtomicBool::new(true));
        let wake = Arc::new(GlobalIndexWakeSlot::default());
        let info = FseventInfo {
            pending: pending.clone(),
            stopped,
            wake: wake.clone(),
        };
        let flags = [kFSEventStreamEventFlagMustScanSubDirs];
        let event_ids = [99_u64];
        fsevent_callback(
            std::ptr::null_mut(),
            (&info as *const FseventInfo).cast_mut().cast(),
            1,
            std::ptr::null_mut(),
            flags.as_ptr(),
            event_ids.as_ptr(),
        );
        let pending = pending.lock().expect("pending updates");
        assert!(!pending.full_reconcile);
        assert_eq!(pending.last_event_id, None);
        assert_eq!(wake.snapshot().notifications, 0);
    }

    #[test]
    fn async_initialization_errors_record_and_coalesce_provider_wakes() {
        let pending = Mutex::new(super::super::PendingUpdates::default());
        let wake = GlobalIndexWakeSlot::default();
        let errors = [
            "macos_fsevents_root_not_utf8",
            "macos_fsevents_stream_unavailable",
            "macos_fsevents_stream_unavailable",
            "macos_fsevents_stream_unavailable",
            "macos_fsevents_stream_start_failed",
        ];

        for error in errors {
            record_startup_failure(&pending, &wake, error);
            assert_eq!(
                pending
                    .lock()
                    .expect("pending updates")
                    .last_error
                    .as_deref(),
                Some(error)
            );
        }

        let snapshot = wake.snapshot();
        assert_eq!(snapshot.notifications, errors.len() as u64);
        assert_eq!(snapshot.coalesced, errors.len() as u64 - 1);
    }
}
