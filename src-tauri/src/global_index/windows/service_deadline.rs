//! Deadlines for a synchronous named-pipe operation, never the whole scan.
//! The watchdog holds the registry lock while requesting cancellation. The
//! caller must disarm under that same lock before it can run unrelated I/O.
use super::IndexServiceCallError;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError},
    System::{
        Threading::{GetCurrentThreadId, OpenThread, THREAD_TERMINATE},
        IO::CancelSynchronousIo,
    },
};

const FRAME_TIMEOUT: Duration = Duration::from_secs(120);
const FLUSH_TIMEOUT: Duration = Duration::from_secs(5);
const CANCEL_RETRY: Duration = Duration::from_millis(250);

struct PendingIo {
    deadline: Option<Instant>,
    stop: Option<Arc<AtomicBool>>,
}

impl PendingIo {
    fn stopped(&self) -> bool {
        self.stop
            .as_ref()
            .is_some_and(|stop| stop.load(Ordering::Acquire))
    }
}

static WATCHDOG: OnceLock<Option<Arc<Watchdog>>> = OnceLock::new();

// Pair the stop notification with registration and the watchdog's wait.
// Only service-side transport calls register a stop token. An idle accept
// has no periodic timeout, and no synthetic client is needed to wake it.
pub(crate) fn notify_stop() {
    if let Some(Some(watchdog)) = WATCHDOG.get() {
        let _pending = watchdog.pending.lock().unwrap_or_else(|e| e.into_inner());
        watchdog.wake.notify_one();
    }
}

#[derive(Default)]
struct Watchdog {
    pending: Mutex<HashMap<u32, PendingIo>>,
    wake: Condvar,
}

fn request_cancellation(thread_id: u32) {
    // SAFETY: The id was registered by this process's current thread. The
    // caller cannot disarm, leave the syscall wrapper or exit while the lock
    // is held. Only CancelSynchronousIo uses the briefly opened handle.
    unsafe {
        let handle = OpenThread(THREAD_TERMINATE, 0, thread_id);
        if !handle.is_null() {
            CancelSynchronousIo(handle);
            CloseHandle(handle);
        }
    }
}

fn sweep(
    pending: &HashMap<u32, PendingIo>,
    now: Instant,
    cancel: impl Fn(u32),
) -> Option<Duration> {
    pending
        .iter()
        .filter_map(|(&thread, op)| {
            if op.stopped() || op.deadline.is_some_and(|deadline| deadline <= now) {
                cancel(thread);
                Some(CANCEL_RETRY)
            } else {
                op.deadline.map(|deadline| deadline - now)
            }
        })
        .min()
}

impl Watchdog {
    fn run(&self) {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            pending = match sweep(&pending, Instant::now(), request_cancellation) {
                Some(wait) => {
                    self.wake
                        .wait_timeout(pending, wait)
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                }
                None => self.wake.wait(pending).unwrap_or_else(|e| e.into_inner()),
            };
        }
    }

    fn shared() -> Result<&'static Self, IndexServiceCallError> {
        WATCHDOG
            .get_or_init(|| {
                let shared = Arc::new(Watchdog::default());
                let worker = Arc::clone(&shared);
                std::thread::Builder::new()
                    .name("index-pipe-deadline".into())
                    .spawn(move || worker.run())
                    .ok()?;
                Some(shared)
            })
            .as_deref()
            .ok_or_else(|| {
                IndexServiceCallError::UnknownOutcome("index_service_deadline_unavailable".into())
            })
    }
}

struct Registration<'a> {
    watchdog: &'a Watchdog,
    thread_id: u32,
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        self.watchdog
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.thread_id);
    }
}

pub(super) fn frame_deadline() -> Instant {
    Instant::now() + FRAME_TIMEOUT
}

pub(super) fn flush_deadline() -> Instant {
    Instant::now() + FLUSH_TIMEOUT
}

/// Only the synchronous Win32 call may run inside this closure. Read its
/// error immediately, before taking the mutex again can change LastError.
pub(super) fn invoke(
    deadline: Option<Instant>,
    stop: Option<&Arc<AtomicBool>>,
    io: impl FnOnce() -> i32,
) -> Result<(i32, u32), IndexServiceCallError> {
    let watchdog = Watchdog::shared()?;
    let thread_id = unsafe { GetCurrentThreadId() };
    {
        let mut pending = watchdog.pending.lock().unwrap_or_else(|e| e.into_inner());
        let op = PendingIo {
            deadline,
            stop: stop.cloned(),
        };
        if op.stopped() {
            return Err(IndexServiceCallError::UnknownOutcome(
                "index_service_stopping".into(),
            ));
        }
        if deadline.is_some_and(|d| d <= Instant::now()) {
            return Err(IndexServiceCallError::UnknownOutcome(
                "index_service_io_timeout".into(),
            ));
        }
        let wake = deadline.is_some_and(|d| {
            pending
                .values()
                .all(|other| other.deadline.is_none_or(|next| d < next))
        });
        pending.insert(thread_id, op);
        if wake {
            watchdog.wake.notify_one();
        }
    }
    let registered = Registration {
        watchdog,
        thread_id,
    };
    let ok = io();
    let error = if ok == 0 {
        unsafe { GetLastError() }
    } else {
        0
    };
    drop(registered);
    if ok == 0 && deadline.is_some_and(|d| Instant::now() >= d) {
        return Err(IndexServiceCallError::UnknownOutcome(
            "index_service_io_timeout".into(),
        ));
    }
    Ok((ok, error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn stop_reaches_idle_accept_and_busy_service_io_only_for_this_host() {
        let owner = Arc::new(AtomicBool::new(false));
        let other = Arc::new(AtomicBool::new(false));
        let now = Instant::now();
        let mut pending = HashMap::new();
        pending.insert(
            1,
            PendingIo {
                deadline: None,
                stop: Some(owner.clone()),
            },
        );
        assert_eq!(
            sweep(&pending, now, |_| panic!("idle accept timed out")),
            None
        );
        for (id, stop) in [(2, Some(owner.clone())), (3, Some(other)), (4, None)] {
            pending.insert(
                id,
                PendingIo {
                    deadline: Some(now + FRAME_TIMEOUT),
                    stop,
                },
            );
        }
        owner.store(true, Ordering::Release);
        let ids = RefCell::new(Vec::new());
        assert_eq!(
            sweep(&pending, now, |id| ids.borrow_mut().push(id)),
            Some(CANCEL_RETRY)
        );
        ids.borrow_mut().sort_unstable();
        assert_eq!(*ids.borrow(), vec![1, 2]);
        assert!(invoke(None, Some(&owner), || panic!("stopped I/O admitted")).is_err());
    }

    #[test]
    fn stalled_io_is_cancelled_without_targeting_later_io_or_other_clients() {
        let watchdog = Watchdog::default();
        let now = Instant::now();
        let later = now + FRAME_TIMEOUT;
        let cancelled = RefCell::new(Vec::new());
        let cancel = |id| cancelled.borrow_mut().push(id);
        let registration = Registration {
            watchdog: &watchdog,
            thread_id: 10,
        };
        {
            let mut pending = watchdog.pending.lock().unwrap();
            pending.insert(
                10,
                PendingIo {
                    deadline: Some(now),
                    stop: None,
                },
            );
            pending.insert(
                20,
                PendingIo {
                    deadline: Some(later),
                    stop: None,
                },
            );
            assert_eq!(sweep(&pending, now, cancel), Some(CANCEL_RETRY));
        }
        drop(registration);
        let mut pending = watchdog.pending.lock().unwrap();
        pending.insert(
            10,
            PendingIo {
                deadline: Some(later),
                stop: None,
            },
        );
        assert_eq!(sweep(&pending, now, cancel), Some(FRAME_TIMEOUT));
        assert_eq!(*cancelled.borrow(), vec![10]);
        pending.clear();
        assert_eq!(sweep(&pending, later, cancel), None);
    }
}
