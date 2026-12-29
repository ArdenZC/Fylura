//! Deadlines for a synchronous named-pipe operation, never the whole scan.
//! The watchdog holds the registry lock while requesting cancellation. The
//! caller must disarm under that same lock before it can run unrelated I/O.
use super::IndexServiceCallError;
use std::{
    collections::HashMap,
    sync::{Arc, Condvar, Mutex, OnceLock},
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

#[derive(Default)]
struct Watchdog {
    pending: Mutex<HashMap<u32, Instant>>,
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

fn sweep(pending: &HashMap<u32, Instant>, now: Instant, cancel: impl Fn(u32)) -> Option<Duration> {
    pending
        .iter()
        .map(|(&thread, &deadline)| {
            if deadline <= now {
                cancel(thread);
                CANCEL_RETRY
            } else {
                deadline - now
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
        static WATCHDOG: OnceLock<Option<Arc<Watchdog>>> = OnceLock::new();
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
    deadline: Instant,
    io: impl FnOnce() -> i32,
) -> Result<(i32, u32), IndexServiceCallError> {
    let watchdog = Watchdog::shared()?;
    let thread_id = unsafe { GetCurrentThreadId() };
    {
        let mut pending = watchdog.pending.lock().unwrap_or_else(|e| e.into_inner());
        if deadline <= Instant::now() {
            return Err(IndexServiceCallError::UnknownOutcome(
                "index_service_io_timeout".into(),
            ));
        }
        let wake = pending.values().all(|&other| deadline < other);
        pending.insert(thread_id, deadline);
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
    if ok == 0 && Instant::now() >= deadline {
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
            pending.insert(10, now);
            pending.insert(20, later);
            assert_eq!(sweep(&pending, now, cancel), Some(CANCEL_RETRY));
        }
        drop(registration);
        let mut pending = watchdog.pending.lock().unwrap();
        pending.insert(10, later);
        assert_eq!(sweep(&pending, now, cancel), Some(FRAME_TIMEOUT));
        assert_eq!(*cancelled.borrow(), vec![10]);
        pending.clear();
        assert_eq!(sweep(&pending, later, cancel), None);
    }
}
