use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GlobalIndexWakeReason {
    Startup,
    ProviderChange,
    SourceTopology,
    ExplicitCommand,
    LifecycleResume,
    RecoveryRequired,
    Shutdown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GlobalIndexWaitResult {
    Notified(GlobalIndexWakeReason),
    ChangedSources(HashSet<String>),
    TimedOut,
    Cancelled,
    Shutdown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct GlobalIndexWakeSnapshot {
    pub notifications: u64,
    pub coalesced: u64,
    pub delivered: u64,
    pub waits: u64,
    pub blocked_waits: u64,
}

#[derive(Debug, Default)]
struct WakeState {
    shutdown: bool,
    pending_global: Option<GlobalIndexWakeReason>,
    changed_sources: HashMap<String, SourceWindow>,
    snapshot: GlobalIndexWakeSnapshot,
}

#[derive(Debug)]
struct SourceWindow {
    due: Instant,
    deadline: Instant,
}

const SOURCE_QUIET_PERIOD: Duration = Duration::from_millis(500);
const MAX_SOURCE_DELAY: Duration = Duration::from_millis(1500);
const MAX_CHANGED_SOURCES: usize = 26;

impl WakeState {
    fn merge_source(&mut self, id: &str, now: Instant) -> bool {
        if let Some(window) = self.changed_sources.get_mut(id) {
            window.due = (now + SOURCE_QUIET_PERIOD).min(window.deadline);
        } else {
            if id.is_empty() || id.len() > 128 || self.changed_sources.len() >= MAX_CHANGED_SOURCES
            {
                return false;
            }
            self.changed_sources.insert(
                id.to_owned(),
                SourceWindow {
                    due: now + SOURCE_QUIET_PERIOD,
                    deadline: now + MAX_SOURCE_DELAY,
                },
            );
        }
        true
    }

    fn take_due_sources(&mut self, now: Instant) -> HashSet<String> {
        self.changed_sources
            .extract_if(|_, window| window.due <= now)
            .map(|(id, _)| id)
            .collect()
    }
}

/// One bounded process-local hint that Global Index durable/provider truth may
/// need re-evaluation. It carries no file data and is not a second queue.
#[derive(Debug, Default)]
pub(crate) struct GlobalIndexWakeSlot {
    state: Mutex<WakeState>,
    changed: Condvar,
}

impl GlobalIndexWakeSlot {
    pub(crate) fn notify(&self, reason: GlobalIndexWakeReason) {
        self.publish(reason, None);
    }

    #[cfg(any(windows, test))]
    pub(crate) fn notify_source(&self, source_id: &str) {
        self.publish(GlobalIndexWakeReason::ProviderChange, Some(source_id));
    }

    fn publish(&self, reason: GlobalIndexWakeReason, source_id: Option<&str>) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if state.shutdown {
            return;
        }
        state.snapshot.notifications = state.snapshot.notifications.saturating_add(1);
        let was_pending = state.pending_global.is_some() || !state.changed_sources.is_empty();
        if was_pending {
            state.snapshot.coalesced = state.snapshot.coalesced.saturating_add(1);
        }
        if let Some(id) = source_id {
            // An immediate command or topology wake always covers a later
            // watcher hint. Never turn a global wake into a scoped one.
            if state.pending_global.is_some() {
                return;
            }
            if state.merge_source(id, Instant::now()) {
                // A later event cannot bring the earliest due time forward.
                if !was_pending {
                    self.changed.notify_one();
                }
                return;
            }
            // Overflow or an invalid hint requires an immediate global pass.
        }
        state.changed_sources.clear();
        state.pending_global = Some(reason);
        self.changed.notify_one();
    }

    pub(crate) fn shutdown(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.shutdown = true;
            self.changed.notify_all();
        }
    }

    pub(crate) fn wait(
        &self,
        cancel: &AtomicBool,
        timeout: Option<Duration>,
    ) -> GlobalIndexWaitResult {
        let deadline = timeout.map(|timeout| Instant::now() + timeout);
        let Ok(mut state) = self.state.lock() else {
            return GlobalIndexWaitResult::Shutdown;
        };
        state.snapshot.waits = state.snapshot.waits.saturating_add(1);
        loop {
            if cancel.load(std::sync::atomic::Ordering::Acquire) {
                return GlobalIndexWaitResult::Cancelled;
            }
            if state.shutdown {
                return GlobalIndexWaitResult::Shutdown;
            }
            if let Some(reason) = state.pending_global.take() {
                state.snapshot.delivered = state.snapshot.delivered.saturating_add(1);
                return GlobalIndexWaitResult::Notified(reason);
            }
            let now = Instant::now();
            let source_due = state
                .changed_sources
                .values()
                .map(|window| window.due)
                .min();
            if source_due.is_some_and(|due| now >= due) {
                state.snapshot.delivered = state.snapshot.delivered.saturating_add(1);
                return GlobalIndexWaitResult::ChangedSources(state.take_due_sources(now));
            }

            if let Some(deadline) = deadline.into_iter().chain(source_due).min() {
                let remaining = deadline.saturating_duration_since(now);
                if remaining.is_zero() {
                    return GlobalIndexWaitResult::TimedOut;
                }
                state.snapshot.blocked_waits = state.snapshot.blocked_waits.saturating_add(1);
                let Ok((next_state, _)) = self.changed.wait_timeout(state, remaining) else {
                    return GlobalIndexWaitResult::Shutdown;
                };
                state = next_state;
            } else {
                state.snapshot.blocked_waits = state.snapshot.blocked_waits.saturating_add(1);
                let Ok(next_state) = self.changed.wait(state) else {
                    return GlobalIndexWaitResult::Shutdown;
                };
                state = next_state;
            }
        }
    }

    #[cfg(any(test, all(feature = "native-qa", target_os = "macos")))]
    pub(crate) fn snapshot(&self) -> GlobalIndexWakeSnapshot {
        self.state
            .lock()
            .map(|state| state.snapshot)
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::{GlobalIndexWaitResult, GlobalIndexWakeReason, GlobalIndexWakeSlot};
    use std::sync::atomic::AtomicBool;
    use std::sync::{mpsc, Arc};
    use std::thread;
    use std::time::Duration;

    #[test]
    fn a_noisy_drive_cannot_delay_another_or_extend_its_own_deadline() {
        let mut state = super::WakeState::default();
        let start = std::time::Instant::now();
        let quiet = super::SOURCE_QUIET_PERIOD;
        let end = start + super::MAX_SOURCE_DELAY;
        for id in ["steady", "quiet-a", "quiet-b"] {
            assert!(state.merge_source(id, start));
        }
        assert!(state.merge_source("steady", start + quiet / 2));
        assert_eq!(
            state.take_due_sources(start + quiet),
            ["quiet-a".into(), "quiet-b".into()].into(),
        );
        for step in 2..=5 {
            assert!(state.merge_source("steady", start + step * (quiet / 2)));
        }
        assert_eq!(state.changed_sources["steady"].due, end);
        assert!(state.merge_source("steady", end));
        assert_eq!(state.take_due_sources(end), ["steady".into()].into());
        assert!(state.changed_sources.is_empty());
    }

    #[test]
    fn volume_hints_merge_but_never_delay_control_or_expand_past_the_limit() {
        let wake = GlobalIndexWakeSlot::default();
        let cancel = AtomicBool::new(false);
        wake.notify_source("first");
        for _ in 0..100 {
            wake.notify_source("first");
        }
        assert_eq!(
            wake.wait(&cancel, Some(Duration::ZERO)),
            GlobalIndexWaitResult::TimedOut,
            "a safety audit may run without discarding the burst"
        );
        assert_eq!(
            wake.wait(&cancel, Some(Duration::from_secs(3))),
            GlobalIndexWaitResult::ChangedSources(["first".into()].into())
        );
        assert_eq!(wake.snapshot().delivered, 1);
        assert_eq!(wake.snapshot().coalesced, 100);

        for reason in [
            GlobalIndexWakeReason::Startup,
            GlobalIndexWakeReason::ExplicitCommand,
            GlobalIndexWakeReason::LifecycleResume,
            GlobalIndexWakeReason::SourceTopology,
            GlobalIndexWakeReason::RecoveryRequired,
        ] {
            wake.notify_source("first");
            wake.notify(reason);
            wake.notify_source("second");
            assert_eq!(
                wake.wait(&cancel, Some(Duration::ZERO)),
                GlobalIndexWaitResult::Notified(reason)
            );
        }

        for id in 0..=super::MAX_CHANGED_SOURCES {
            wake.notify_source(&id.to_string());
        }
        assert_eq!(
            wake.wait(&cancel, Some(Duration::ZERO)),
            GlobalIndexWaitResult::Notified(GlobalIndexWakeReason::ProviderChange)
        );
        assert!(wake.state.lock().unwrap().changed_sources.is_empty());
    }

    #[test]
    fn cancelling_a_volume_burst_never_starts_work() {
        let wake = GlobalIndexWakeSlot::default();
        let cancel = AtomicBool::new(true);
        wake.notify_source("first");
        assert_eq!(wake.wait(&cancel, None), GlobalIndexWaitResult::Cancelled);
        wake.shutdown();
        assert_eq!(
            wake.wait(&AtomicBool::new(false), None),
            GlobalIndexWaitResult::Shutdown
        );
        assert_eq!(wake.snapshot().delivered, 0);
    }

    #[test]
    fn provider_signals_coalesce_into_one_delivery() {
        let wake = GlobalIndexWakeSlot::default();
        let cancel = AtomicBool::new(false);
        wake.notify(GlobalIndexWakeReason::Startup);
        wake.notify(GlobalIndexWakeReason::ProviderChange);
        wake.notify(GlobalIndexWakeReason::ProviderChange);

        assert_eq!(
            wake.wait(&cancel, None),
            GlobalIndexWaitResult::Notified(GlobalIndexWakeReason::ProviderChange)
        );
        assert_eq!(wake.snapshot().notifications, 3);
        assert_eq!(wake.snapshot().coalesced, 2);
        assert_eq!(wake.snapshot().delivered, 1);
    }

    #[test]
    fn signal_between_cycle_completion_and_wait_is_not_lost() {
        let wake = GlobalIndexWakeSlot::default();
        let cancel = AtomicBool::new(false);
        wake.notify(GlobalIndexWakeReason::Startup);
        assert_eq!(
            wake.wait(&cancel, None),
            GlobalIndexWaitResult::Notified(GlobalIndexWakeReason::Startup)
        );

        // This models a provider callback after the worker finished draining
        // durable state but immediately before it enters the idle wait.
        wake.notify(GlobalIndexWakeReason::ProviderChange);
        assert_eq!(
            wake.wait(&cancel, None),
            GlobalIndexWaitResult::Notified(GlobalIndexWakeReason::ProviderChange)
        );
        assert_eq!(wake.snapshot().delivered, 2);
    }

    #[test]
    fn blocked_wait_returns_after_a_coalesced_provider_signal() {
        let wake = Arc::new(GlobalIndexWakeSlot::default());
        let cancel = Arc::new(AtomicBool::new(false));
        let (started_tx, started_rx) = mpsc::channel();
        let waiter = {
            let wake = wake.clone();
            let cancel = cancel.clone();
            thread::spawn(move || {
                started_tx.send(()).expect("waiter started");
                wake.wait(&cancel, None)
            })
        };
        started_rx.recv().expect("waiter started");
        wake.notify(GlobalIndexWakeReason::ProviderChange);
        assert_eq!(
            waiter.join().expect("join waiter"),
            GlobalIndexWaitResult::Notified(GlobalIndexWakeReason::ProviderChange)
        );
        assert_eq!(wake.snapshot().waits, 1);
        assert_eq!(wake.snapshot().delivered, 1);
    }

    #[test]
    fn shutdown_releases_an_idle_waiter() {
        let wake = Arc::new(GlobalIndexWakeSlot::default());
        let cancel = Arc::new(AtomicBool::new(false));
        let (started_tx, started_rx) = mpsc::channel();
        let waiter = {
            let wake = wake.clone();
            let cancel = cancel.clone();
            thread::spawn(move || {
                started_tx.send(()).expect("waiter started");
                wake.wait(&cancel, None)
            })
        };
        started_rx.recv().expect("waiter started");
        wake.shutdown();
        assert_eq!(
            waiter.join().expect("join waiter"),
            GlobalIndexWaitResult::Shutdown
        );
    }
}
