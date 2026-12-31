//! Process-local intent for distinguishing resident window teardown from an
//! actual application exit.

use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExitRequestedAction {
    StayResident,
    Exit,
}

impl ExitRequestedAction {
    pub const fn should_shutdown_resident(self) -> bool {
        matches!(self, Self::Exit)
    }
}

#[derive(Default)]
struct ExitIntentLedger {
    internal_teardowns_in_flight: usize,
    stay_resident_pending: bool,
    explicit_exit_pending: bool,
    shutdown_started: bool,
    owners_stopped: bool,
    installing: bool,
    file_tasks: usize,
}

/// Runtime-only state. It is deliberately not persisted or shared with the UI.
#[derive(Clone, Default)]
pub struct ExitIntentState {
    ledger: Arc<Mutex<ExitIntentLedger>>,
    pub(crate) background_stop: Arc<ShutdownWait<String>>,
}

// A timeout releases the UI, never the worker. Concurrent Quit and Update
// callbacks observe one outstanding stop attempt. A completed error is
// retryable, a timeout retains the receiver until the original drain finishes.
enum StopState<E> {
    Idle,
    Pending(std::sync::mpsc::Receiver<Result<(), E>>),
    Stopped,
}
pub(crate) struct ShutdownWait<E>(Mutex<StopState<E>>);
impl<E> Default for ShutdownWait<E> {
    fn default() -> Self {
        Self(Mutex::new(StopState::Idle))
    }
}
impl<E: Send + 'static> ShutdownWait<E> {
    pub(crate) fn wait(
        &self,
        name: &str,
        timeout: std::time::Duration,
        stop: impl FnOnce() -> Result<(), E> + Send + 'static,
        unconfirmed: impl Fn(&str) -> E,
    ) -> Result<(), E> {
        use std::sync::mpsc::{sync_channel, RecvTimeoutError};
        // Only the stop receiver is serialized. No worker, scheduler or exit
        // intent lock is held by the waiting caller.
        let mut state = self
            .0
            .try_lock()
            .map_err(|_| unconfirmed("shutdown already pending"))?;
        if matches!(*state, StopState::Idle) {
            let (tx, rx) = sync_channel(1);
            std::thread::Builder::new()
                .name(name.into())
                .spawn(move || {
                    let _ = tx.send(stop());
                })
                .map_err(|e| unconfirmed(&e.to_string()))?;
            *state = StopState::Pending(rx);
        }
        let StopState::Pending(rx) = &*state else {
            return Ok(());
        };
        match rx.recv_timeout(timeout) {
            Ok(Ok(())) => {
                *state = StopState::Stopped;
                Ok(())
            }
            Ok(Err(e)) => {
                *state = StopState::Idle;
                Err(e)
            }
            Err(RecvTimeoutError::Timeout) => Err(unconfirmed("stop pending")),
            Err(RecvTimeoutError::Disconnected) => {
                *state = StopState::Idle;
                Err(unconfirmed("stop interrupted"))
            }
        }
    }
}

#[cfg(test)]
#[test]
fn shutdown_timeout_retains_one_join_and_keeps_file_admission_closed() {
    use std::time::Duration;
    let intent = ExitIntentState::default();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    intent.reserve_shutdown(false).unwrap();
    let stop = &intent.background_stop;
    let pending = stop.wait(
        "bounded-stop",
        Duration::from_millis(10),
        move || {
            rx.recv().unwrap();
            Ok(())
        },
        str::to_owned,
    );
    assert!(pending.is_err());
    intent.finish_shutdown(false);
    assert!(intent.begin_file_task().is_err());
    assert!(intent.reserve_shutdown(true).is_err());
    assert!(stop
        .wait("duplicate", Duration::ZERO, || panic!(), str::to_owned)
        .is_err());
    tx.send(()).unwrap();
    stop.wait(
        "resume-wait",
        Duration::from_secs(2),
        || panic!(),
        str::to_owned,
    )
    .unwrap();
    stop.wait("stopped", Duration::ZERO, || panic!(), str::to_owned)
        .unwrap();
}

#[cfg(test)]
#[test]
fn completed_shutdown_error_can_retry() {
    let stop = ShutdownWait::<String>::default();
    let timeout = std::time::Duration::from_secs(2);
    assert!(stop
        .wait("failed", timeout, || Err("busy".into()), str::to_owned)
        .is_err());
    stop.wait("retry", timeout, || Ok(()), str::to_owned)
        .unwrap();
}

/// Owned by the worker through the final journal write, even if its invoking
/// window goes away. This does not replace the operation or recovery owners.
pub(crate) struct FileTaskGuard(ExitIntentState);

impl Drop for FileTaskGuard {
    fn drop(&mut self) {
        self.0
            .ledger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .file_tasks -= 1;
    }
}

/// Tracks an internal WebView destruction until it succeeds or is abandoned.
/// A successful destroy queues native removal; its return does not prove that
/// Tauri has removed the WebView. An abandoned guard withdraws its prediction.
pub struct InternalWindowTeardown<'a> {
    state: &'a ExitIntentState,
    active: bool,
}

impl ExitIntentState {
    /// Bounded, opt-in build diagnostics; no paths or user payloads.
    #[cfg(feature = "native-qa")]
    pub fn trace(&self, stage: &str, detail: &str) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static RECORDS: AtomicUsize = AtomicUsize::new(0);
        let sequence = RECORDS.fetch_add(1, Ordering::Relaxed);
        if sequence >= 256 {
            return;
        }
        let ledger = self
            .ledger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let detail: String = detail.chars().take(900).collect();
        eprintln!("native_qa lifecycle seq={sequence} pid={} stage={stage} in_flight={} stay_resident={} explicit_exit={} predicted_last={} shutdown_started={} {detail}", std::process::id(), ledger.internal_teardowns_in_flight, ledger.stay_resident_pending, ledger.explicit_exit_pending, ledger.stay_resident_pending, ledger.shutdown_started);
    }

    pub fn begin_internal_window_teardown(
        &self,
        current_webview_count: usize,
    ) -> InternalWindowTeardown<'_> {
        let mut ledger = self
            .ledger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let next_in_flight = ledger.internal_teardowns_in_flight.saturating_add(1);
        let predicted_last = current_webview_count > 0
            && current_webview_count <= next_in_flight
            && !ledger.explicit_exit_pending;
        if predicted_last {
            ledger.stay_resident_pending = true;
        }
        ledger.internal_teardowns_in_flight = next_in_flight;
        InternalWindowTeardown {
            state: self,
            active: true,
        }
    }

    /// A newly created on-demand window ends the previous background lifetime.
    /// Call after native creation, before any fallible show/focus cleanup.
    pub fn record_window_created(&self) {
        let mut ledger = self
            .ledger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        ledger.stay_resident_pending = false;
    }

    pub(crate) fn begin_file_task(&self) -> Result<FileTaskGuard, String> {
        let mut ledger = self.ledger.lock().map_err(|_| "exit_state_unavailable")?;
        if ledger.explicit_exit_pending || ledger.installing || ledger.shutdown_started {
            return Err("app_shutting_down".into());
        }
        ledger.file_tasks += 1;
        Ok(FileTaskGuard(self.clone()))
    }

    /// No check-then-exit gap. The same mutex closes admission before Tauri
    /// can take its fallback process-exit path or the updater launches NSIS.
    pub(crate) fn reserve_shutdown(&self, installing: bool) -> Result<(), String> {
        let mut ledger = self.ledger.lock().map_err(|_| "exit_state_unavailable")?;
        if ledger.file_tasks != 0 {
            return Err("file_operations_active".into());
        }
        if ledger.installing
            || ledger.shutdown_started
            || (installing && ledger.explicit_exit_pending)
        {
            return Err("app_shutting_down".into());
        }
        ledger.installing = installing;
        ledger.explicit_exit_pending = true;
        ledger.stay_resident_pending = false;
        Ok(())
    }

    /// A failed stop keeps admission closed. A second Quit retries the stop.
    pub fn finish_shutdown(&self, stopped: bool) {
        let mut ledger = self
            .ledger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        ledger.installing = false;
        ledger.shutdown_started = stopped;
        ledger.owners_stopped = stopped;
    }

    #[cfg(any(test, feature = "native-qa"))]
    pub fn record_explicit_exit(&self) {
        let mut ledger = self
            .ledger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        ledger.explicit_exit_pending = true;
        ledger.stay_resident_pending = false;
    }

    fn decide(ledger: &mut ExitIntentLedger, code: Option<i32>) -> ExitRequestedAction {
        if ledger.installing || ledger.file_tasks != 0 {
            return ExitRequestedAction::StayResident;
        }
        if code.is_some() || ledger.explicit_exit_pending || ledger.shutdown_started {
            ledger.explicit_exit_pending = true;
            ledger.stay_resident_pending = false;
            return ExitRequestedAction::Exit;
        }
        if ledger.stay_resident_pending {
            ExitRequestedAction::StayResident
        } else {
            ExitRequestedAction::Exit
        }
    }

    #[cfg(test)]
    pub fn exit_requested_action(&self, code: Option<i32>) -> ExitRequestedAction {
        Self::decide(&mut self.ledger.lock().unwrap(), code)
    }

    pub fn dispatch_exit_requested(
        &self,
        code: Option<i32>,
        prevent_exit: impl FnOnce(),
        start_shutdown: impl FnOnce(),
    ) -> ExitRequestedAction {
        let first_shutdown = {
            let mut ledger = self
                .ledger
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if ledger.owners_stopped {
                return ExitRequestedAction::Exit;
            }
            let start = Self::decide(&mut ledger, code) == ExitRequestedAction::Exit
                && !ledger.shutdown_started;
            if start {
                ledger.explicit_exit_pending = true;
                ledger.shutdown_started = true;
            }
            start
        };
        // The event loop must keep processing native callbacks while worker
        // joins are pending. Only an acknowledged second request may exit.
        prevent_exit();
        if first_shutdown {
            start_shutdown();
        }
        ExitRequestedAction::StayResident
    }

    fn finish_internal_teardown(&self, accepted: bool) {
        let mut ledger = self
            .ledger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        ledger.internal_teardowns_in_flight = ledger.internal_teardowns_in_flight.saturating_sub(1);
        // An abandoned request invalidates the batch's last-window prediction:
        // another accepted destroy does not prove the failed window disappeared.
        if !accepted {
            ledger.stay_resident_pending = false;
        }
    }
}

impl InternalWindowTeardown<'_> {
    /// The runtime accepted the destroy request. Keep resident intent until
    /// window recreation or genuine Quit, including delayed/repeated requests.
    pub fn complete(mut self) {
        self.state.finish_internal_teardown(true);
        self.active = false;
    }
}

impl Drop for InternalWindowTeardown<'_> {
    fn drop(&mut self) {
        if self.active {
            self.state.finish_internal_teardown(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ExitIntentState, ExitRequestedAction};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn queued_last_window_destroy_retains_intent_after_success_and_repeated_requests() {
        let state = ExitIntentState::default();
        state.begin_internal_window_teardown(1).complete();

        assert_eq!(
            state.exit_requested_action(None),
            ExitRequestedAction::StayResident
        );
        assert_eq!(
            state.exit_requested_action(None),
            ExitRequestedAction::StayResident
        );
        state.record_window_created();
        assert_eq!(state.exit_requested_action(None), ExitRequestedAction::Exit);
    }

    #[test]
    fn unmarked_native_exit_requested_without_code_exits() {
        assert_eq!(
            ExitIntentState::default().exit_requested_action(None),
            ExitRequestedAction::Exit
        );
    }

    #[test]
    fn explicit_quit_exits_even_without_an_exit_code() {
        let state = ExitIntentState::default();
        state.record_explicit_exit();

        assert_eq!(state.exit_requested_action(None), ExitRequestedAction::Exit);
        assert_eq!(state.exit_requested_action(None), ExitRequestedAction::Exit);
    }

    #[test]
    fn coded_exit_clears_any_pending_resident_intent() {
        for code in [Some(0), Some(1), Some(-1)] {
            let state = ExitIntentState::default();
            state.begin_internal_window_teardown(1).complete();
            assert_eq!(state.exit_requested_action(code), ExitRequestedAction::Exit);
            assert_eq!(state.exit_requested_action(None), ExitRequestedAction::Exit);
        }
    }

    #[test]
    fn failed_last_window_teardown_does_not_leave_resident_suppression() {
        let state = ExitIntentState::default();
        drop(state.begin_internal_window_teardown(1));

        assert_eq!(state.exit_requested_action(None), ExitRequestedAction::Exit);
    }

    #[test]
    fn repeated_background_reopen_and_failed_destroy_withdraw_prediction() {
        let state = ExitIntentState::default();
        for _ in 0..3 {
            // The native registry still reports one after destroy accepted it.
            state.begin_internal_window_teardown(1).complete();
            for _ in 0..2 {
                assert_eq!(
                    state.exit_requested_action(None),
                    ExitRequestedAction::StayResident
                );
            }
            state.record_window_created();
            drop(state.begin_internal_window_teardown(1));
            assert_eq!(state.exit_requested_action(None), ExitRequestedAction::Exit);
        }
    }

    #[test]
    fn concurrent_teardowns_only_authorize_residence_for_the_last_window() {
        let state = ExitIntentState::default();
        state.begin_internal_window_teardown(2).complete();
        assert_eq!(state.exit_requested_action(None), ExitRequestedAction::Exit);
        let first = state.begin_internal_window_teardown(2);
        let last = state.begin_internal_window_teardown(2);
        first.complete();
        last.complete();
        assert_eq!(
            state.exit_requested_action(None),
            ExitRequestedAction::StayResident
        );
        state.record_explicit_exit();
        state.record_window_created();
        assert_eq!(state.exit_requested_action(None), ExitRequestedAction::Exit);
    }

    #[test]
    fn failed_concurrent_destroy_withdraws_the_batch_prediction_in_either_order() {
        for failure_first in [false, true] {
            let state = ExitIntentState::default();
            let failed = state.begin_internal_window_teardown(2);
            let accepted = state.begin_internal_window_teardown(2);
            if failure_first {
                drop(failed);
                accepted.complete();
            } else {
                accepted.complete();
                drop(failed);
            }
            assert_eq!(state.exit_requested_action(None), ExitRequestedAction::Exit);
        }
    }

    #[test]
    fn shutdown_owners_run_only_for_an_exit_decision() {
        let state = ExitIntentState::default();
        let prevented = AtomicUsize::new(0);
        let shutdowns = AtomicUsize::new(0);

        state.begin_internal_window_teardown(1).complete();
        assert_eq!(
            state.dispatch_exit_requested(
                None,
                || {
                    prevented.fetch_add(1, Ordering::SeqCst);
                },
                || {
                    shutdowns.fetch_add(1, Ordering::SeqCst);
                },
            ),
            ExitRequestedAction::StayResident
        );
        assert_eq!(prevented.load(Ordering::SeqCst), 1);
        assert_eq!(shutdowns.load(Ordering::SeqCst), 0);

        state.record_explicit_exit();
        assert_eq!(
            state.dispatch_exit_requested(
                None,
                || {
                    prevented.fetch_add(1, Ordering::SeqCst);
                },
                || {
                    shutdowns.fetch_add(1, Ordering::SeqCst);
                },
            ),
            ExitRequestedAction::StayResident
        );
        assert_eq!(prevented.load(Ordering::SeqCst), 2);
        assert_eq!(
            state.dispatch_exit_requested(Some(0), || {}, || panic!("concurrent stop")),
            ExitRequestedAction::StayResident
        );
        state.finish_shutdown(true);
        state.dispatch_exit_requested(
            Some(0),
            || panic!("quit prevented"),
            || {
                shutdowns.fetch_add(1, Ordering::SeqCst);
            },
        );
        assert_eq!(shutdowns.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn pending_or_active_workers_block_quit_update_and_native_exit_until_last_drop() {
        let state = ExitIntentState::default();
        let running = state.begin_file_task().unwrap();
        let waiting = state.begin_file_task().unwrap();
        for task in [running, waiting] {
            assert!(state.reserve_shutdown(false).is_err());
            assert!(state.reserve_shutdown(true).is_err());
            for code in [None, Some(0)] {
                assert_eq!(
                    state.dispatch_exit_requested(code, || {}, || panic!("premature shutdown")),
                    ExitRequestedAction::StayResident
                );
            }
            drop(task);
        }
        state.reserve_shutdown(true).unwrap();
        assert!(state.begin_file_task().is_err());
        assert!(state.reserve_shutdown(false).is_err());
        assert_eq!(
            state.dispatch_exit_requested(Some(0), || {}, || panic!()),
            ExitRequestedAction::StayResident
        );
        state.finish_shutdown(true);
        assert!(state.begin_file_task().is_err());
        assert_eq!(
            state.dispatch_exit_requested(Some(0), || panic!(), || panic!("double shutdown")),
            ExitRequestedAction::Exit
        );
    }

    #[test]
    fn unconfirmed_shutdown_keeps_writes_closed_and_quit_retries() {
        let state = ExitIntentState::default();
        state.reserve_shutdown(false).unwrap();
        assert!(state.begin_file_task().is_err());
        assert!(state.reserve_shutdown(true).is_err());
        assert_eq!(
            state.dispatch_exit_requested(None, || {}, || state.finish_shutdown(false)),
            ExitRequestedAction::StayResident
        );
        assert!(state.begin_file_task().is_err());
        state.reserve_shutdown(false).unwrap();
        assert_eq!(
            state.dispatch_exit_requested(None, || {}, || state.finish_shutdown(true)),
            ExitRequestedAction::StayResident
        );
        assert_eq!(
            state.dispatch_exit_requested(None, || panic!(), || panic!()),
            ExitRequestedAction::Exit
        );
    }
}
