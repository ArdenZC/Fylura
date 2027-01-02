use super::models::*;
pub use super::repository::{SourceOperationKind, SourceOperationRoute};
use super::repository::{SourceOperationOwner, TransientMftCatalogWriteRequest};
use super::wake::{GlobalIndexWaitResult, GlobalIndexWakeReason, GlobalIndexWakeSlot};
use crate::db::{Database, DbError};
use crate::file_workspace::WorkClass;
use crate::resource_governor::scope_thread_qos;
use crate::scheduler::{CancellationToken, ResourceHints, WorkRequest, WorkScheduler};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Condvar, Mutex,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum GlobalIndexError {
    #[error("database error: {0}")]
    Database(#[from] DbError),
    #[error("SQLite database busy: {0}")]
    DatabaseBusy(String),
    #[error("provider error: {0}")]
    Provider(String),
    #[error("service request busy: {0}")]
    ServiceBusy(String),
    #[error("source operation is already owned: {0}")]
    SourceBusy(String),
    #[error("permission required: {0}")]
    PermissionRequired(String),
    #[error("invalid service protocol: {0}")]
    ServiceProtocol(String),
    #[error("service request outcome unknown: {0}")]
    ServiceOutcomeUnknown(String),
    #[error("rebuild required: {0}")]
    RebuildRequired(String),
    #[error("Windows I/O failed (Win32 error {0})")]
    WindowsIo(u32),
    #[error("indexing paused")]
    Paused,
}

#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectoryReconciliation {
    Pending,
    Applied,
    RebuildRequired,
}

pub trait GlobalIndexSink: Send {
    #[cfg(windows)]
    fn reconcile_directory(
        &mut self,
        _volume_id: &str,
        _old_id: &str,
        _new_id: &str,
    ) -> Result<DirectoryReconciliation, GlobalIndexError> {
        Ok(DirectoryReconciliation::RebuildRequired)
    }

    fn defer_initial_mft_metadata(&self, _volume_id: &str) -> bool {
        false
    }

    fn admit_source_operation(
        &mut self,
        _source: &GlobalVolume,
        _operation_id: &str,
        _kind: SourceOperationKind,
        _route: SourceOperationRoute,
    ) -> Result<(), GlobalIndexError> {
        Ok(())
    }
    #[cfg(windows)]
    fn admit_direct_after_not_sent(
        &mut self,
        source: &GlobalVolume,
        operation_id: &str,
        kind: SourceOperationKind,
        _service_stopped: fn(i64) -> bool,
    ) -> Result<(), GlobalIndexError> {
        self.admit_source_operation(source, operation_id, kind, SourceOperationRoute::Direct)
    }
    fn source_operation_admitted(&self, _volume_id: &str) -> bool {
        false
    }
    /// Called only under the provider's resource lifecycle lock. A sink which
    /// cannot prove current database ownership must not authorize a watcher.
    fn native_watcher_admitted(&self, _source: &GlobalVolume) -> Result<bool, GlobalIndexError> {
        Ok(false)
    }
    fn mark_source_operation_unknown(&mut self, _volume_id: &str) -> Result<(), GlobalIndexError> {
        Ok(())
    }
    /// Coordinator-only terminal transition. Providers use set_source_state
    /// for degraded health and return their result without consuming ownership.
    fn finish_source_operation(
        &mut self,
        volume_id: &str,
        status: &str,
        error: Option<&str>,
        _full_index_at: Option<i64>,
        _incremental_sync_at: Option<i64>,
        _complete_rebuild_intent: bool,
    ) -> Result<(), GlobalIndexError> {
        self.set_source_state(volume_id, status, error)
    }
    fn write_batch(&mut self, entries: &[GlobalEntryInput]) -> Result<usize, GlobalIndexError>;
    fn mark_entry_stale(&mut self, entry_id: &str) -> Result<(), GlobalIndexError>;
    fn checkpoint(
        &mut self,
        volume_id: &str,
        journal_id: Option<&str>,
        journal_cursor: Option<&str>,
    ) -> Result<(), GlobalIndexError>;
    fn set_source_state(
        &mut self,
        volume_id: &str,
        status: &str,
        error: Option<&str>,
    ) -> Result<(), GlobalIndexError>;
    fn set_source_provider(
        &mut self,
        volume_id: &str,
        provider: &str,
    ) -> Result<(), GlobalIndexError>;
    fn resolve_parent_path(
        &mut self,
        volume_id: &str,
        parent_platform_file_id: &str,
    ) -> Result<Option<String>, GlobalIndexError>;
    #[cfg(windows)]
    fn find_entry_by_id(&mut self, _id: &str) -> Result<Option<GlobalEntry>, GlobalIndexError> {
        Err(GlobalIndexError::Provider(
            "index_lookup_unavailable".into(),
        ))
    }
    fn find_entry_by_identity(
        &mut self,
        volume_id: &str,
        platform_file_id: &str,
        parent_platform_file_id: &str,
        name: &str,
    ) -> Result<Option<GlobalEntry>, GlobalIndexError>;
    fn mark_volume_entries_stale(&mut self, volume_id: &str) -> Result<(), GlobalIndexError>;
}

pub trait GlobalIndexProvider: Send + Sync {
    fn discover_sources(&self) -> Result<Vec<GlobalSourceDescriptor>, GlobalIndexError>;
    fn start_initial_index(
        &self,
        source: &GlobalSourceDescriptor,
        sink: &mut dyn GlobalIndexSink,
        cancel: &AtomicBool,
    ) -> Result<(), GlobalIndexError>;
    fn resume_incremental_sync(
        &self,
        source: &GlobalSourceDescriptor,
        sink: &mut dyn GlobalIndexSink,
        cancel: &AtomicBool,
    ) -> Result<(), GlobalIndexError>;
    fn pause(&self) -> Result<(), GlobalIndexError>;
    fn rebuild(
        &self,
        source: &GlobalSourceDescriptor,
        sink: &mut dyn GlobalIndexSink,
        cancel: &AtomicBool,
    ) -> Result<(), GlobalIndexError> {
        self.start_initial_index(source, sink, cancel)
    }
    fn status(&self) -> Result<String, GlobalIndexError>;
    fn shutdown(&self) -> Result<(), GlobalIndexError>;

    /// Cheap topology-only discovery used by Windows' low-frequency source
    /// availability safety audit. It must not start indexing work.
    fn audit_source_topology(
        &self,
    ) -> Result<Option<Vec<GlobalSourceDescriptor>>, GlobalIndexError> {
        Ok(None)
    }

    fn topology_audit_interval(&self) -> Option<Duration> {
        None
    }

    /// Providers can mark pending reconciliation as heavy before it enters
    /// the shared resource admission path.
    fn requires_background_admission(&self, _source: &GlobalSourceDescriptor) -> bool {
        false
    }
    /// Windows owns admission in its IPC/direct route. Other providers are
    /// admitted by the Coordinator after its existing scheduler lease.
    fn has_external_source_operation_admission(&self) -> bool {
        false
    }

    fn source_enabled_changed(&self, _source_id: &str, _enabled: bool) {}

    fn cancel_service_operation(&self, _operation_id: &str) -> Result<(), GlobalIndexError> {
        Ok(())
    }

    /// Publish a global coverage revision under the provider's registration
    /// locks. Implementations discard old leases before releasing those locks.
    fn update_coverage_lifecycle(
        &self,
        update: &mut dyn FnMut() -> Result<bool, GlobalIndexError>,
    ) -> Result<(), GlobalIndexError> {
        update().map(|_| ())
    }

    /// Serialize a short authority change with native resource registration.
    /// The callback returns whether existing resources must be discarded.
    /// Never perform scans, IPC, scheduler waits or callbacks into this provider
    /// inside the authority change.
    fn update_source_lifecycle(
        &self,
        _source_id: &str,
        update: &mut dyn FnMut() -> Result<bool, GlobalIndexError>,
    ) -> Result<(), GlobalIndexError> {
        update().map(|_| ())
    }
}

#[derive(Debug, Default)]
struct CoordinatorState {
    running: bool,
    paused: bool,
    shutdown: bool,
    active_source: Option<(String, Arc<SourceCancellation>)>,
    last_error: Option<String>,
    transient_busy_status: Option<TransientBusyStatus>,
    transient_busy_source: Option<String>,
}

/// One per volume operation. Never reset or share it with a successor.
#[derive(Debug, Default)]
pub(crate) struct SourceCancellation {
    flag: Arc<AtomicBool>,
    service_operation: std::sync::OnceLock<String>,
    handoff: Mutex<()>,
    changed: Condvar,
}

impl SourceCancellation {
    fn cancel(&self) {
        let _guard = self
            .handoff
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.flag.store(true, Ordering::Release);
        self.changed.notify_all();
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }

    pub(crate) fn wait_for_handoff(&self, timeout: Duration) {
        let guard = self
            .handoff
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        drop(
            self.changed
                .wait_timeout_while(guard, timeout, |_| !self.is_cancelled()),
        );
    }

    fn check(&self) -> Result<(), GlobalIndexError> {
        if self.is_cancelled() {
            Err(GlobalIndexError::Paused)
        } else {
            Ok(())
        }
    }
}

impl CoordinatorState {
    fn cancel_active(&self, source_id: Option<&str>) {
        if let Some((id, cancellation)) = &self.active_source {
            if source_id.is_none_or(|source| source == id) {
                cancellation.cancel();
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TransientBusyStatus {
    Database,
    Service,
}

impl TransientBusyStatus {
    fn from_error(error: &GlobalIndexError) -> Option<Self> {
        match error {
            GlobalIndexError::ServiceBusy(_) => Some(Self::Service),
            error if sqlite_contention_kind(error).is_some() => Some(Self::Database),
            _ => None,
        }
    }

    fn index_status(self) -> &'static str {
        match self {
            Self::Database => INDEX_STATUS_DATABASE_BUSY,
            Self::Service => INDEX_STATUS_SERVICE_BUSY,
        }
    }

    fn error_code(self) -> &'static str {
        match self {
            Self::Database => "global_index_database_busy",
            Self::Service => "global_index_service_busy",
        }
    }
}

#[derive(Clone)]
pub struct GlobalIndexCoordinator {
    db: Database,
    provider: Arc<dyn GlobalIndexProvider>,
    state: Arc<Mutex<CoordinatorState>>,
    cancel: Arc<AtomicBool>,
    worker: Arc<Mutex<Option<JoinHandle<()>>>>,
    drain: Arc<crate::exit_intent::ShutdownWait<GlobalIndexError>>,
    wake: Arc<GlobalIndexWakeSlot>,
}

impl GlobalIndexCoordinator {
    pub fn new(db: Database) -> Self {
        let wake = Arc::new(GlobalIndexWakeSlot::default());
        let provider = platform_provider(wake.clone(), db.path().to_path_buf());
        Self::with_provider(db, Arc::from(provider), wake)
    }

    fn with_provider(
        db: Database,
        provider: Arc<dyn GlobalIndexProvider>,
        wake: Arc<GlobalIndexWakeSlot>,
    ) -> Self {
        Self {
            db,
            provider,
            state: Arc::new(Mutex::new(CoordinatorState::default())),
            cancel: Arc::new(AtomicBool::new(false)),
            worker: Arc::new(Mutex::new(None)),
            drain: Arc::default(),
            wake,
        }
    }

    pub fn start(&self) -> Result<(), GlobalIndexError> {
        // A timed-out exit may still be draining native I/O while holding the
        // worker slot. Reject any late resume without waiting for that slot.
        if self.state.lock().is_ok_and(|state| state.shutdown) {
            return Err(GlobalIndexError::Paused);
        }
        // Serialize start/resume with pause through publication of the handle.
        // The worker never acquires this lock.
        let mut slot = self
            .worker
            .lock()
            .map_err(|_| GlobalIndexError::Provider("coordinator worker lock poisoned".into()))?;
        {
            let mut state = self.state.lock().map_err(|_| {
                GlobalIndexError::Provider("coordinator state lock poisoned".to_string())
            })?;
            if state.shutdown {
                return Err(GlobalIndexError::Paused);
            }
            if state.running && slot.as_ref().is_some_and(|worker| !worker.is_finished()) {
                state.paused = false;
                self.wake.notify(GlobalIndexWakeReason::ExplicitCommand);
                return Ok(());
            }
            state.running = true;
            state.paused = false;
            state.last_error = None;
            state.transient_busy_status = None;
            state.transient_busy_source = None;
            self.cancel.store(false, Ordering::Release);
        }
        if let Some(previous) = slot.take() {
            let _ = previous.join();
        }
        self.wake.notify(GlobalIndexWakeReason::Startup);
        let db = self.db.clone();
        let provider = self.provider.clone();
        let state = self.state.clone();
        let cancel = self.cancel.clone();
        let wake = self.wake.clone();
        let worker = thread::Builder::new()
            .name("fylura-global-index".to_string())
            .spawn(move || {
                let result =
                    run_index_with_state(provider, db, cancel.clone(), wake, state.clone());
                if let Ok(mut state) = state.lock() {
                    state.running = false;
                    state.active_source = None;
                    state.paused = cancel.load(Ordering::Acquire);
                    state.last_error = result.err().map(|error| error.to_string());
                }
            })
            .map_err(|error| {
                if let Ok(mut state) = self.state.lock() {
                    state.running = false;
                }
                GlobalIndexError::Provider(format!("failed to start index worker: {error}"))
            })?;
        *slot = Some(worker);
        Ok(())
    }

    pub fn pause(&self) -> Result<(), GlobalIndexError> {
        let mut slot = self
            .worker
            .lock()
            .map_err(|_| GlobalIndexError::Provider("coordinator worker lock poisoned".into()))?;
        self.cancel.store(true, Ordering::Release);
        if let Ok(state) = self.state.lock() {
            state.cancel_active(None);
        }
        self.wake.notify(GlobalIndexWakeReason::Shutdown);
        let paused = self.provider.pause();
        if let Some(worker) = slot.take() {
            let _ = worker.join();
        }
        let mut state = self.state.lock().map_err(|_| {
            GlobalIndexError::Provider("coordinator state lock poisoned".to_string())
        })?;
        state.paused = true;
        state.running = false;
        state.transient_busy_status = None;
        state.transient_busy_source = None;
        paused
    }

    pub fn resume(&self) -> Result<(), GlobalIndexError> {
        self.wake.notify(GlobalIndexWakeReason::LifecycleResume);
        self.start()
    }

    pub fn rebuild(&self, source_id: Option<String>) -> Result<(), GlobalIndexError> {
        if let Some(id) = source_id {
            if !self.db.request_global_index_rebuild(&id)? {
                return Err(GlobalIndexError::Provider(
                    "rebuild source is missing, disabled, or awaiting authorization".into(),
                ));
            }
        } else {
            for volume in self.db.list_global_volumes()? {
                if volume.enabled
                    && (volume.platform != "windows"
                        || volume.scope_authorization_state == SCOPE_AUTHORIZATION_AUTHORIZED)
                {
                    self.db.request_global_index_rebuild(&volume.id)?;
                }
            }
        }
        self.start()
    }

    pub fn set_coverage_policy(
        &self,
        expected: u64,
        mode: super::coverage::CoverageMode,
        rules: Vec<super::coverage::CoverageRule>,
    ) -> Result<(), GlobalIndexError> {
        let mut rules = Some(rules);
        let mut committed = false;
        let mut service_operation = None;
        let lifecycle_result = self.provider.update_coverage_lifecycle(&mut || {
            // Capture only the old operation. A successor can start after the
            // policy commits and must not inherit this cancellation.
            let previous = self
                .state
                .lock()
                .map_err(|_| GlobalIndexError::Provider("coordinator state lock poisoned".into()))?
                .active_source
                .as_ref()
                .map(|(_, token)| token.clone());
            self.db
                .save_global_index_coverage(expected, mode, rules.take().unwrap_or_default())?;
            committed = true;
            if let Some(token) = previous {
                token.cancel();
                service_operation = token.service_operation.get().cloned();
            }
            Ok(true)
        });
        if !committed {
            return lifecycle_result;
        }
        self.wake.notify(GlobalIndexWakeReason::RecoveryRequired);
        let mut recovery_errors = Vec::new();
        if let Err(error) = lifecycle_result {
            recovery_errors.push(error.to_string());
        }
        // Do not hold a publication gate, DB lease or coordinator lock
        // while calling the service. Never pause another session's work.
        if let Some(target) = service_operation {
            if let Err(error) = self.provider.cancel_service_operation(&target) {
                recovery_errors.push(error.to_string());
            }
        }
        if let Err(error) = self.start() {
            recovery_errors.push(format!("recovery worker start failed: {error}"));
        }
        if recovery_errors.is_empty() {
            Ok(())
        } else {
            Err(GlobalIndexError::Provider(format!(
                "global_index_change_committed_recovery_pending: {}",
                recovery_errors.join("; ")
            )))
        }
    }

    pub fn set_source_enabled(
        &self,
        source_id: &str,
        enabled: bool,
    ) -> Result<(), GlobalIndexError> {
        let mut committed = false;
        let mut service_operation = None;
        let lifecycle_result = self.provider.update_source_lifecycle(source_id, &mut || {
            self.db.set_global_volume_enabled(source_id, enabled)?;
            committed = true;
            if !enabled {
                if let Ok(state) = self.state.lock() {
                    state.cancel_active(Some(source_id));
                    if let Some((id, cancellation)) = &state.active_source {
                        if id == source_id {
                            service_operation = cancellation.service_operation.get().cloned();
                        }
                    }
                }
            }
            Ok(true)
        });
        if !committed {
            return lifecycle_result;
        }
        self.provider.source_enabled_changed(source_id, enabled);
        self.wake.notify(GlobalIndexWakeReason::ExplicitCommand);
        // The change is durable. Never send a global Pause, and do not hold
        // a watcher or database lock across control-pipe I/O.
        if let Some(target) = service_operation {
            if let Err(error) = self.provider.cancel_service_operation(&target) {
                if lifecycle_result.is_ok() {
                    return Err(GlobalIndexError::Provider(format!(
                        "global_index_change_committed_recovery_pending: {error}"
                    )));
                }
            }
        }
        match lifecycle_result {
            Ok(()) => Ok(()),
            Err(error) => {
                let recovery_error = self.start().err();
                let mut details = vec![error.to_string()];
                if let Some(error) = recovery_error {
                    details.push(format!("recovery worker start failed: {error}"));
                }
                Err(GlobalIndexError::Provider(format!(
                    "global_index_change_committed_recovery_pending: {}",
                    details.join("; ")
                )))
            }
        }
    }

    pub fn authorize_source(
        &self,
        source_id: &str,
        confirmed: bool,
    ) -> Result<(), GlobalIndexError> {
        if !confirmed {
            return Err(
                DbError::Validation("global_index_scope_confirmation_required".into()).into(),
            );
        }
        let discovered = self
            .provider
            .discover_sources()?
            .into_iter()
            .find(|source| source.volume.id == source_id)
            .ok_or_else(|| GlobalIndexError::Provider("global_index_source_unavailable".into()))?;
        if discovered.volume.provider == PROVIDER_WINDOWS_UNSUPPORTED {
            return Err(GlobalIndexError::Provider(
                discovered
                    .volume
                    .last_error
                    .clone()
                    .unwrap_or_else(|| "windows_global_index_native_provider_unsupported".into()),
            ));
        }
        self.provider.update_source_lifecycle(source_id, &mut || {
            self.db
                .authorize_global_volume(source_id, true, &discovered.volume)?;
            Ok(true)
        })?;
        self.provider.source_enabled_changed(source_id, true);
        self.wake.notify(GlobalIndexWakeReason::ExplicitCommand);
        Ok(())
    }

    pub fn status(&self) -> Result<GlobalIndexStatus, GlobalIndexError> {
        let mut status = self.db.global_index_status()?;
        if let Ok(state) = self.state.lock() {
            if let Some(busy) = state.transient_busy_status {
                status.status = busy.index_status().to_string();
                status.last_error = Some(busy.error_code().to_string());
                status.collection_complete = false;
            }
        }
        Ok(status)
    }

    pub fn shutdown(&self) -> Result<(), GlobalIndexError> {
        self.shutdown_with_timeout(Duration::from_millis(400))
    }

    pub(crate) fn request_shutdown(&self) {
        {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.shutdown = true;
            self.cancel.store(true, Ordering::Release);
            state.cancel_active(None);
        }
        self.wake.shutdown();
    }

    fn shutdown_with_timeout(&self, timeout: Duration) -> Result<(), GlobalIndexError> {
        self.request_shutdown();
        let coordinator = self.clone();
        self.drain.wait(
            "fylura-global-index-shutdown",
            timeout,
            move || {
                let worker = coordinator
                    .worker
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take();
                let shutdown = coordinator.provider.shutdown();
                let joined = worker.is_none_or(|worker| worker.join().is_ok());
                if let Ok(mut state) = coordinator.state.lock() {
                    state.running = false;
                    state.paused = true;
                }
                if !joined {
                    return Err(GlobalIndexError::Provider("index worker panicked".into()));
                }
                shutdown
            },
            |error| GlobalIndexError::Provider(format!("index shutdown not confirmed: {error}")),
        )
    }

    pub fn provider_status(&self) -> Result<String, GlobalIndexError> {
        self.provider.status()
    }

    pub fn notify_runtime_resume(&self) {
        self.wake.notify(GlobalIndexWakeReason::LifecycleResume);
    }
}

struct DatabaseIndexSink<'a> {
    db: Database,
    cancellation: Arc<SourceCancellation>,
    previous_cycle_state: Option<&'a Mutex<CoordinatorState>>,
    owners: HashMap<String, SourceOperationOwner>,
    operation_context: HashMap<String, SourceOperationContext>,
    deferred_initial_sources: HashSet<String>,
    initial_fts_bulk_sources: HashSet<String>,
    fallback_initial_sources: HashSet<String>,
    write_timings: HashMap<String, SourceWriteTimings>,
}

struct SourceOperationContext {
    kind: SourceOperationKind,
    route: SourceOperationRoute,
    provider: String,
    scope_observation: super::coverage::ObservationCache,
    #[cfg(windows)]
    pending_rename: Option<super::windows::rename::RenamePlan>,
}

#[derive(Debug, Default)]
struct SourceWriteTimings {
    batches: u64,
    sqlite_transactions: u64,
    coverage_evaluation: Duration,
    coverage_policy_load: Duration,
    sqlite_transaction: Duration,
    connection_acquisition: Duration,
    transaction_acquisition: Duration,
    transaction_setup: Duration,
    max_writer_lock: Duration,
    entry_upsert: Duration,
    ai_task_qualification: Duration,
    record_decisions: Duration,
    fts_bulk_build: Duration,
    metadata_update: Duration,
    metadata_commit: Duration,
    commit: Duration,
    transient_staging: Duration,
    deferred_metadata: Duration,
    wal_checkpoint: Duration,
}

impl SourceWriteTimings {
    fn record(&mut self, timing: crate::global_index::repository::GlobalIndexBatchTiming) {
        self.batches = self.batches.saturating_add(1);
        self.record_sqlite_timing(timing);
    }

    fn record_deferred(
        &mut self,
        timing: crate::global_index::repository::GlobalIndexBatchTiming,
        staging: Duration,
    ) {
        self.batches = self.batches.saturating_add(1);
        self.coverage_evaluation += timing.coverage_evaluation;
        self.coverage_policy_load += timing.coverage_policy_load;
        self.connection_acquisition += timing.connection_acquisition;
        self.transient_staging += staging;
    }

    fn record_persisted(
        &mut self,
        timing: crate::global_index::repository::GlobalIndexBatchTiming,
    ) {
        self.record_sqlite_timing(timing);
    }

    fn record_sqlite_timing(
        &mut self,
        timing: crate::global_index::repository::GlobalIndexBatchTiming,
    ) {
        self.sqlite_transactions = self
            .sqlite_transactions
            .saturating_add(timing.sqlite_transactions);
        self.coverage_evaluation += timing.coverage_evaluation;
        self.coverage_policy_load += timing.coverage_policy_load;
        self.sqlite_transaction += timing.sqlite_transaction;
        self.connection_acquisition += timing.connection_acquisition;
        self.transaction_acquisition += timing.transaction_acquisition;
        self.transaction_setup += timing.transaction_setup;
        self.max_writer_lock = self.max_writer_lock.max(timing.writer_lock_max);
        self.entry_upsert += timing.entry_upsert;
        self.ai_task_qualification += timing.ai_task_qualification;
        self.record_decisions += timing.record_decisions;
        self.fts_bulk_build += timing.fts_bulk_build;
        self.metadata_update += timing.metadata_update;
        self.metadata_commit += timing.metadata_commit;
        self.commit += timing.commit;
        self.wal_checkpoint += timing.wal_checkpoint;
    }
}

#[cfg(all(test, target_os = "windows"))]
pub(crate) fn database_sink_for_test(db: Database) -> impl GlobalIndexSink {
    database_sink_for_qualification(db)
}

#[cfg(any(
    all(test, windows),
    all(feature = "native-qa", any(windows, target_os = "macos"))
))]
pub(crate) fn database_sink_for_qualification(db: Database) -> impl GlobalIndexSink {
    DatabaseIndexSink::new(db, None)
}

impl<'a> DatabaseIndexSink<'a> {
    fn new(db: Database, previous_cycle_state: Option<&'a Mutex<CoordinatorState>>) -> Self {
        Self {
            db,
            cancellation: Arc::default(),
            previous_cycle_state,
            owners: HashMap::new(),
            operation_context: HashMap::new(),
            deferred_initial_sources: HashSet::new(),
            initial_fts_bulk_sources: HashSet::new(),
            fallback_initial_sources: HashSet::new(),
            write_timings: HashMap::new(),
        }
    }

    fn owner(&self, volume_id: &str) -> Result<&SourceOperationOwner, GlobalIndexError> {
        self.owners.get(volume_id).ok_or_else(|| {
            GlobalIndexError::ServiceProtocol(format!(
                "source write before operation admission: {volume_id}"
            ))
        })
    }

    fn register_operation(
        &mut self,
        source: &GlobalVolume,
        owner: Option<SourceOperationOwner>,
        kind: SourceOperationKind,
        route: SourceOperationRoute,
    ) -> Result<(), GlobalIndexError> {
        let Some(owner) = owner else {
            return Err(GlobalIndexError::SourceBusy(format!(
                "source {} changed, is disabled, or has another active owner",
                source.id
            )));
        };
        self.owners.insert(source.id.clone(), owner);
        // Clear a previous rejection only after successful durable admission.
        self.clear_previous_busy_status(Some(&source.id));
        self.operation_context.insert(
            source.id.clone(),
            SourceOperationContext {
                kind,
                route,
                provider: source.provider.clone(),
                scope_observation: super::coverage::ObservationCache::default(),
                #[cfg(windows)]
                pending_rename: None,
            },
        );
        self.write_timings
            .insert(source.id.clone(), SourceWriteTimings::default());
        Ok(())
    }

    fn clear_previous_busy_status(&mut self, admitted: Option<&str>) {
        if let Some(state) = self.previous_cycle_state {
            if let Ok(mut state) = state.lock() {
                // Retrying one source cannot prove that a different source recovered.
                if let (Some(id), Some(busy)) = (admitted, state.transient_busy_source.as_deref()) {
                    if id != busy {
                        return;
                    }
                }
                state.transient_busy_status = None;
                state.transient_busy_source = None;
                self.previous_cycle_state = None;
            }
        }
    }

    fn map_owned_write_error(error: DbError) -> GlobalIndexError {
        match error {
            DbError::Validation(message) if message == "global_index_persistence_cancelled" => {
                GlobalIndexError::Paused
            }
            DbError::Validation(message)
                if message == "global_index_operation_owner_lost"
                    || message == "global_index_operation_foreign_volume_write" =>
            {
                GlobalIndexError::ServiceOutcomeUnknown(message)
            }
            DbError::Validation(message)
                if message == "global_index_entry_outside_authorized_source" =>
            {
                GlobalIndexError::ServiceProtocol(message)
            }
            DbError::Validation(message) if message == "global_index_source_identity_changed" => {
                GlobalIndexError::PermissionRequired(message)
            }
            other => GlobalIndexError::Database(other),
        }
    }

    fn forget_local_operation(
        &mut self,
        owner: &SourceOperationOwner,
    ) -> Option<SourceWriteTimings> {
        let volume_id = &owner.volume_id;
        self.owners.remove(volume_id);
        self.operation_context.remove(volume_id);
        self.deferred_initial_sources.remove(volume_id);
        self.initial_fts_bulk_sources.remove(volume_id);
        self.fallback_initial_sources.remove(volume_id);
        self.db
            .filename_search
            .clear_transient_catalog(volume_id, &owner.operation_id);
        self.db.forget_local_global_index_operation(owner);
        self.write_timings.remove(volume_id)
    }

    fn only_owner(&self) -> Result<&SourceOperationOwner, GlobalIndexError> {
        if self.owners.len() != 1 {
            return Err(GlobalIndexError::ServiceProtocol(
                "source write does not have exactly one admitted owner".into(),
            ));
        }
        self.owners.values().next().ok_or_else(|| {
            GlobalIndexError::ServiceProtocol("source write before operation admission".into())
        })
    }

    fn should_defer_initial_mft(&self, volume_id: &str) -> bool {
        super::filename_first_enabled()
            && self
                .operation_context
                .get(volume_id)
                .is_some_and(|context| {
                    matches!(
                        context.kind,
                        SourceOperationKind::Initial | SourceOperationKind::Rebuild
                    ) && context.provider == PROVIDER_WINDOWS_MFT_USN
                })
    }

    // The v6 service projects size and times from the same client-readable
    // handle whose volume, file ID and type it checked. Reopening every path
    // here would repeat that I/O and could mix in a replacement file's data.
    // Direct MFT rows still need the deferred lookup.
    fn has_service_mft_metadata(&self, volume_id: &str) -> bool {
        self.operation_context
            .get(volume_id)
            .is_some_and(|context| {
                context.route == SourceOperationRoute::Service
                    && context.provider == PROVIDER_WINDOWS_MFT_USN
                    && matches!(
                        context.kind,
                        SourceOperationKind::Initial | SourceOperationKind::Rebuild
                    )
            })
    }

    fn should_defer_initial_spotlight_fts(&self, volume_id: &str) -> bool {
        self.operation_context
            .get(volume_id)
            .is_some_and(|context| {
                matches!(
                    context.kind,
                    SourceOperationKind::Initial | SourceOperationKind::Rebuild
                ) && context
                    .provider
                    .split('+')
                    .any(|provider| provider == PROVIDER_MACOS_SPOTLIGHT)
            })
    }

    fn flush_deferred_initial_mft(
        &mut self,
        volume_id: &str,
        owner: &SourceOperationOwner,
    ) -> Result<(), GlobalIndexError> {
        if !self.deferred_initial_sources.contains(volume_id) {
            return Ok(());
        }
        self.cancellation.check()?;
        let operation_id = owner.operation_id.as_str();
        let (entry_count, staged_policy_revision) = self
            .db
            .filename_search
            .complete_transient_catalog(volume_id, operation_id)
            .map_err(|error| GlobalIndexError::ServiceOutcomeUnknown(error.into()))?;
        let staged_policy_revision = if entry_count == 0 {
            staged_policy_revision.unwrap_or_default()
        } else {
            staged_policy_revision.ok_or_else(|| {
                GlobalIndexError::ServiceOutcomeUnknown(
                    "transient_initial_catalog_scope_revision_missing".into(),
                )
            })?
        };
        let batch_size = initial_mft_persist_batch_size(entry_count);

        // Finish non-search metadata before taking shared-database writer
        // locks. The bounded UPSERT then persists each row only once.
        let mut offset = 0;
        let mut deferred_metadata = Duration::default();
        let needs_metadata = !self.has_service_mft_metadata(volume_id);
        while needs_metadata && offset < entry_count {
            self.cancellation.check()?;
            let mut batch = self
                .db
                .filename_search
                .transient_catalog_batch(volume_id, operation_id, offset, batch_size)
                .ok_or_else(|| {
                    GlobalIndexError::ServiceOutcomeUnknown(
                        "transient_initial_catalog_lost_before_metadata".into(),
                    )
                })?;
            if batch.entries.is_empty() || offset.saturating_add(batch.entries.len()) > entry_count
            {
                return Err(GlobalIndexError::ServiceOutcomeUnknown(
                    "transient_initial_catalog_metadata_batch_invalid".into(),
                ));
            }
            let metadata_started = Instant::now();
            enrich_initial_mft_metadata(&mut batch.entries, &self.cancellation)?;
            deferred_metadata += metadata_started.elapsed();
            self.db
                .filename_search
                .update_transient_metadata(volume_id, operation_id, &batch.entries)
                .map_err(|error| GlobalIndexError::ServiceOutcomeUnknown(error.into()))?;
            offset += batch.entries.len();
        }

        let (written, timing) = self
            .db
            .upsert_transient_mft_catalog_bulk_owned_timed(TransientMftCatalogWriteRequest {
                volume_id,
                operation_id,
                entry_count,
                batch_size,
                staged_policy_revision,
                owner,
                cancellation: &self.cancellation,
            })
            .map_err(Self::map_owned_write_error)?;
        if written != entry_count {
            return Err(GlobalIndexError::ServiceOutcomeUnknown(
                "transient_initial_catalog_persist_count_mismatch".into(),
            ));
        }
        if entry_count > 0 {
            self.write_timings
                .entry(volume_id.to_owned())
                .or_default()
                .record_persisted(timing);
        }
        self.write_timings
            .entry(volume_id.to_owned())
            .or_default()
            .deferred_metadata += deferred_metadata;
        self.deferred_initial_sources.remove(volume_id);
        log::info!(
            target: "global_index::repository",
            "filename_first_catalog_complete volume_id={} entries={} persist_batch_size={}",
            volume_id,
            entry_count,
            batch_size
        );
        crate::global_index::qa_trace::record(&format!(
            "filename_first_catalog_complete entries={entry_count} persist_batch_size={batch_size}"
        ));
        Ok(())
    }

    fn persist_transient_catalog_fallback(
        &mut self,
        volume_id: &str,
        owner: &SourceOperationOwner,
    ) -> Result<(), GlobalIndexError> {
        let entry_count = self
            .db
            .filename_search
            .transient_catalog_entry_count(volume_id, &owner.operation_id)
            .ok_or_else(|| {
                GlobalIndexError::ServiceOutcomeUnknown(
                    "transient_catalog_lost_during_memory_fallback".into(),
                )
            })?;
        self.cancellation.check()?;
        let (started, timing) = self
            .db
            .begin_initial_global_source_fts_bulk_build_owned_timed(owner)
            .map_err(Self::map_owned_write_error)?;
        self.write_timings
            .entry(volume_id.to_owned())
            .or_default()
            .record_persisted(timing);
        if started {
            self.initial_fts_bulk_sources.insert(volume_id.to_owned());
        }
        let batch_size = initial_mft_persist_batch_size(entry_count);
        let mut offset = 0usize;
        while offset < entry_count {
            self.cancellation.check()?;
            let mut batch = self
                .db
                .filename_search
                .transient_catalog_batch(volume_id, &owner.operation_id, offset, batch_size)
                .ok_or_else(|| {
                    GlobalIndexError::ServiceOutcomeUnknown(
                        "transient_catalog_lost_during_memory_fallback".into(),
                    )
                })?;
            if batch.entries.is_empty() || batch.entries.len() > batch_size {
                return Err(GlobalIndexError::ServiceOutcomeUnknown(
                    "transient_catalog_fallback_batch_invalid".into(),
                ));
            }
            let metadata_elapsed = if self.has_service_mft_metadata(volume_id) {
                Duration::ZERO
            } else {
                let metadata_started = Instant::now();
                enrich_initial_mft_metadata(&mut batch.entries, &self.cancellation)?;
                metadata_started.elapsed()
            };
            let (written, timing) = self
                .db
                .upsert_mft_fallback_batch(&batch.entries, owner)
                .map_err(Self::map_owned_write_error)?;
            if written != batch.entries.len() {
                return Err(GlobalIndexError::ServiceOutcomeUnknown(
                    "transient_catalog_fallback_persist_count_mismatch".into(),
                ));
            }
            self.db
                .filename_search
                .mark_transient_persisted(volume_id, &owner.operation_id, written)
                .map_err(|error| GlobalIndexError::ServiceOutcomeUnknown(error.into()))?;
            let volume_timing = self.write_timings.entry(volume_id.to_owned()).or_default();
            volume_timing.record(timing);
            volume_timing.deferred_metadata += metadata_elapsed;
            offset += written;
        }
        self.db
            .filename_search
            .clear_transient_catalog(volume_id, &owner.operation_id);
        self.deferred_initial_sources.remove(volume_id);
        log::warn!(
            target: "global_index::repository",
            "filename_first_catalog_memory_fallback volume_id={} entries={} catalog_budget_bytes={}",
            volume_id,
            entry_count,
            crate::global_index::filename_search::MAX_TRANSIENT_CATALOG_BYTES,
        );
        Ok(())
    }
}

fn initial_mft_persist_batch_size(entry_count: usize) -> usize {
    let override_size = std::env::var("ZC_GLOBAL_INDEX_MFT_PERSIST_BATCH")
        .ok()
        .and_then(|value| value.parse::<usize>().ok());
    initial_mft_persist_batch_size_for_count(entry_count, override_size)
}

fn initial_mft_persist_batch_size_for_count(
    entry_count: usize,
    override_size: Option<usize>,
) -> usize {
    override_size
        .filter(|value| matches!(value, 512 | 1024 | 2048 | 4096 | 8192))
        // Paired Windows NTFS runs showed a 4k batch reduced normal Files
        // operation latency and SQLITE_BUSY errors for 100k sources, while
        // 8k materially improved 1M persistence throughput (commit time
        // 69s versus 150s at 4k). Use the smaller batch for typical sources
        // and retain the higher-throughput batch for large baselines.
        .unwrap_or(if entry_count < 250_000 { 4_096 } else { 8_192 })
}

fn enrich_initial_mft_metadata(
    entries: &mut [GlobalEntryInput],
    cancellation: &SourceCancellation,
) -> Result<(), GlobalIndexError> {
    for entry in entries {
        cancellation.check()?;
        if entry.is_directory {
            continue;
        }
        if let Ok(metadata) = fs::symlink_metadata(&entry.path) {
            entry.size = metadata.len().min(i64::MAX as u64) as i64;
            entry.modified_at_fs = metadata
                .modified()
                .ok()
                .and_then(|value| value.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|value| value.as_secs().min(i64::MAX as u64) as i64)
                .or(entry.modified_at_fs);
        }
    }
    cancellation.check()
}

impl Drop for DatabaseIndexSink<'_> {
    fn drop(&mut self) {
        for (volume_id, owner) in &self.owners {
            self.db
                .filename_search
                .clear_transient_catalog(volume_id, &owner.operation_id);
            self.db.forget_local_global_index_operation(owner);
        }
    }
}

impl GlobalIndexSink for DatabaseIndexSink<'_> {
    #[cfg(windows)]
    fn reconcile_directory(
        &mut self,
        volume_id: &str,
        old_id: &str,
        new_id: &str,
    ) -> Result<DirectoryReconciliation, GlobalIndexError> {
        use super::windows::{rename::RenamePlan, service::visibility};
        use DirectoryReconciliation::{Applied, Pending, RebuildRequired};
        self.cancellation.check()?;
        let owner = self.owner(volume_id)?.clone();
        let Some(context) = self.operation_context.get_mut(volume_id).filter(|context| {
            context.kind == SourceOperationKind::Incremental
                && context.provider == PROVIDER_WINDOWS_MFT_USN
        }) else {
            return Ok(RebuildRequired);
        };
        // No SQLite reader or writer is held while opening user paths.
        let (plan, mut batch) = {
            let mut conn = self.db.conn()?;
            let tx = conn.transaction().map_err(DbError::from)?;
            super::repository::ensure_source_operation_owner_tx(&tx, &owner)
                .map_err(Self::map_owned_write_error)?;
            let mut plan = match context.pending_rename.take() {
                Some(plan) if plan.matches(volume_id, old_id, new_id) => plan,
                Some(_) => return Ok(RebuildRequired),
                None => {
                    let Some(plan) = RenamePlan::start(&tx, volume_id, old_id, new_id)? else {
                        return Ok(RebuildRequired);
                    };
                    plan
                }
            };
            let Some(batch) = plan.next_batch(&tx, self.db.path())? else {
                return Ok(RebuildRequired);
            };
            (plan, batch)
        };
        if !plan.parents_readable() {
            return Ok(RebuildRequired);
        }
        for entry in &mut batch.observations {
            self.cancellation.check()?;
            if !visibility::readable_for_rename(entry) {
                return Ok(RebuildRequired);
            }
        }
        let (decisions, revision, _) = self
            .db
            .preflight_global_entries_batch_owned(
                &batch.observations,
                &owner,
                &mut super::coverage::ObservationCache::default(),
            )
            .map_err(Self::map_owned_write_error)?;
        if !plan.admits(&batch, &decisions, revision) {
            return Ok(RebuildRequired);
        }
        let updates = batch.updates();
        if !updates.is_empty() && self.write_batch(updates)? != updates.len() {
            return Ok(RebuildRequired);
        }
        {
            let conn = self.db.conn()?;
            if !batch.published(&conn)? {
                return Ok(RebuildRequired);
            }
        }
        if !batch.complete {
            self.operation_context
                .get_mut(volume_id)
                .ok_or_else(|| {
                    GlobalIndexError::ServiceProtocol("missing directory replay context".into())
                })?
                .pending_rename = Some(plan);
            return Ok(Pending);
        }
        self.mark_entry_stale(old_id)?;
        Ok(Applied)
    }

    fn defer_initial_mft_metadata(&self, volume_id: &str) -> bool {
        self.deferred_initial_sources.contains(volume_id)
    }

    fn native_watcher_admitted(&self, source: &GlobalVolume) -> Result<bool, GlobalIndexError> {
        let Some(owner) = self.owners.get(&source.id) else {
            return Ok(false);
        };
        Ok(self.db.native_watcher_operation_is_current(source, owner)?)
    }
    fn admit_source_operation(
        &mut self,
        source: &GlobalVolume,
        operation_id: &str,
        kind: SourceOperationKind,
        route: SourceOperationRoute,
    ) -> Result<(), GlobalIndexError> {
        if route == SourceOperationRoute::Service {
            let _ = self
                .cancellation
                .service_operation
                .set(operation_id.to_owned());
        }
        self.cancellation.check()?;
        let owner = self
            .db
            .claim_global_index_operation(source, operation_id, kind, route)?;
        self.register_operation(source, owner, kind, route)
    }

    #[cfg(windows)]
    fn admit_direct_after_not_sent(
        &mut self,
        source: &GlobalVolume,
        operation_id: &str,
        kind: SourceOperationKind,
        service_stopped: fn(i64) -> bool,
    ) -> Result<(), GlobalIndexError> {
        self.cancellation.check()?;
        let owner = self.db.claim_global_index_direct_after_not_sent(
            source,
            operation_id,
            kind,
            service_stopped,
        )?;
        self.register_operation(source, owner, kind, SourceOperationRoute::Direct)
    }

    fn source_operation_admitted(&self, volume_id: &str) -> bool {
        self.owners.contains_key(volume_id)
    }

    fn mark_source_operation_unknown(&mut self, volume_id: &str) -> Result<(), GlobalIndexError> {
        if let Some(owner) = self.owners.get(volume_id).cloned() {
            let _ = self.db.mark_global_index_operation_unknown(&owner)?;
            self.forget_local_operation(&owner);
        }
        Ok(())
    }

    fn finish_source_operation(
        &mut self,
        volume_id: &str,
        status: &str,
        error: Option<&str>,
        full_index_at: Option<i64>,
        incremental_sync_at: Option<i64>,
        complete_rebuild_intent: bool,
    ) -> Result<(), GlobalIndexError> {
        let Some(owner) = self.owners.get(volume_id).cloned() else {
            return Err(GlobalIndexError::ServiceProtocol(format!(
                "source completion without operation admission: {volume_id}"
            )));
        };
        let finalize_started = Instant::now();
        // This method is the terminal boundary after a provider stream has
        // stopped, including a successfully collected but partial Spotlight
        // result set (whose source status still tells the UI it is incomplete).
        if self.initial_fts_bulk_sources.contains(volume_id) {
            let timing = match self
                .db
                .finish_initial_global_source_fts_bulk_build_owned_timed(&owner)
            {
                Ok(timing) => timing,
                Err(error) => {
                    // A disable or new revision can fence the producer before
                    // the terminal CAS. Only retire this sink's local state.
                    // The pending FTS cursor belongs to durable recovery.
                    if matches!(&error, DbError::Validation(reason) if reason == "global_index_operation_owner_lost")
                    {
                        self.forget_local_operation(&owner);
                    }
                    return Err(Self::map_owned_write_error(error));
                }
            };
            self.write_timings
                .entry(volume_id.to_owned())
                .or_default()
                .record_persisted(timing);
        }
        let completed = self.db.finish_global_index_operation_with_cancel(
            &owner,
            status,
            error,
            (full_index_at, incremental_sync_at),
            complete_rebuild_intent,
            &|| self.cancellation.is_cancelled(),
        )?;
        let finalize_us = finalize_started.elapsed().as_micros();
        if let Some(timings) = self.forget_local_operation(&owner) {
            if timings.batches > 0 {
                log::info!(
                    target: "global_index::repository",
                    "source_operation_write status={} completed={} batches={} sqlite_transactions={} transient_staging_us={} deferred_metadata_us={} coverage_policy_load_us={} coverage_evaluation_us={} sqlite_transaction_us={} connection_acquisition_us={} transaction_acquisition_us={} transaction_setup_us={} max_writer_lock_us={} entry_upsert_us={} ai_task_qualification_us={} record_decisions_us={} fts_bulk_build_us={} wal_checkpoint_us={} metadata_update_us={} metadata_commit_us={} commit_us={} finalize_us={}",
                    status,
                    completed,
                    timings.batches,
                    timings.sqlite_transactions,
                    timings.transient_staging.as_micros(),
                    timings.deferred_metadata.as_micros(),
                    timings.coverage_policy_load.as_micros(),
                    timings.coverage_evaluation.as_micros(),
                    timings.sqlite_transaction.as_micros(),
                    timings.connection_acquisition.as_micros(),
                    timings.transaction_acquisition.as_micros(),
                    timings.transaction_setup.as_micros(),
                    timings.max_writer_lock.as_micros(),
                    timings.entry_upsert.as_micros(),
                    timings.ai_task_qualification.as_micros(),
                    timings.record_decisions.as_micros(),
                    timings.fts_bulk_build.as_micros(),
                    timings.wal_checkpoint.as_micros(),
                    timings.metadata_update.as_micros(),
                    timings.metadata_commit.as_micros(),
                    timings.commit.as_micros(),
                    finalize_us
                );
                crate::global_index::qa_trace::record(&format!(
                    "source_operation_write status={status} completed={completed} batches={} sqlite_transactions={} transient_staging_us={} deferred_metadata_us={} coverage_policy_load_us={} coverage_evaluation_us={} sqlite_transaction_us={} connection_acquisition_us={} transaction_acquisition_us={} transaction_setup_us={} max_writer_lock_us={} entry_upsert_us={} ai_task_qualification_us={} record_decisions_us={} fts_bulk_build_us={} wal_checkpoint_us={} metadata_update_us={} metadata_commit_us={} commit_us={} finalize_us={finalize_us}",
                    timings.batches,
                    timings.sqlite_transactions,
                    timings.transient_staging.as_micros(),
                    timings.deferred_metadata.as_micros(),
                    timings.coverage_policy_load.as_micros(),
                    timings.coverage_evaluation.as_micros(),
                    timings.sqlite_transaction.as_micros(),
                    timings.connection_acquisition.as_micros(),
                    timings.transaction_acquisition.as_micros(),
                    timings.transaction_setup.as_micros(),
                    timings.max_writer_lock.as_micros(),
                    timings.entry_upsert.as_micros(),
                    timings.ai_task_qualification.as_micros(),
                    timings.record_decisions.as_micros(),
                    timings.fts_bulk_build.as_micros(),
                    timings.wal_checkpoint.as_micros(),
                    timings.metadata_update.as_micros(),
                    timings.metadata_commit.as_micros(),
                    timings.commit.as_micros()
                ));
            }
        }
        if completed {
            Ok(())
        } else {
            Err(GlobalIndexError::ServiceOutcomeUnknown(
                "source operation ownership changed before completion".into(),
            ))
        }
    }

    fn write_batch(&mut self, entries: &[GlobalEntryInput]) -> Result<usize, GlobalIndexError> {
        self.cancellation.check()?;
        #[cfg(windows)]
        let filtered;
        #[cfg(windows)]
        let entries = {
            let is_own = |entry: &GlobalEntryInput| {
                super::windows::fallback::is_database_artifact(
                    std::path::Path::new(&entry.path),
                    self.db.path(),
                )
            };
            if entries.iter().any(is_own) {
                // Never submit our own changes to scope, FTS, or AI. Retire
                // legacy visible rows once, without a write per WAL event.
                let mut retained = Vec::with_capacity(entries.len());
                for entry in entries {
                    if !is_own(entry) {
                        retained.push(entry.clone());
                        continue;
                    }
                    let id = entry.entry_id();
                    if self
                        .db
                        .get_global_entry(&id)?
                        .is_some_and(|row| !row.is_stale)
                    {
                        self.db
                            .mark_global_entry_stale_owned(&id, self.owner(&entry.volume_id)?)
                            .map_err(Self::map_owned_write_error)?;
                    }
                }
                filtered = retained;
                filtered.as_slice()
            } else {
                entries
            }
        };
        if entries.is_empty() {
            return Ok(0);
        }
        let volume_id = entries[0].volume_id.clone();
        let owner = self.owner(&volume_id)?.clone();
        #[cfg(windows)]
        let direct_entries;
        #[cfg(windows)]
        let entries = if self
            .operation_context
            .get(&volume_id)
            .is_some_and(|context| {
                context.kind == SourceOperationKind::Incremental
                    && context.route == SourceOperationRoute::Direct
                    && context.provider == PROVIDER_WINDOWS_MFT_USN
            }) {
            // Unlike the service route, direct USN rows have not yet been
            // opened under the caller's token. Verify before publishing size.
            let mut verified = entries.to_vec();
            let mut revoked = Vec::new();
            verified.retain_mut(|entry| {
                if super::windows::service::visibility::readable(entry) {
                    true
                } else {
                    revoked.push(entry.entry_id());
                    false
                }
            });
            for id in revoked {
                self.mark_entry_stale(&id)?;
            }
            if verified.is_empty() {
                return Ok(0);
            }
            direct_entries = verified;
            direct_entries.as_slice()
        } else {
            entries
        };
        if self.deferred_initial_sources.contains(&volume_id) {
            let (visible, policy_revision, timing) = self
                .db
                .preflight_global_entries_batch_owned(
                    entries,
                    &owner,
                    &mut self
                        .operation_context
                        .get_mut(&volume_id)
                        .ok_or_else(|| {
                            GlobalIndexError::ServiceProtocol(
                                "source context missing during filename preflight".into(),
                            )
                        })?
                        .scope_observation,
                )
                .map_err(Self::map_owned_write_error)?;
            let staging_started = Instant::now();
            let append_result = self.db.filename_search.append_transient_catalog(
                &volume_id,
                &owner.operation_id,
                policy_revision,
                entries,
                &visible,
            );
            let staging_elapsed = staging_started.elapsed();
            self.write_timings
                .entry(volume_id.clone())
                .or_default()
                .record_deferred(timing, staging_elapsed);
            match append_result {
                Ok(()) => {}
                Err("transient_catalog_memory_budget_exceeded") => {
                    self.fallback_initial_sources.insert(volume_id.clone());
                    self.persist_transient_catalog_fallback(&volume_id, &owner)?;
                }
                Err(error) => {
                    return Err(GlobalIndexError::ServiceOutcomeUnknown(error.into()));
                }
            }
            return Ok(entries.len());
        }
        if self.fallback_initial_sources.contains(&volume_id)
            && !self.has_service_mft_metadata(&volume_id)
        {
            let mut enriched = entries.to_vec();
            let metadata_started = Instant::now();
            enrich_initial_mft_metadata(&mut enriched, &self.cancellation)?;
            self.write_timings
                .entry(volume_id.clone())
                .or_default()
                .deferred_metadata += metadata_started.elapsed();
            let (written, timing) = self
                .db
                .upsert_mft_fallback_batch(&enriched, &owner)
                .map_err(Self::map_owned_write_error)?;
            self.write_timings
                .entry(volume_id)
                .or_default()
                .record(timing);
            return Ok(written);
        }
        if self.should_defer_initial_spotlight_fts(&volume_id)
            && !self.initial_fts_bulk_sources.contains(&volume_id)
        {
            let (started, timing) = self
                .db
                .begin_initial_global_source_fts_bulk_build_owned_timed(&owner)
                .map_err(Self::map_owned_write_error)?;
            self.write_timings
                .entry(volume_id.clone())
                .or_default()
                .record_persisted(timing);
            if started {
                self.initial_fts_bulk_sources.insert(volume_id.clone());
            }
        }
        let (written, timing) = if self.fallback_initial_sources.contains(&volume_id) {
            self.db.upsert_mft_fallback_batch(entries, &owner)
        } else {
            self.db
                .upsert_global_entries_batch_owned_timed(entries, &owner)
        }
        .map_err(Self::map_owned_write_error)?;
        self.write_timings
            .entry(volume_id)
            .or_default()
            .record(timing);
        Ok(written)
    }

    fn mark_entry_stale(&mut self, entry_id: &str) -> Result<(), GlobalIndexError> {
        self.cancellation.check()?;
        let owner = self.only_owner()?;
        self.db
            .mark_global_entry_stale_owned(entry_id, owner)
            .map_err(Self::map_owned_write_error)?;
        Ok(())
    }

    fn checkpoint(
        &mut self,
        volume_id: &str,
        journal_id: Option<&str>,
        journal_cursor: Option<&str>,
    ) -> Result<(), GlobalIndexError> {
        #[cfg(windows)]
        if self
            .operation_context
            .get(volume_id)
            .is_some_and(|context| context.pending_rename.is_some())
        {
            return Err(GlobalIndexError::ServiceProtocol(
                "checkpoint during directory reconciliation".into(),
            ));
        }
        let owner = self.owner(volume_id)?.clone();
        self.flush_deferred_initial_mft(volume_id, &owner)?;
        self.cancellation.check()?;
        if !self
            .db
            .update_global_volume_checkpoint_owned(&owner, journal_id, journal_cursor)?
        {
            return Err(GlobalIndexError::ServiceOutcomeUnknown(
                "source checkpoint rejected by owner revision".into(),
            ));
        }
        Ok(())
    }

    fn set_source_state(
        &mut self,
        volume_id: &str,
        status: &str,
        error: Option<&str>,
    ) -> Result<(), GlobalIndexError> {
        let owner = self.owner(volume_id)?;
        if !self
            .db
            .update_global_volume_state_owned(owner, status, error)?
        {
            return Err(GlobalIndexError::ServiceOutcomeUnknown(
                "source state rejected by owner revision".into(),
            ));
        }
        Ok(())
    }

    fn set_source_provider(
        &mut self,
        volume_id: &str,
        provider: &str,
    ) -> Result<(), GlobalIndexError> {
        self.cancellation.check()?;
        let owner = self.owner(volume_id)?;
        if !self
            .db
            .update_global_volume_provider_owned(owner, provider)?
        {
            return Err(GlobalIndexError::ServiceOutcomeUnknown(
                "source provider rejected by owner revision".into(),
            ));
        }
        if let Some(context) = self.operation_context.get_mut(volume_id) {
            context.provider = provider.to_owned();
        }
        Ok(())
    }

    fn resolve_parent_path(
        &mut self,
        volume_id: &str,
        parent_platform_file_id: &str,
    ) -> Result<Option<String>, GlobalIndexError> {
        Ok(self
            .db
            .global_path_by_platform_identity(volume_id, parent_platform_file_id)?)
    }

    #[cfg(windows)]
    fn find_entry_by_id(&mut self, id: &str) -> Result<Option<GlobalEntry>, GlobalIndexError> {
        Ok(self.db.get_global_entry(id)?)
    }

    fn find_entry_by_identity(
        &mut self,
        volume_id: &str,
        platform_file_id: &str,
        parent_platform_file_id: &str,
        name: &str,
    ) -> Result<Option<GlobalEntry>, GlobalIndexError> {
        Ok(self.db.global_entry_by_identity(
            volume_id,
            platform_file_id,
            parent_platform_file_id,
            name,
        )?)
    }

    fn mark_volume_entries_stale(&mut self, volume_id: &str) -> Result<(), GlobalIndexError> {
        self.cancellation.check()?;
        let owner = self.owner(volume_id)?;
        self.db
            .mark_global_entries_stale_for_volume_cancellable(owner, &self.cancellation)
            .map_err(Self::map_owned_write_error)?;
        if self.should_defer_initial_mft(volume_id) {
            self.db
                .filename_search
                .begin_transient_catalog(volume_id, &owner.operation_id);
            self.deferred_initial_sources.insert(volume_id.to_owned());
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) fn run_index(
    provider: Arc<dyn GlobalIndexProvider>,
    db: Database,
    cancel: Arc<AtomicBool>,
    wake: Arc<GlobalIndexWakeSlot>,
) -> Result<(), GlobalIndexError> {
    run_index_with_state(
        provider,
        db,
        cancel,
        wake,
        Arc::new(Mutex::new(CoordinatorState::default())),
    )
}

fn run_index_with_state(
    provider: Arc<dyn GlobalIndexProvider>,
    db: Database,
    cancel: Arc<AtomicBool>,
    wake: Arc<GlobalIndexWakeSlot>,
    state: Arc<Mutex<CoordinatorState>>,
) -> Result<(), GlobalIndexError> {
    let mut previous_topology = None;
    let mut run_cycle = true;
    let mut changed_sources = None;
    let mut next_audit = None;
    while !cancel.load(Ordering::Acquire) {
        if run_cycle {
            // Consume a command/start signal before beginning its immediate
            // catch-up cycle. Any signal arriving after this point remains
            // pending and is delivered by the next wait, including the
            // catch-up-to-idle boundary.
            if changed_sources.is_none() {
                let _ = wake.wait(&cancel, Some(Duration::ZERO));
            }
            super::qa_trace::record("coordinator_cycle");
            let mut cycle_topology = previous_topology.clone();
            match run_index_cycle_with_topology(
                provider.as_ref(),
                &db,
                &cancel,
                &wake,
                &mut cycle_topology,
                &state,
                changed_sources.as_ref(),
            ) {
                Ok(topology) => {
                    previous_topology = Some(topology);
                }
                Err(error) if sqlite_contention_kind(&error).is_some() => {
                    let kind = sqlite_contention_kind(&error).expect("matched SQLite contention");
                    if let Ok(mut state) = state.lock() {
                        state.transient_busy_status = Some(TransientBusyStatus::Database);
                        state.transient_busy_source = None;
                    }
                    eprintln!(
                        "Global Index cycle deferred after SQLite {kind:?}; no immediate retry scheduled: {error}"
                    );
                    // Keep the topology snapshot collected before the failed
                    // database write. It prevents an unchanged topology audit
                    // from replaying this cycle, while still allowing a later
                    // topology change to wake one owner-fenced cycle.
                    previous_topology = cycle_topology;
                }
                Err(error) => return Err(error),
            }
            if cancel.load(Ordering::Acquire) {
                break;
            }
            // A steady stream from one drive must not postpone the safety
            // audit of the remaining drives or their failed watchers.
            if changed_sources.take().is_none() {
                next_audit = provider
                    .topology_audit_interval()
                    .map(|delay| Instant::now() + delay);
            }
        }

        super::qa_trace::record("coordinator_wait");
        let timeout = next_audit.map(|deadline| deadline.saturating_duration_since(Instant::now()));
        let signal = if timeout == Some(Duration::ZERO) {
            GlobalIndexWaitResult::TimedOut
        } else {
            wake.wait(&cancel, timeout)
        };
        match signal {
            GlobalIndexWaitResult::ChangedSources(ids) => {
                changed_sources = Some(ids);
                run_cycle = true;
            }
            GlobalIndexWaitResult::Notified(_) => {
                run_cycle = true;
            }
            GlobalIndexWaitResult::Cancelled | GlobalIndexWaitResult::Shutdown => break,
            GlobalIndexWaitResult::TimedOut => {
                // A source whose change watcher never started is degraded, not
                // ready: its results would silently freeze. Keep a bounded poll
                // fallback alive on this low-frequency tick (the ingest path is
                // an incremental USN delta, not a full MFT rescan) until the
                // watcher recovers and the source returns to `ready`.
                let degraded = db
                    .has_watcher_unavailable_sources()
                    .unwrap_or_else(|error| {
                        eprintln!("Global Index watcher degradation probe failed: {error}");
                        false
                    });
                match provider.audit_source_topology() {
                    Ok(Some(discovered)) => {
                        let current_topology = topology_signature(&discovered);
                        let topology_changed =
                            previous_topology.as_ref() != Some(&current_topology);
                        run_cycle = topology_changed || degraded;
                        if run_cycle {
                            wake.notify(GlobalIndexWakeReason::SourceTopology);
                            previous_topology = Some(current_topology);
                        }
                    }
                    Ok(None) => run_cycle = degraded,
                    Err(error) => {
                        eprintln!("Global Index topology audit failed: {error}");
                        run_cycle = degraded;
                    }
                }
                next_audit = provider
                    .topology_audit_interval()
                    .map(|delay| Instant::now() + delay);
            }
        }
    }
    Ok(())
}

#[cfg(all(windows, feature = "native-qa"))]
pub(crate) fn run_service_recovery_qa_cycle(
    provider: &dyn GlobalIndexProvider,
    db: &Database,
) -> Result<(), GlobalIndexError> {
    run_index_cycle(
        provider,
        db,
        &Arc::new(AtomicBool::new(false)),
        &GlobalIndexWakeSlot::default(),
    )
    .map(|_| ())
}

type SourceTopologySignature = Vec<(String, String, String, String, String, String, bool)>;

#[cfg(any(test, all(windows, feature = "native-qa")))]
fn run_index_cycle(
    provider: &dyn GlobalIndexProvider,
    db: &Database,
    cancel: &Arc<AtomicBool>,
    wake: &GlobalIndexWakeSlot,
) -> Result<SourceTopologySignature, GlobalIndexError> {
    let mut discovered_topology = None;
    run_index_cycle_with_topology(
        provider,
        db,
        cancel,
        wake,
        &mut discovered_topology,
        &Mutex::new(CoordinatorState::default()),
        None,
    )
}

// Watcher hints identify work, never authority. Read fresh consent and
// checkpoint values and verify the live volume before trusting a scoped
// wake. Topology uncertainty falls back to normal global discovery.
fn changed_mft_volumes(
    db: &Database,
    changed: &HashSet<String>,
    topology: &SourceTopologySignature,
) -> Result<Option<Vec<GlobalVolume>>, GlobalIndexError> {
    let mut volumes = Vec::with_capacity(changed.len());
    for id in changed {
        let Some(volume) = db.get_global_volume(id)? else {
            return Ok(None);
        };
        if !volume.enabled || volume.scope_authorization_state != SCOPE_AUTHORIZATION_AUTHORIZED {
            continue;
        }
        if volume.platform != "windows"
            || volume.provider != PROVIDER_WINDOWS_MFT_USN
            || !topology
                .iter()
                .any(|(old_id, stable, mount, fs, kind, provider, _)| {
                    old_id == id
                        && stable == &volume.stable_volume_id
                        && mount == &volume.mount_path
                        && fs.eq_ignore_ascii_case(&volume.filesystem_type)
                        && kind.eq_ignore_ascii_case(&volume.drive_kind)
                        && provider == &volume.provider
                })
            || !super::coverage::source_identity_current(&volume)
        {
            return Ok(None);
        }
        volumes.push(volume);
    }
    volumes.sort_by(|left, right| left.mount_path.cmp(&right.mount_path));
    Ok(Some(volumes))
}

fn discover_index_sources(
    provider: &dyn GlobalIndexProvider,
    db: &Database,
    discovered_topology: &mut Option<SourceTopologySignature>,
) -> Result<(SourceTopologySignature, Vec<GlobalSourceDescriptor>), GlobalIndexError> {
    let discovered = provider.discover_sources()?;
    let topology = topology_signature(&discovered);
    *discovered_topology = Some(topology.clone());
    for source in &discovered {
        let existing = db.get_global_volume(&source.volume.id)?;
        let legacy_recursive_fallback_needs_rebuild = existing.as_ref().is_some_and(|current| {
            current.provider == PROVIDER_WINDOWS_RECURSIVE_FALLBACK
                && source.volume.provider == PROVIDER_WINDOWS_MFT_USN
                && (current.platform != "windows"
                    || current.scope_authorization_state == SCOPE_AUTHORIZATION_AUTHORIZED)
        });
        provider.update_source_lifecycle(&source.volume.id, &mut || {
            // Compare the durable revision, not the unapproved discovery
            // snapshot: ordinary rediscovery must keep healthy watchers alive.
            let before = db.global_index_operation_state(&source.volume.id)?;
            db.upsert_global_volume(&source.volume)?;
            let after = db.global_index_operation_state(&source.volume.id)?;
            Ok(before.as_ref().map(|state| state.revision)
                != after.as_ref().map(|state| state.revision))
        })?;
        if legacy_recursive_fallback_needs_rebuild {
            let error = existing
                .as_ref()
                .and_then(|current| current.last_error.as_deref())
                .unwrap_or("legacy recursive fallback requires native MFT rebuild");
            db.update_global_volume_state_if_unowned(
                &source.volume.id,
                INDEX_STATUS_REBUILD_REQUIRED,
                Some(error),
            )?;
        }
        if source.volume.provider == PROVIDER_WINDOWS_UNSUPPORTED {
            let message = source
                .volume
                .last_error
                .as_deref()
                .unwrap_or("windows_global_index_native_provider_unsupported");
            let current = db.get_global_volume(&source.volume.id)?;
            if current.as_ref().is_none_or(|current| {
                current.index_status != INDEX_STATUS_UNAVAILABLE
                    || current.last_error.as_deref() != Some(message)
            }) {
                db.update_global_volume_state_if_unowned(
                    &source.volume.id,
                    INDEX_STATUS_UNAVAILABLE,
                    Some(message),
                )?;
            }
        }
    }
    Ok((topology, discovered))
}

fn run_index_cycle_with_topology(
    provider: &dyn GlobalIndexProvider,
    db: &Database,
    cancel: &Arc<AtomicBool>,
    wake: &GlobalIndexWakeSlot,
    discovered_topology: &mut Option<SourceTopologySignature>,
    state: &Mutex<CoordinatorState>,
    changed_sources: Option<&HashSet<String>>,
) -> Result<SourceTopologySignature, GlobalIndexError> {
    let scoped = match (changed_sources, discovered_topology.as_ref()) {
        (Some(ids), Some(topology)) => {
            changed_mft_volumes(db, ids, topology)?.map(|volumes| (topology.clone(), volumes))
        }
        _ => None,
    };
    let global = scoped.is_none();
    let (topology, discovered, volumes) = if let Some((topology, volumes)) = scoped {
        let discovered = volumes
            .iter()
            .cloned()
            .map(|volume| GlobalSourceDescriptor { volume })
            .collect();
        (topology, discovered, volumes)
    } else {
        let (topology, discovered) = discover_index_sources(provider, db, discovered_topology)?;
        (topology, discovered, db.list_global_volumes()?)
    };
    let discovered_by_id = discovered
        .into_iter()
        .map(|source| (source.volume.id.clone(), source))
        .collect::<HashMap<_, _>>();
    let mut sink = DatabaseIndexSink::new(db.clone(), Some(state));
    for volume in volumes {
        if cancel.load(Ordering::Acquire) {
            break;
        }
        if !volume.enabled {
            continue;
        }
        if volume.platform == "windows"
            && volume.scope_authorization_state != SCOPE_AUTHORIZATION_AUTHORIZED
        {
            continue;
        }
        let Some(discovered_source) = discovered_by_id.get(&volume.id) else {
            if matches!(volume.platform.as_str(), "windows" | "macos") {
                let replaced = volume.platform == "windows"
                    && discovered_by_id.values().any(|source| {
                        source
                            .volume
                            .mount_path
                            .eq_ignore_ascii_case(&volume.mount_path)
                    });
                provider.update_source_lifecycle(&volume.id, &mut || {
                    db.invalidate_missing_global_index_source(&volume.id, replaced)?;
                    Ok(true)
                })?;
            }
            if volume.index_status != INDEX_STATUS_UNAVAILABLE
                || volume.last_error.as_deref() != Some("global_index_source_unavailable")
            {
                db.update_global_volume_state_if_unowned(
                    &volume.id,
                    INDEX_STATUS_UNAVAILABLE,
                    Some("global_index_source_unavailable"),
                )?;
            }
            continue;
        };
        if discovered_source.volume.provider == PROVIDER_WINDOWS_UNSUPPORTED {
            continue;
        }
        let source_reappeared = volume.index_status == INDEX_STATUS_UNAVAILABLE
            && volume.last_error.as_deref() == Some("global_index_source_unavailable");
        let mut source = discovered_source.clone();
        source.volume.enabled = volume.enabled;
        source.volume.scope_authorization_state = volume.scope_authorization_state.clone();
        source.volume.index_status = volume.index_status.clone();
        source.volume.last_error = volume.last_error.clone();
        source.volume.journal_id = volume.journal_id.clone();
        source.volume.journal_cursor = volume.journal_cursor.clone();
        source.volume.last_full_index_at = volume.last_full_index_at;
        source.volume.last_incremental_sync_at = volume.last_incremental_sync_at;
        source.volume.entry_count = volume.entry_count;
        source.volume.created_at = volume.created_at;
        let operation_state = db
            .global_index_operation_state(&volume.id)?
            .ok_or_else(|| GlobalIndexError::Provider("source operation state missing".into()))?;
        let is_rebuild = operation_state.rebuild_pending()
            || volume.index_status == INDEX_STATUS_REBUILD_REQUIRED
            // Recovery for pre-intent automatic MFT rebuilds. The existing
            // claim still has to fence any outstanding owner before writing.
            || (volume.platform == "windows"
                && volume.provider == PROVIDER_WINDOWS_MFT_USN
                && (operation_state.operation_kind.as_deref() == Some("rebuild")
                    || (volume.index_status == INDEX_STATUS_PAUSED
                        && volume.last_full_index_at.is_some()
                        && volume.entry_count == 0
                        && db.has_retired_mft_baseline(&volume.id)?)));
        let is_initial = volume.last_full_index_at.is_none() || source_reappeared;
        let operation_kind = if is_rebuild {
            SourceOperationKind::Rebuild
        } else if is_initial {
            SourceOperationKind::Initial
        } else {
            SourceOperationKind::Incremental
        };
        let use_background_admission =
            is_rebuild || is_initial || provider.requires_background_admission(&source);
        let cancellation = Arc::new(SourceCancellation::default());
        {
            let mut state = state.lock().map_err(|_| {
                GlobalIndexError::Provider("coordinator state lock poisoned".into())
            })?;
            if cancel.load(Ordering::Acquire) {
                break;
            }
            state.active_source = Some((volume.id.clone(), cancellation.clone()));
        }
        sink.cancellation = cancellation.clone();
        let result = if use_background_admission {
            run_with_background_admission(
                provider,
                &source,
                &mut sink,
                &cancellation.flag,
                is_initial,
                is_rebuild,
                operation_kind,
            )
        } else {
            match admit_coordinator_operation(provider, &source, &mut sink, operation_kind) {
                Ok(()) => run_provider_operation(
                    provider,
                    &source,
                    &mut sink,
                    &cancellation.flag,
                    is_initial,
                    is_rebuild,
                ),
                Err(error) => Err(error),
            }
        };
        if let Ok(mut state) = state.lock() {
            state.active_source = None;
        }
        // A new rejection must stay visible even when another volume starts
        // a long operation in the same cycle.
        if let Some(busy) = result
            .as_ref()
            .err()
            .and_then(TransientBusyStatus::from_error)
        {
            sink.previous_cycle_state = None;
            if let Ok(mut state) = state.lock() {
                state.transient_busy_status = Some(busy);
                state.transient_busy_source = Some(volume.id.clone());
            }
        }
        if !sink.source_operation_admitted(&volume.id) {
            if matches!(result, Err(GlobalIndexError::Paused)) && cancel.load(Ordering::Acquire) {
                break;
            }
            // A rejected request or local owner conflict cannot change
            // durable source health or advance a checkpoint.
            continue;
        }
        match result {
            Ok(()) => {
                let now = unix_now();
                let current = db.get_global_volume(&volume.id)?;
                let current_status = current.as_ref().map(|source| source.index_status.as_str());
                // Admission resets health to indexing/syncing. Any current
                // degraded state was reported by this operation, even if the
                // previous cycle reported the same degradation. Watcher health
                // is not persistent: a successful later cycle can become Ready.
                let operation_reported_degraded =
                    current_status.filter(|status| is_degraded_index_status(status));
                let prior_degraded = (!source_reappeared
                    && !(is_rebuild && volume.index_status == INDEX_STATUS_REBUILD_REQUIRED)
                    && retain_prior_degradation(&volume, current_status))
                .then_some(volume.index_status.as_str());
                let degraded_status = operation_reported_degraded.or(prior_degraded);
                let preserved_error = degraded_status.and_then(|_| {
                    current
                        .as_ref()
                        .and_then(|current| current.last_error.as_deref())
                        .or(volume.last_error.as_deref())
                });
                finish_coordinator_source_operation(
                    &mut sink,
                    &volume.id,
                    if cancel.load(Ordering::Acquire) || cancellation.is_cancelled() {
                        INDEX_STATUS_PAUSED
                    } else if let Some(status) = degraded_status {
                        status
                    } else {
                        INDEX_STATUS_READY
                    },
                    preserved_error,
                    if volume.last_full_index_at.is_some() && !source_reappeared && !is_rebuild {
                        None
                    } else {
                        Some(now)
                    },
                    Some(now),
                    is_rebuild && !cancel.load(Ordering::Acquire) && !cancellation.is_cancelled(),
                )?;
            }
            Err(GlobalIndexError::Paused) => {
                finish_coordinator_source_operation(
                    &mut sink,
                    &volume.id,
                    INDEX_STATUS_PAUSED,
                    None,
                    None,
                    None,
                    false,
                )?;
                if cancel.load(Ordering::Acquire) {
                    break;
                }
            }
            Err(GlobalIndexError::RebuildRequired(message)) => {
                finish_coordinator_source_operation(
                    &mut sink,
                    &volume.id,
                    INDEX_STATUS_REBUILD_REQUIRED,
                    Some(&message),
                    None,
                    None,
                    false,
                )?;
                if !is_rebuild {
                    wake.notify(GlobalIndexWakeReason::RecoveryRequired);
                }
            }
            Err(GlobalIndexError::ServiceBusy(message)) => {
                finish_coordinator_source_operation(
                    &mut sink,
                    &volume.id,
                    INDEX_STATUS_SERVICE_BUSY,
                    Some(&message),
                    None,
                    None,
                    false,
                )?;
            }
            Err(GlobalIndexError::SourceBusy(_)) => {
                sink.mark_source_operation_unknown(&volume.id)?;
            }
            Err(
                GlobalIndexError::ServiceProtocol(_) | GlobalIndexError::ServiceOutcomeUnknown(_),
            ) => {
                sink.mark_source_operation_unknown(&volume.id)?;
            }
            Err(error) => {
                let current = db.get_global_volume(&volume.id)?;
                let current_status = current
                    .as_ref()
                    .map(|current| current.index_status.as_str());
                let was_rebuild_required = volume.index_status == INDEX_STATUS_REBUILD_REQUIRED;
                let preserved_status =
                    current_status.filter(|status| is_degraded_index_status(status));
                let status = if sqlite_contention_kind(&error).is_some() {
                    source_error_status(&error).to_string()
                } else {
                    preserved_status
                        .map(str::to_string)
                        .unwrap_or_else(|| source_error_status(&error).to_string())
                };
                finish_coordinator_source_operation(
                    &mut sink,
                    &volume.id,
                    &status,
                    Some(&error.to_string()),
                    None,
                    None,
                    false,
                )?;
                if !was_rebuild_required && current_status == Some(INDEX_STATUS_REBUILD_REQUIRED) {
                    wake.notify(GlobalIndexWakeReason::RecoveryRequired);
                }
            }
        }
    }
    // Only a full cycle can retire a diagnostic for a source no longer eligible.
    if global {
        sink.clear_previous_busy_status(None);
    }
    Ok(topology)
}

// A concurrent disable/capability change can fence an admitted operation after
// the provider has returned. Keep the newer durable state and continue other
// sources; the sink has already dropped the stale local owner. Database failures
// still propagate through the existing contention/error policy.
fn finish_coordinator_source_operation(
    sink: &mut DatabaseIndexSink<'_>,
    volume_id: &str,
    status: &str,
    error: Option<&str>,
    full_index_at: Option<i64>,
    incremental_sync_at: Option<i64>,
    complete_rebuild_intent: bool,
) -> Result<(), GlobalIndexError> {
    match sink.finish_source_operation(
        volume_id,
        status,
        error,
        full_index_at,
        incremental_sync_at,
        complete_rebuild_intent,
    ) {
        Err(GlobalIndexError::ServiceOutcomeUnknown(_)) => Ok(()),
        result => result,
    }
}

#[cfg(test)]
pub(crate) fn run_index_cycle_for_test(
    provider: &dyn GlobalIndexProvider,
    db: &Database,
    cancel: &Arc<AtomicBool>,
    wake: &GlobalIndexWakeSlot,
) -> Result<(), GlobalIndexError> {
    run_index_cycle(provider, db, cancel, wake).map(|_| ())
}

fn run_provider_operation(
    provider: &dyn GlobalIndexProvider,
    source: &GlobalSourceDescriptor,
    sink: &mut dyn GlobalIndexSink,
    cancel: &AtomicBool,
    initial: bool,
    rebuild: bool,
) -> Result<(), GlobalIndexError> {
    if rebuild {
        provider.rebuild(source, sink, cancel)
    } else if initial {
        provider.start_initial_index(source, sink, cancel)
    } else {
        provider.resume_incremental_sync(source, sink, cancel)
    }
}

fn admit_coordinator_operation(
    provider: &dyn GlobalIndexProvider,
    source: &GlobalSourceDescriptor,
    sink: &mut dyn GlobalIndexSink,
    kind: SourceOperationKind,
) -> Result<(), GlobalIndexError> {
    if provider.has_external_source_operation_admission() {
        return Ok(());
    }
    sink.admit_source_operation(
        &source.volume,
        &uuid::Uuid::new_v4().to_string(),
        kind,
        SourceOperationRoute::Coordinator,
    )
}

fn source_error_status(error: &GlobalIndexError) -> &'static str {
    match error {
        GlobalIndexError::Paused => INDEX_STATUS_PAUSED,
        GlobalIndexError::RebuildRequired(_) => INDEX_STATUS_REBUILD_REQUIRED,
        GlobalIndexError::PermissionRequired(_) => INDEX_STATUS_PERMISSION_REQUIRED,
        GlobalIndexError::WindowsIo(5 | 1314) => INDEX_STATUS_PERMISSION_REQUIRED,
        GlobalIndexError::ServiceBusy(_) => INDEX_STATUS_SERVICE_BUSY,
        GlobalIndexError::Provider(message)
            if message.starts_with("macos_watcher_cleanup_pending") =>
        {
            INDEX_STATUS_WATCHER_UNAVAILABLE
        }
        error if sqlite_contention_kind(error).is_some() => INDEX_STATUS_DATABASE_BUSY,
        _ => INDEX_STATUS_ERROR,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SqliteContentionKind {
    Busy,
    BusySnapshot,
    Locked,
}

/// Classify only real SQLite result codes. Provider diagnostics, Service
/// request contention, and transport/protocol errors remain separate classes.
pub(crate) fn sqlite_contention_kind(error: &GlobalIndexError) -> Option<SqliteContentionKind> {
    if matches!(error, GlobalIndexError::DatabaseBusy(_)) {
        return Some(SqliteContentionKind::Busy);
    }
    let GlobalIndexError::Database(DbError::Sqlite(rusqlite::Error::SqliteFailure(code, _))) =
        error
    else {
        return None;
    };

    if code.extended_code == rusqlite::ffi::SQLITE_BUSY_SNAPSHOT {
        Some(SqliteContentionKind::BusySnapshot)
    } else if code.code == rusqlite::ErrorCode::DatabaseBusy {
        Some(SqliteContentionKind::Busy)
    } else if code.code == rusqlite::ErrorCode::DatabaseLocked {
        Some(SqliteContentionKind::Locked)
    } else {
        None
    }
}

fn run_with_background_admission(
    provider: &dyn GlobalIndexProvider,
    source: &GlobalSourceDescriptor,
    sink: &mut dyn GlobalIndexSink,
    cancel: &Arc<AtomicBool>,
    initial: bool,
    rebuild: bool,
    operation_kind: SourceOperationKind,
) -> Result<(), GlobalIndexError> {
    let request = WorkRequest::new(
        format!("global-index:{}", source.volume.id),
        WorkClass::Background,
        ResourceHints::cpu_io(1, 1),
    )
    .with_coalesce_key(format!("global-index:{}", source.volume.id))
    .with_cancellation(CancellationToken::from_flag(cancel.clone()));
    let _lease = WorkScheduler::global()
        .acquire_with_backpressure(request)
        .map_err(|error| {
            if matches!(error, crate::scheduler::AcquireError::Cancelled)
                && cancel.load(Ordering::Acquire)
            {
                GlobalIndexError::Paused
            } else {
                GlobalIndexError::Provider(format!("background admission failed: {error}"))
            }
        })?;
    if rebuild {
        super::qa_trace::record("windows_recovery_rebuild_admitted");
    }
    admit_coordinator_operation(provider, source, sink, operation_kind)?;
    let _qos = scope_thread_qos(WorkClass::Background);
    run_provider_operation(provider, source, sink, cancel, initial, rebuild)
}

fn topology_signature(sources: &[GlobalSourceDescriptor]) -> SourceTopologySignature {
    let mut signature = sources
        .iter()
        .map(|source| {
            (
                source.volume.id.clone(),
                source.volume.stable_volume_id.clone(),
                source.volume.mount_path.clone(),
                source.volume.filesystem_type.to_ascii_lowercase(),
                source.volume.drive_kind.to_ascii_lowercase(),
                source.volume.provider.clone(),
                source.volume.enabled,
            )
        })
        .collect::<Vec<_>>();
    signature.sort();
    signature
}

fn is_degraded_index_status(status: &str) -> bool {
    matches!(
        status,
        INDEX_STATUS_PERMISSION_REQUIRED
            | INDEX_STATUS_WATCHER_UNAVAILABLE
            | INDEX_STATUS_REBUILD_REQUIRED
            | INDEX_STATUS_SPOTLIGHT_UNAVAILABLE
            | INDEX_STATUS_SPOTLIGHT_NOT_INDEXED
            | INDEX_STATUS_SPOTLIGHT_EXTERNAL_NOT_INDEXED
            | INDEX_STATUS_FSEVENTS_UNAVAILABLE
            | INDEX_STATUS_UNAVAILABLE
    )
}

fn retain_prior_degradation(volume: &GlobalVolume, current_status: Option<&str>) -> bool {
    // Admission replaces the prior state with indexing/syncing. Only a
    // positive Spotlight collection under this owner writes Ready. A no-op
    // incremental cycle is not evidence that prior restrictions were lifted.
    let confirmed_recovery = volume.platform == "macos"
        && volume
            .provider
            .split('+')
            .any(|p| p == PROVIDER_MACOS_SPOTLIGHT)
        && current_status == Some(INDEX_STATUS_READY);
    !confirmed_recovery && is_persistent_degraded_index_status(&volume.index_status)
}

fn is_persistent_degraded_index_status(status: &str) -> bool {
    matches!(
        status,
        INDEX_STATUS_PERMISSION_REQUIRED
            | INDEX_STATUS_SPOTLIGHT_UNAVAILABLE
            | INDEX_STATUS_SPOTLIGHT_NOT_INDEXED
            | INDEX_STATUS_SPOTLIGHT_EXTERNAL_NOT_INDEXED
            | INDEX_STATUS_FSEVENTS_UNAVAILABLE
    )
}

fn platform_provider(
    wake: Arc<GlobalIndexWakeSlot>,
    database_path: PathBuf,
) -> Box<dyn GlobalIndexProvider> {
    #[cfg(target_os = "windows")]
    {
        Box::new(
            crate::global_index::windows::WindowsGlobalIndexProvider::with_wake(
                wake,
                database_path,
            ),
        )
    }
    #[cfg(all(not(target_os = "windows"), target_os = "macos"))]
    {
        let _ = database_path;
        Box::new(crate::global_index::macos::MacosVolumeProvider::with_wake(
            wake,
        ))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (wake, database_path);
        Box::new(RecursiveFallbackProvider::new())
    }
}

pub struct RecursiveFallbackProvider {
    stopped: AtomicBool,
}

impl RecursiveFallbackProvider {
    pub fn new() -> Self {
        Self {
            stopped: AtomicBool::new(false),
        }
    }
}

impl Default for RecursiveFallbackProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl GlobalIndexProvider for RecursiveFallbackProvider {
    fn discover_sources(&self) -> Result<Vec<GlobalSourceDescriptor>, GlobalIndexError> {
        let root = if cfg!(windows) {
            PathBuf::from("C:\\")
        } else {
            PathBuf::from("/")
        };
        let mount_path = root.to_string_lossy().into_owned();
        let stable_volume_id = format!("{}-root", std::env::consts::OS);
        let now = unix_now();
        Ok(vec![GlobalSourceDescriptor {
            volume: GlobalVolume {
                id: format!("gv_{}", blake3::hash(stable_volume_id.as_bytes()).to_hex()),
                platform: std::env::consts::OS.to_string(),
                stable_volume_id,
                display_name: mount_path.clone(),
                mount_path,
                filesystem_type: "unknown".to_string(),
                drive_kind: "fixed".to_string(),
                enabled: true,
                scope_authorization_state: "authorized".to_string(),
                provider: PROVIDER_RECURSIVE_FALLBACK.to_string(),
                index_status: INDEX_STATUS_DISCOVERED.to_string(),
                last_error: None,
                journal_id: None,
                journal_cursor: None,
                last_full_index_at: None,
                last_incremental_sync_at: None,
                entry_count: 0,
                created_at: now,
                updated_at: now,
            },
        }])
    }

    fn start_initial_index(
        &self,
        source: &GlobalSourceDescriptor,
        sink: &mut dyn GlobalIndexSink,
        cancel: &AtomicBool,
    ) -> Result<(), GlobalIndexError> {
        self.stopped.store(false, Ordering::Release);
        walk_directory(source, sink, cancel, &self.stopped)
    }

    fn resume_incremental_sync(
        &self,
        source: &GlobalSourceDescriptor,
        sink: &mut dyn GlobalIndexSink,
        cancel: &AtomicBool,
    ) -> Result<(), GlobalIndexError> {
        // Recursive fallback has no durable journal.  A reconciliation scan is
        // explicit in the provider status and is kept separate from MFT/USN.
        self.start_initial_index(source, sink, cancel)
    }

    fn pause(&self) -> Result<(), GlobalIndexError> {
        self.stopped.store(true, Ordering::Release);
        Ok(())
    }

    fn status(&self) -> Result<String, GlobalIndexError> {
        Ok(PROVIDER_RECURSIVE_FALLBACK.to_string())
    }

    fn shutdown(&self) -> Result<(), GlobalIndexError> {
        self.stopped.store(true, Ordering::Release);
        Ok(())
    }
}

// One recursive walker. Metadata failures keep the source degraded. A
// partial enumeration cannot authorize stale cleanup as complete coverage.
fn walk_directory(
    source: &GlobalSourceDescriptor,
    sink: &mut dyn GlobalIndexSink,
    cancel: &AtomicBool,
    stopped: &AtomicBool,
) -> Result<(), GlobalIndexError> {
    let check = || {
        if cancel.load(Ordering::Acquire) || stopped.load(Ordering::Acquire) {
            Err(GlobalIndexError::Paused)
        } else {
            Ok(())
        }
    };
    check()?;
    let volume = &source.volume;
    let root = Path::new(&volume.mount_path);
    let observe = |path: &Path| {
        GlobalEntryInput::from_fallback_path(&volume.id, path, PROVIDER_RECURSIVE_FALLBACK)
    };
    if !observe(root).is_ok_and(|entry| entry.is_directory) {
        return Err(GlobalIndexError::PermissionRequired(
            "global_index_root_unavailable".into(),
        ));
    }
    let mut stack = vec![fs::read_dir(root)
        .map_err(|error| GlobalIndexError::PermissionRequired(error.to_string()))?];
    let mut batch = Vec::with_capacity(512);
    let mut skipped = 0usize;
    while let Some(dir) = stack.last_mut() {
        check()?;
        let Some(item) = dir.next() else {
            stack.pop();
            continue;
        };
        let Ok(item) = item else {
            skipped += 1;
            continue;
        };
        let path = item.path();
        let Ok(input) = observe(&path) else {
            skipped += 1;
            continue;
        };
        if input.is_directory {
            if stack.len() >= 256 {
                skipped += 1;
            } else {
                match fs::read_dir(&path) {
                    Ok(children) => stack.push(children),
                    Err(_) => skipped += 1,
                }
            }
        }
        batch.push(input);
        if batch.len() >= 512 {
            check()?;
            sink.write_batch(&batch)?;
            batch.clear();
        }
    }
    check()?;
    if !batch.is_empty() {
        sink.write_batch(&batch)?;
    }
    check()?;
    if skipped != 0 {
        sink.set_source_state(
            &volume.id,
            INDEX_STATUS_PERMISSION_REQUIRED,
            Some(&format!(
                "recursive fallback skipped {skipped} inaccessible entries"
            )),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc::{sync_channel, SyncSender};
    use std::time::Instant;

    static TEST_DATABASE_COUNTER: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn initial_mft_persist_batch_scales_with_source_size_and_honors_override() {
        assert_eq!(
            initial_mft_persist_batch_size_for_count(100_000, None),
            4_096
        );
        assert_eq!(
            initial_mft_persist_batch_size_for_count(1_000_000, None),
            8_192
        );
        assert_eq!(
            initial_mft_persist_batch_size_for_count(1_000_000, Some(4_096)),
            4_096
        );
        assert_eq!(
            initial_mft_persist_batch_size_for_count(100_000, Some(128)),
            4_096,
            "unsupported overrides use the source-size default"
        );
    }

    #[test]
    fn database_and_service_busy_keep_distinct_index_statuses() {
        let database_busy =
            GlobalIndexError::Database(DbError::Sqlite(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                None,
            )));
        let service_busy = GlobalIndexError::ServiceBusy("database is locked".into());

        assert_eq!(
            source_error_status(&database_busy),
            INDEX_STATUS_DATABASE_BUSY
        );
        assert_eq!(
            source_error_status(&service_busy),
            INDEX_STATUS_SERVICE_BUSY
        );
        assert_eq!(
            sqlite_contention_kind(&service_busy),
            None,
            "service contention must not be inferred from message text"
        );
    }

    #[test]
    fn transient_busy_status_is_visible_without_mutating_durable_source_health() {
        let path = TestDatabasePath::new();
        let db = Database::open(&path.0).expect("open isolated status database");
        let mut volume = crate::global_index::tests::test_volume();
        volume.index_status = INDEX_STATUS_READY.to_string();
        db.upsert_global_volume(&volume).expect("seed source state");
        let coordinator = GlobalIndexCoordinator::with_provider(
            db.clone(),
            Arc::new(RecursiveFallbackProvider::new()),
            Arc::new(GlobalIndexWakeSlot::default()),
        );

        coordinator
            .state
            .lock()
            .expect("coordinator state lock")
            .transient_busy_status = Some(TransientBusyStatus::Database);
        let database_busy = coordinator
            .status()
            .expect("transient database busy status");
        assert_eq!(database_busy.status, INDEX_STATUS_DATABASE_BUSY);
        assert_eq!(
            database_busy.last_error.as_deref(),
            Some("global_index_database_busy")
        );
        assert!(!database_busy.collection_complete);
        assert_eq!(
            db.get_global_volume(&volume.id)
                .unwrap()
                .unwrap()
                .index_status,
            INDEX_STATUS_READY,
            "transient lock classification must not rewrite source health"
        );

        coordinator
            .state
            .lock()
            .expect("coordinator state lock")
            .transient_busy_status = Some(TransientBusyStatus::Service);
        let service_busy = coordinator.status().expect("transient service busy status");
        assert_eq!(service_busy.status, INDEX_STATUS_SERVICE_BUSY);
        assert_eq!(
            service_busy.last_error.as_deref(),
            Some("global_index_service_busy")
        );

        drop(db);
    }

    #[test]
    fn coverage_change_reports_committed_state_when_provider_lifecycle_release_fails() {
        struct LifecycleFailureProvider(Arc<Mutex<Vec<String>>>);
        impl GlobalIndexProvider for LifecycleFailureProvider {
            fn discover_sources(&self) -> Result<Vec<GlobalSourceDescriptor>, GlobalIndexError> {
                Err(GlobalIndexError::Provider(
                    "controlled discovery stop".into(),
                ))
            }
            fn start_initial_index(
                &self,
                _source: &GlobalSourceDescriptor,
                _sink: &mut dyn GlobalIndexSink,
                _cancel: &AtomicBool,
            ) -> Result<(), GlobalIndexError> {
                Ok(())
            }
            fn resume_incremental_sync(
                &self,
                _source: &GlobalSourceDescriptor,
                _sink: &mut dyn GlobalIndexSink,
                _cancel: &AtomicBool,
            ) -> Result<(), GlobalIndexError> {
                Ok(())
            }
            fn pause(&self) -> Result<(), GlobalIndexError> {
                Ok(())
            }
            fn status(&self) -> Result<String, GlobalIndexError> {
                Ok("controlled".into())
            }
            fn shutdown(&self) -> Result<(), GlobalIndexError> {
                Ok(())
            }
            fn cancel_service_operation(&self, id: &str) -> Result<(), GlobalIndexError> {
                self.0.lock().unwrap().push(id.to_owned());
                Ok(())
            }
            fn update_coverage_lifecycle(
                &self,
                update: &mut dyn FnMut() -> Result<bool, GlobalIndexError>,
            ) -> Result<(), GlobalIndexError> {
                update()?;
                Err(GlobalIndexError::Provider(
                    "controlled lifecycle release failure".into(),
                ))
            }
        }

        let path = TestDatabasePath::new();
        let db = Database::open(&path.0).expect("open isolated coverage database");
        let mut volume = crate::global_index::tests::test_volume();
        volume.enabled = true;
        db.upsert_global_volume(&volume)
            .expect("seed authorized source");
        let cancelled = Arc::new(Mutex::new(Vec::new()));
        let coordinator = GlobalIndexCoordinator::with_provider(
            db.clone(),
            Arc::new(LifecycleFailureProvider(cancelled.clone())),
            Arc::new(GlobalIndexWakeSlot::default()),
        );

        let previous = Arc::new(SourceCancellation::default());
        previous
            .service_operation
            .set("old-coverage".into())
            .unwrap();
        coordinator.state.lock().unwrap().active_source =
            Some((volume.id.clone(), previous.clone()));
        let stale = coordinator.set_coverage_policy(
            0,
            crate::global_index::coverage::CoverageMode::BroadCoverage,
            vec![],
        );
        assert!(stale.is_err());
        assert!(!previous.is_cancelled());
        assert!(cancelled.lock().unwrap().is_empty());

        let error = coordinator
            .set_coverage_policy(
                1,
                crate::global_index::coverage::CoverageMode::BroadCoverage,
                vec![],
            )
            .expect_err("the lifecycle release must be reported after the durable commit");
        assert!(error
            .to_string()
            .contains("global_index_change_committed_recovery_pending"));
        assert!(previous.is_cancelled());
        assert_eq!(*cancelled.lock().unwrap(), ["old-coverage"]);
        coordinator.pause().expect("stop isolated provider worker");

        let snapshot = db.global_index_coverage().expect("read committed policy");
        assert_eq!(snapshot.policy.revision, 2);
        assert_eq!(
            snapshot.policy.mode,
            crate::global_index::coverage::CoverageMode::BroadCoverage
        );
        assert!(snapshot.sources[0].pending);
    }

    struct TestDatabasePath(PathBuf);

    struct TestDirectoryPath(PathBuf);

    impl TestDirectoryPath {
        fn new(path: PathBuf) -> Self {
            fs::create_dir_all(&path).expect("create task-owned test directory");
            Self(path)
        }
    }

    impl Drop for TestDirectoryPath {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    impl TestDatabasePath {
        fn new() -> Self {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join(".tmp-tests")
                .join("zb05-global-index-coordinator");
            fs::create_dir_all(&root).expect("create task-local Global Index test directory");
            let id = TEST_DATABASE_COUNTER.fetch_add(1, Ordering::Relaxed);
            Self(root.join(format!("idle-start-{}-{id}.sqlite3", std::process::id())))
        }
    }

    impl Drop for TestDatabasePath {
        fn drop(&mut self) {
            for suffix in ["", "-wal", "-shm", "-journal"] {
                let mut path = self.0.as_os_str().to_os_string();
                path.push(suffix);
                let _ = fs::remove_file(PathBuf::from(path));
            }
        }
    }

    #[test]
    fn only_confirmed_spotlight_recovery_releases_persistent_degradation() {
        let mut volume = crate::global_index::tests::test_volume();
        volume.platform = "macos".into();
        volume.provider = format!("{PROVIDER_MACOS_SPOTLIGHT}+{PROVIDER_MACOS_FSEVENTS_RECONCILE}");
        for previous in [
            INDEX_STATUS_PERMISSION_REQUIRED,
            INDEX_STATUS_FSEVENTS_UNAVAILABLE,
            INDEX_STATUS_SPOTLIGHT_NOT_INDEXED,
        ] {
            volume.index_status = previous.into();
            assert!(retain_prior_degradation(&volume, None));
            assert!(retain_prior_degradation(
                &volume,
                Some(INDEX_STATUS_SYNCING)
            ));
            assert!(retain_prior_degradation(
                &volume,
                Some(INDEX_STATUS_SPOTLIGHT_UNAVAILABLE)
            ));
            assert!(!retain_prior_degradation(&volume, Some(INDEX_STATUS_READY)));
        }
        volume.platform = "windows".into();
        assert!(retain_prior_degradation(&volume, Some(INDEX_STATUS_READY)));
    }

    struct AuthorizationProbeProvider {
        source: Mutex<GlobalSourceDescriptor>,
        scan_calls: AtomicUsize,
    }

    impl GlobalIndexProvider for AuthorizationProbeProvider {
        fn discover_sources(&self) -> Result<Vec<GlobalSourceDescriptor>, GlobalIndexError> {
            Ok(vec![self.source.lock().unwrap().clone()])
        }

        fn start_initial_index(
            &self,
            _source: &GlobalSourceDescriptor,
            _sink: &mut dyn GlobalIndexSink,
            _cancel: &AtomicBool,
        ) -> Result<(), GlobalIndexError> {
            self.scan_calls.fetch_add(1, Ordering::AcqRel);
            Ok(())
        }

        fn resume_incremental_sync(
            &self,
            source: &GlobalSourceDescriptor,
            sink: &mut dyn GlobalIndexSink,
            cancel: &AtomicBool,
        ) -> Result<(), GlobalIndexError> {
            self.start_initial_index(source, sink, cancel)
        }

        fn pause(&self) -> Result<(), GlobalIndexError> {
            Ok(())
        }

        fn status(&self) -> Result<String, GlobalIndexError> {
            Ok(PROVIDER_WINDOWS_MFT_USN.into())
        }

        fn shutdown(&self) -> Result<(), GlobalIndexError> {
            Ok(())
        }
    }

    #[test]
    fn schema44_legacy_recursive_fallback_can_be_reconfirmed_without_losing_data() {
        let path = TestDatabasePath::new();
        let db = Database::open(&path.0).expect("create isolated historical fixture");
        let mut legacy = crate::global_index::tests::test_volume();
        legacy.stable_volume_id = "volume-guid-schema44".into();
        // Match the production Windows identity mapping: a legacy fallback
        // row and a fresh native discovery for the same volume keep the same
        // stable id, even though their provider differs.
        legacy.id = format!(
            "gv_{}",
            blake3::hash(legacy.stable_volume_id.as_bytes()).to_hex()
        );
        legacy.display_name = "Legacy test volume".into();
        legacy.mount_path = r"Z:\".into();
        legacy.enabled = true;
        legacy.scope_authorization_state = SCOPE_AUTHORIZATION_AUTHORIZED.into();
        legacy.provider = PROVIDER_WINDOWS_RECURSIVE_FALLBACK.into();
        legacy.index_status = INDEX_STATUS_READY.into();
        legacy.last_error = Some("historical fallback diagnostic".into());
        legacy.journal_id = Some("44".into());
        legacy.journal_cursor = Some("9001".into());
        legacy.last_full_index_at = Some(111);
        legacy.last_incremental_sync_at = Some(222);
        // The source-stat triggers derive this field from persisted entries.
        // Start the fixture empty before inserting its one historical row.
        legacy.entry_count = 0;
        db.upsert_global_volume(&legacy)
            .expect("seed legacy fallback source");
        db.upsert_global_entries_batch(&[GlobalEntryInput {
            volume_id: legacy.id.clone(),
            platform_file_id: "frn-schema44-1".into(),
            parent_platform_file_id: "frn-schema44-root".into(),
            name: "kept.txt".into(),
            path: r"Z:\kept.txt".into(),
            extension: "txt".into(),
            is_directory: false,
            size: 42,
            created_at_fs: Some(3),
            modified_at_fs: Some(5),
            file_attributes: 0,
            is_hidden: false,
            is_system: false,
            source_provider: PROVIDER_WINDOWS_RECURSIVE_FALLBACK.into(),
            last_seen_at: 7,
        }])
        .expect("seed historical index row");
        let history = db.conn().expect("open isolated history connection");
        let entry_id = history
            .query_row(
                "SELECT id FROM global_entries WHERE volume_id=?1 AND name='kept.txt'",
                [&legacy.id],
                |row| row.get::<_, String>(0),
            )
            .expect("read seeded entry id");
        history
            .execute(
                "INSERT INTO managed_scopes (id,path,global_entry_id,allow_cloud_ai,created_at,updated_at) VALUES ('scope-schema44','Z:\\Managed',?1,1,1,2)",
                [&entry_id],
            )
            .expect("seed managed scope history");
        history
            .execute(
                "INSERT INTO ai_analysis_state (global_entry_id,status,input_fingerprint,content_summary,classification_json,updated_at) VALUES (?1,'completed','fingerprint-44','preserved summary','{\"topic\":\"preserved\"}',3)",
                [&entry_id],
            )
            .expect("seed AI state history");
        history
            .execute(
                "INSERT INTO ai_jobs (id,global_entry_id,managed_scope_id,input_fingerprint,provider,status,created_at) VALUES ('job-schema44',?1,'scope-schema44','fingerprint-44','local','completed',3)",
                [&entry_id],
            )
            .expect("seed AI job history");
        drop(history);
        let expected_entry_count = db
            .get_global_volume(&legacy.id)
            .expect("read seeded source count")
            .expect("seeded source remains")
            .entry_count;
        drop(db);

        // Recreate the actual schema-44 shape: the scope consent column did not
        // exist, while the old default-enabled fallback source and its user data did.
        let historical = rusqlite::Connection::open(&path.0).expect("open schema44 fixture");
        historical
            .execute_batch(
                "ALTER TABLE global_volumes DROP COLUMN scope_authorization_state; PRAGMA user_version=44;",
            )
            .expect("restore schema44 volume shape");
        drop(historical);
        let db = Database::open(&path.0).expect("migrate real schema44 history");
        let migrated = db
            .get_global_volume(&legacy.id)
            .expect("read migrated source")
            .expect("legacy source is retained");
        assert_eq!(
            migrated.scope_authorization_state,
            SCOPE_AUTHORIZATION_LEGACY_CONFIRMATION_REQUIRED
        );
        assert_eq!(migrated.provider, PROVIDER_WINDOWS_RECURSIVE_FALLBACK);
        assert!(migrated.enabled);

        let mut discovered = legacy.clone();
        discovered.provider = PROVIDER_WINDOWS_MFT_USN.into();
        discovered.scope_authorization_state = SCOPE_AUTHORIZATION_NOT_AUTHORIZED.into();
        discovered.enabled = false;
        let probe = Arc::new(AuthorizationProbeProvider {
            source: Mutex::new(GlobalSourceDescriptor { volume: discovered }),
            scan_calls: AtomicUsize::new(0),
        });
        let coordinator = GlobalIndexCoordinator::with_provider(
            db.clone(),
            probe.clone(),
            Arc::new(GlobalIndexWakeSlot::default()),
        );

        coordinator
            .authorize_source(&legacy.id, false)
            .expect_err("missing explicit confirmation must not authorize");
        let mut mismatched = probe.source.lock().unwrap();
        mismatched.volume.stable_volume_id = "different-volume-guid".into();
        drop(mismatched);
        coordinator
            .authorize_source(&legacy.id, true)
            .expect_err("a different stable identity cannot receive old consent");
        assert_eq!(probe.scan_calls.load(Ordering::Acquire), 0);
        assert_eq!(
            db.get_global_volume(&legacy.id)
                .unwrap()
                .unwrap()
                .scope_authorization_state,
            SCOPE_AUTHORIZATION_LEGACY_CONFIRMATION_REQUIRED
        );

        probe.source.lock().unwrap().volume.stable_volume_id = legacy.stable_volume_id.clone();
        {
            let mut unsupported = probe.source.lock().unwrap();
            unsupported.volume.filesystem_type = "ReFS".into();
            unsupported.volume.provider = PROVIDER_WINDOWS_UNSUPPORTED.into();
            unsupported.volume.last_error =
                Some("windows_global_index_usn_journal_support_not_advertised".into());
        }
        let unsupported_error = coordinator
            .authorize_source(&legacy.id, true)
            .expect_err("a source without current NTFS MFT capability cannot be confirmed");
        assert!(unsupported_error
            .to_string()
            .contains("windows_global_index_usn_journal_support_not_advertised"));
        assert_eq!(probe.scan_calls.load(Ordering::Acquire), 0);
        assert_eq!(
            db.get_global_volume(&legacy.id)
                .unwrap()
                .unwrap()
                .scope_authorization_state,
            SCOPE_AUTHORIZATION_LEGACY_CONFIRMATION_REQUIRED
        );
        probe.source.lock().unwrap().volume.filesystem_type = "ntfs".into();
        probe.source.lock().unwrap().volume.provider = PROVIDER_WINDOWS_MFT_USN.into();
        coordinator
            .authorize_source(&legacy.id, true)
            .expect("explicit reconfirmation of same NTFS volume succeeds");
        let authorized = db
            .get_global_volume(&legacy.id)
            .unwrap()
            .expect("authorized source remains");
        assert_eq!(
            authorized.scope_authorization_state,
            SCOPE_AUTHORIZATION_AUTHORIZED
        );
        assert!(authorized.enabled);
        assert_eq!(authorized.provider, PROVIDER_WINDOWS_MFT_USN);
        assert_eq!(authorized.index_status, INDEX_STATUS_REBUILD_REQUIRED);
        assert_eq!(authorized.stable_volume_id, legacy.stable_volume_id);
        assert_eq!(authorized.journal_id.as_deref(), Some("44"));
        assert_eq!(authorized.journal_cursor.as_deref(), Some("9001"));
        assert_eq!(authorized.last_full_index_at, Some(111));
        assert_eq!(authorized.last_incremental_sync_at, Some(222));
        assert_eq!(authorized.entry_count, expected_entry_count);
        assert_eq!(
            authorized.last_error.as_deref(),
            Some("historical fallback diagnostic")
        );
        assert_eq!(probe.scan_calls.load(Ordering::Acquire), 0);
        assert_eq!(
            db.conn()
                .unwrap()
                .query_row(
                    "SELECT COUNT(*) FROM global_entries WHERE volume_id=?1 AND name='kept.txt' AND path='Z:\\kept.txt' AND source_provider='windows_recursive_fallback'",
                    [&legacy.id],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap(),
            1
        );
        assert_eq!(
            db.conn()
                .unwrap()
                .query_row("SELECT content_summary FROM ai_analysis_state", [], |row| {
                    row.get::<_, String>(0)
                })
                .unwrap(),
            "preserved summary"
        );
        assert_eq!(
            db.conn()
                .unwrap()
                .query_row(
                    "SELECT path, allow_cloud_ai FROM managed_scopes WHERE id='scope-schema44'",
                    [],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
                )
                .unwrap(),
            ("Z:\\Managed".to_string(), 1)
        );
        assert_eq!(
            db.conn()
                .unwrap()
                .query_row(
                    "SELECT status, input_fingerprint, managed_scope_id FROM ai_jobs WHERE id='job-schema44'",
                    [],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)),
                )
                .unwrap(),
            (
                "completed".to_string(),
                "fingerprint-44".to_string(),
                "scope-schema44".to_string()
            )
        );

        run_index_cycle_for_test(
            probe.as_ref(),
            &db,
            &Arc::new(AtomicBool::new(false)),
            &GlobalIndexWakeSlot::default(),
        )
        .expect("authorized legacy source completes its simulated MFT rebuild");
        assert_eq!(probe.scan_calls.load(Ordering::Acquire), 1);
        assert_eq!(
            db.get_global_volume(&legacy.id)
                .unwrap()
                .unwrap()
                .index_status,
            INDEX_STATUS_READY
        );

        drop(db);
    }

    #[test]
    fn spotlight_initial_batches_bulk_build_fts_and_keep_incremental_search_exact() {
        let path = TestDatabasePath::new();
        let db = Database::open(&path.0).expect("open isolated Spotlight writer database");
        let root = TestDirectoryPath::new(path.0.with_extension("spotlight-fixture"));
        let root = root.0.as_path();
        fs::write(root.join("spotlight-bulk-original-unique.txt"), b"original")
            .expect("create the original Spotlight source file");
        fs::write(root.join("spotlight-bulk-second-unique.txt"), b"second")
            .expect("create the second Spotlight source file");
        let mut volume = crate::global_index::tests::test_volume();
        volume.id = format!("gv_spotlight_{}", std::process::id());
        volume.platform = "macos".into();
        volume.stable_volume_id = "macos:test-computer".into();
        volume.mount_path = root.to_string_lossy().into_owned();
        volume.filesystem_type = "apfs".into();
        volume.scope_authorization_state = SCOPE_AUTHORIZATION_NOT_REQUIRED.into();
        volume.provider = format!("{PROVIDER_MACOS_SPOTLIGHT}+{PROVIDER_MACOS_FSEVENTS_RECONCILE}");
        volume.index_status = INDEX_STATUS_DISCOVERED.into();
        db.upsert_global_volume(&volume)
            .expect("seed local-computer Spotlight source");

        let make_entry = |inode: u64, name: &str| GlobalEntryInput {
            volume_id: volume.id.clone(),
            platform_file_id: format!("mac:1:{inode}"),
            parent_platform_file_id: "mac:1:root".into(),
            name: name.into(),
            path: root.join(name).to_string_lossy().into_owned(),
            extension: "txt".into(),
            is_directory: false,
            size: 16,
            created_at_fs: Some(1),
            modified_at_fs: Some(2),
            file_attributes: 0,
            is_hidden: false,
            is_system: false,
            source_provider: PROVIDER_MACOS_SPOTLIGHT.into(),
            last_seen_at: 3,
        };
        let original = make_entry(1001, "spotlight-bulk-original-unique.txt");
        let second = make_entry(1002, "spotlight-bulk-second-unique.txt");
        let mut sink = DatabaseIndexSink::new(db.clone(), None);
        sink.admit_source_operation(
            &volume,
            "spotlight-bulk-initial",
            SourceOperationKind::Initial,
            SourceOperationRoute::Coordinator,
        )
        .expect("claim the new Spotlight source");
        assert_eq!(
            sink.write_batch(std::slice::from_ref(&original)).unwrap(),
            1
        );
        assert_eq!(sink.write_batch(std::slice::from_ref(&second)).unwrap(), 1);

        let during_build = db
            .search_global_entries_snapshot("spotlight-bulk", 20, 0)
            .expect("read while the FTS build is pending");
        assert!(during_build.results.is_empty());
        assert!(!during_build.index_status.collection_complete);
        let conn = db.conn().expect("inspect pending source FTS state");
        let (bulk_build, indexed_rows): (bool, i64) = conn
            .query_row(
                "SELECT fts_bulk_build,
                        (SELECT count(*) FROM global_entries_fts
                         WHERE global_entries_fts MATCH 'spotlight')
                 FROM global_volumes WHERE id=?1",
                [&volume.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("read pending FTS facts");
        assert!(bulk_build);
        assert_eq!(indexed_rows, 0, "initial FTS must be deferred as a batch");
        drop(conn);

        sink.finish_source_operation(
            &volume.id,
            INDEX_STATUS_READY,
            None,
            Some(unix_now()),
            None,
            false,
        )
        .expect("complete the source only after FTS is ready");
        let first_search = db
            .search_global_entries_snapshot("spotlight-bulk", 20, 0)
            .expect("search after the initial Spotlight write");
        assert!(first_search.index_status.collection_complete);
        assert_eq!(first_search.results.len(), 2);

        let updated = make_entry(1001, "spotlight-bulk-renamed-unique.txt");
        fs::rename(
            root.join("spotlight-bulk-original-unique.txt"),
            root.join("spotlight-bulk-renamed-unique.txt"),
        )
        .expect("rename the source file before the incremental Spotlight update");
        sink.admit_source_operation(
            &db.get_global_volume(&volume.id).unwrap().unwrap(),
            "spotlight-bulk-incremental",
            SourceOperationKind::Incremental,
            SourceOperationRoute::Coordinator,
        )
        .expect("claim an incremental Spotlight update");
        assert_eq!(sink.write_batch(std::slice::from_ref(&updated)).unwrap(), 1);
        sink.finish_source_operation(
            &volume.id,
            INDEX_STATUS_READY,
            None,
            None,
            Some(unix_now()),
            false,
        )
        .expect("finish incremental Spotlight update");
        let conn = db
            .conn()
            .expect("inspect incremental Spotlight FTS postings");
        let (old_postings, new_postings): (i64, i64) = conn
            .query_row(
                "SELECT
                    (SELECT count(*) FROM global_entries_fts
                     WHERE global_entries_fts MATCH 'original'),
                    (SELECT count(*) FROM global_entries_fts
                     WHERE global_entries_fts MATCH 'renamed')",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("read FTS postings after the rename");
        assert_eq!(old_postings, 0, "old filename postings must be removed");
        assert_eq!(new_postings, 1, "new filename postings must be inserted");
        drop(conn);
        assert!(db
            .search_global_entries_snapshot("original", 20, 0)
            .unwrap()
            .results
            .is_empty());
        assert_eq!(
            db.search_global_entries_snapshot("renamed", 20, 0)
                .unwrap()
                .results
                .len(),
            1
        );
        drop(sink);
        drop(db);

        let restored = Database::open(&path.0).expect("reopen Spotlight writer database");
        let restored_search = restored
            .search_global_entries_snapshot("renamed", 20, 0)
            .expect("search after reopening the completed source");
        assert!(restored_search.index_status.collection_complete);
        assert_eq!(restored_search.results.len(), 1);
    }

    #[test]
    fn m1_r3_bounded_provider_search_preserves_coverage_and_persistence() {
        // Exercise the existing provider protocol only within owned files. Never
        // discover host volumes: Windows production discovery is volume-wide.
        let path = TestDatabasePath::new();
        let root = path.0.with_extension("m1r3scope");
        fs::create_dir_all(root.join("pathacceptance")).unwrap();
        fs::write(root.join("m1-fixture.txt"), b"owned fixture").unwrap();
        fs::write(root.join("中文验收.txt"), b"owned fixture").unwrap();
        fs::write(root.join("pathacceptance/nested.txt"), b"owned fixture").unwrap();
        let db = Database::open(&path.0).unwrap();
        let mut volume = crate::global_index::tests::test_volume();
        volume.id = format!(
            "gv_{}",
            blake3::hash(format!("{}-root", std::env::consts::OS).as_bytes()).to_hex()
        );
        volume.stable_volume_id = format!("{}-root", std::env::consts::OS);
        volume.mount_path = root.to_string_lossy().into_owned();
        volume.provider = PROVIDER_RECURSIVE_FALLBACK.to_string();
        db.upsert_global_volume(&volume).unwrap();
        let before = db
            .search_global_entries_snapshot("m1-fixture", 20, 0)
            .unwrap();
        assert!(before.results.is_empty());
        assert!(!before.index_status.collection_complete);
        assert_eq!(before.source_health[0].status, INDEX_STATUS_DISCOVERED);

        let mut sink = DatabaseIndexSink::new(db.clone(), None);
        sink.admit_source_operation(
            &volume,
            "m1-r3-owned-fixture",
            SourceOperationKind::Initial,
            SourceOperationRoute::Coordinator,
        )
        .unwrap();
        let during = db
            .search_global_entries_snapshot("m1-fixture", 20, 0)
            .unwrap();
        assert!(!during.index_status.collection_complete);
        assert_eq!(during.source_health[0].status, INDEX_STATUS_INDEXING);
        RecursiveFallbackProvider::new()
            .start_initial_index(
                &GlobalSourceDescriptor {
                    volume: volume.clone(),
                },
                &mut sink,
                &AtomicBool::new(false),
            )
            .unwrap();
        sink.finish_source_operation(
            &volume.id,
            INDEX_STATUS_READY,
            None,
            Some(unix_now()),
            None,
            false,
        )
        .unwrap();
        drop(sink);
        for (query, expected) in [
            ("m1-fixture.txt", "m1-fixture.txt"),
            ("m1-fixture", "m1-fixture.txt"),
            ("中文", "中文验收.txt"),
            ("pathacceptance", "nested.txt"),
        ] {
            let snapshot = db.search_global_entries_snapshot(query, 20, 0).unwrap();
            assert!(snapshot.index_status.collection_complete, "{query}");
            assert!(
                snapshot.results.iter().any(|entry| entry.name == expected),
                "{query}"
            );
            assert!(snapshot
                .results
                .iter()
                .all(|entry| Path::new(&entry.path).starts_with(&root)));
        }
        let ready = db
            .search_global_entries_snapshot("m1-r3-genuinely-absent", 20, 0)
            .unwrap();
        assert!(ready.results.is_empty());
        assert!(ready.index_status.collection_complete);
        assert_ne!(before.source_revision, ready.source_revision);
        db.set_global_volume_enabled(&volume.id, false).unwrap();
        assert!(db
            .search_global_entries_snapshot("m1-fixture", 20, 0)
            .unwrap()
            .results
            .is_empty());
        db.set_global_volume_enabled(&volume.id, true).unwrap();
        drop(db);
        let db = Database::open(&path.0).unwrap();
        let restored = db
            .search_global_entries_snapshot("m1-fixture.txt", 20, 0)
            .unwrap();
        assert_eq!(restored.results.len(), 1);
        assert!(restored.index_status.collection_complete);

        // Metadata-only representation of unindexed F:. It is never passed to
        // a provider, enabled by a UI action, rebuilt, or visited on disk.
        let mut unindexed = crate::global_index::tests::test_volume();
        unindexed.id = "gv_m1_r3_unindexed_f".into();
        unindexed.stable_volume_id = "m1-r3-unindexed-f".into();
        unindexed.mount_path = "F:/".into();
        db.upsert_global_volume(&unindexed).unwrap();
        let partial = db
            .search_global_entries_snapshot("m1-fixture", 20, 0)
            .unwrap();
        assert_eq!(partial.results.len(), 1);
        assert!(!partial.index_status.collection_complete);
        assert!(partial
            .source_health
            .iter()
            .any(|source| source.source_id == unindexed.id
                && source.status == INDEX_STATUS_DISCOVERED));
        assert_eq!(
            db.get_global_volume(&unindexed.id)
                .unwrap()
                .unwrap()
                .entry_count,
            0
        );
        assert_eq!(
            db.get_global_volume(&volume.id)
                .unwrap()
                .unwrap()
                .entry_count,
            4
        );
        drop(db);
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(target_os = "windows")]
    struct WindowsNativeSmokeRun {
        root: PathBuf,
        database: Option<Database>,
        coordinator: Option<GlobalIndexCoordinator>,
        temporary_environment: Option<WindowsNativeSmokeTempEnvironment>,
        owned_files: Vec<PathBuf>,
    }

    #[cfg(target_os = "windows")]
    struct WindowsNativeSmokeTempEnvironment {
        previous_temp: Option<std::ffi::OsString>,
        previous_tmp: Option<std::ffi::OsString>,
    }

    #[cfg(target_os = "windows")]
    impl WindowsNativeSmokeTempEnvironment {
        fn new(path: &Path) -> Self {
            fs::create_dir_all(path).expect("create worktree-local native-smoke temp directory");
            let previous_temp = std::env::var_os("TEMP");
            let previous_tmp = std::env::var_os("TMP");
            std::env::set_var("TEMP", path);
            std::env::set_var("TMP", path);
            let environment = Self {
                previous_temp,
                previous_tmp,
            };
            assert!(
                std::env::temp_dir().starts_with(path),
                "Windows temp directory must remain inside the task-owned worktree root"
            );
            environment
        }
    }

    #[cfg(target_os = "windows")]
    impl Drop for WindowsNativeSmokeTempEnvironment {
        fn drop(&mut self) {
            restore_environment_variable("TEMP", self.previous_temp.take());
            restore_environment_variable("TMP", self.previous_tmp.take());
        }
    }

    #[cfg(target_os = "windows")]
    fn restore_environment_variable(name: &str, value: Option<std::ffi::OsString>) {
        if let Some(value) = value {
            std::env::set_var(name, value);
        } else {
            std::env::remove_var(name);
        }
    }

    #[cfg(target_os = "windows")]
    impl WindowsNativeSmokeRun {
        fn new() -> Self {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join(".tmp-tests")
                .join("zb05-windows-native-smoke")
                .join(format!("run-{}-{}", std::process::id(), unix_now()));
            assert!(
                !root.exists(),
                "native smoke run root already exists: {}",
                root.display()
            );
            fs::create_dir_all(root.join("fixture"))
                .expect("create isolated native-smoke fixture root");
            let mut run = Self {
                root,
                database: None,
                coordinator: None,
                temporary_environment: None,
                owned_files: Vec::new(),
            };
            run.temporary_environment = Some(WindowsNativeSmokeTempEnvironment::new(
                &run.root.join("temp"),
            ));
            let database = Database::open(run.root.join("candidate.sqlite3"))
                .expect("open isolated native-smoke candidate database");
            let wake = Arc::new(GlobalIndexWakeSlot::default());
            let provider: Arc<dyn GlobalIndexProvider> = Arc::new(
                crate::global_index::windows::WindowsGlobalIndexProvider::with_direct_native_smoke(
                    wake.clone(),
                    database.path().to_path_buf(),
                    run.root.join("temp"),
                ),
            );
            run.coordinator = Some(GlobalIndexCoordinator::with_provider(
                database.clone(),
                provider,
                wake,
            ));
            run.database = Some(database);
            run
        }

        fn database(&self) -> &Database {
            self.database.as_ref().expect("candidate database")
        }

        fn coordinator(&self) -> &GlobalIndexCoordinator {
            self.coordinator.as_ref().expect("candidate coordinator")
        }

        fn own_file(&mut self, path: PathBuf) {
            self.owned_files.push(path);
        }
    }

    #[cfg(target_os = "windows")]
    impl Drop for WindowsNativeSmokeRun {
        fn drop(&mut self) {
            if let Some(coordinator) = self.coordinator.take() {
                // Stop only this candidate coordinator. The installed service
                // is deliberately left alone; the smoke waits until its
                // metadata request has completed before reaching this guard.
                coordinator.cancel.store(true, Ordering::Release);
                coordinator.wake.notify(GlobalIndexWakeReason::Shutdown);
                if let Ok(mut slot) = coordinator.worker.lock() {
                    if let Some(worker) = slot.take() {
                        let _ = worker.join();
                    }
                }
                drop(coordinator);
            }
            self.database.take();
            for path in self.owned_files.drain(..) {
                let _ = fs::remove_file(path);
            }
            self.temporary_environment.take();
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    struct DiscoveryCounterProvider {
        discoveries: Arc<AtomicUsize>,
        discovered: SyncSender<()>,
    }

    impl GlobalIndexProvider for DiscoveryCounterProvider {
        fn discover_sources(&self) -> Result<Vec<GlobalSourceDescriptor>, GlobalIndexError> {
            self.discoveries.fetch_add(1, Ordering::AcqRel);
            let _ = self.discovered.try_send(());
            Ok(Vec::new())
        }

        fn start_initial_index(
            &self,
            _source: &GlobalSourceDescriptor,
            _sink: &mut dyn GlobalIndexSink,
            _cancel: &AtomicBool,
        ) -> Result<(), GlobalIndexError> {
            Ok(())
        }

        fn resume_incremental_sync(
            &self,
            _source: &GlobalSourceDescriptor,
            _sink: &mut dyn GlobalIndexSink,
            _cancel: &AtomicBool,
        ) -> Result<(), GlobalIndexError> {
            Ok(())
        }

        fn pause(&self) -> Result<(), GlobalIndexError> {
            Ok(())
        }

        fn status(&self) -> Result<String, GlobalIndexError> {
            Ok("test".to_string())
        }

        fn shutdown(&self) -> Result<(), GlobalIndexError> {
            Ok(())
        }
    }

    struct CommandWakeProvider {
        source: GlobalSourceDescriptor,
        discoveries: AtomicUsize,
        initial_runs: AtomicUsize,
        incremental_runs: AtomicUsize,
        rebuild_runs: AtomicUsize,
        enabled_changes: AtomicUsize,
        last_enabled: AtomicBool,
        pauses: AtomicUsize,
        shutdowns: AtomicUsize,
    }

    impl GlobalIndexProvider for CommandWakeProvider {
        fn discover_sources(&self) -> Result<Vec<GlobalSourceDescriptor>, GlobalIndexError> {
            self.discoveries.fetch_add(1, Ordering::AcqRel);
            Ok(vec![self.source.clone()])
        }

        fn start_initial_index(
            &self,
            _source: &GlobalSourceDescriptor,
            _sink: &mut dyn GlobalIndexSink,
            _cancel: &AtomicBool,
        ) -> Result<(), GlobalIndexError> {
            self.initial_runs.fetch_add(1, Ordering::AcqRel);
            Ok(())
        }

        fn resume_incremental_sync(
            &self,
            _source: &GlobalSourceDescriptor,
            _sink: &mut dyn GlobalIndexSink,
            _cancel: &AtomicBool,
        ) -> Result<(), GlobalIndexError> {
            self.incremental_runs.fetch_add(1, Ordering::AcqRel);
            Ok(())
        }

        fn rebuild(
            &self,
            _source: &GlobalSourceDescriptor,
            _sink: &mut dyn GlobalIndexSink,
            _cancel: &AtomicBool,
        ) -> Result<(), GlobalIndexError> {
            self.rebuild_runs.fetch_add(1, Ordering::AcqRel);
            Ok(())
        }

        fn pause(&self) -> Result<(), GlobalIndexError> {
            self.pauses.fetch_add(1, Ordering::AcqRel);
            Ok(())
        }

        fn status(&self) -> Result<String, GlobalIndexError> {
            Ok("test".to_string())
        }

        fn shutdown(&self) -> Result<(), GlobalIndexError> {
            self.shutdowns.fetch_add(1, Ordering::AcqRel);
            Ok(())
        }

        fn source_enabled_changed(&self, _source_id: &str, enabled: bool) {
            self.last_enabled.store(enabled, Ordering::Release);
            self.enabled_changes.fetch_add(1, Ordering::AcqRel);
        }
    }

    struct CoordinatorShutdownGuard {
        coordinator: GlobalIndexCoordinator,
        active: bool,
    }

    impl Drop for CoordinatorShutdownGuard {
        fn drop(&mut self) {
            if self.active {
                let _ = self.coordinator.shutdown();
            }
        }
    }

    fn wait_for_discoveries(discoveries: &AtomicUsize, expected: usize) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while discoveries.load(Ordering::Acquire) < expected && Instant::now() < deadline {
            thread::yield_now();
        }
        assert!(
            discoveries.load(Ordering::Acquire) >= expected,
            "expected at least {expected} source discoveries, observed {}",
            discoveries.load(Ordering::Acquire)
        );
    }

    fn wait_for_idle_wait(wake: &GlobalIndexWakeSlot, previous_blocked_waits: u64) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while wake.snapshot().blocked_waits <= previous_blocked_waits && Instant::now() < deadline {
            thread::yield_now();
        }
        assert!(
            wake.snapshot().blocked_waits > previous_blocked_waits,
            "coordinator did not return to its blocking idle wait"
        );
    }

    #[test]
    fn startup_runs_one_immediate_cycle_then_blocks_until_a_signal() {
        let path = TestDatabasePath::new();
        let db = Database::open(&path.0).expect("open test database");
        let discoveries = Arc::new(AtomicUsize::new(0));
        let (discovered_tx, discovered_rx) = sync_channel(2);
        let provider = Arc::new(DiscoveryCounterProvider {
            discoveries: discoveries.clone(),
            discovered: discovered_tx,
        });
        let cancel = Arc::new(AtomicBool::new(false));
        let wake = Arc::new(GlobalIndexWakeSlot::default());
        let worker = {
            let db = db.clone();
            let cancel = cancel.clone();
            let wake = wake.clone();
            thread::spawn(move || run_index(provider, db, cancel, wake))
        };

        discovered_rx
            .recv_timeout(Duration::from_secs(3))
            .expect("startup discovery");
        let deadline = Instant::now() + Duration::from_secs(3);
        while wake.snapshot().blocked_waits == 0 && Instant::now() < deadline {
            thread::yield_now();
        }
        assert!(
            wake.snapshot().blocked_waits > 0,
            "coordinator entered idle wait"
        );
        assert_eq!(discoveries.load(Ordering::Acquire), 1);

        cancel.store(true, Ordering::Release);
        wake.notify(GlobalIndexWakeReason::Shutdown);
        worker
            .join()
            .expect("join coordinator")
            .expect("coordinator exits cleanly");
        assert_eq!(discoveries.load(Ordering::Acquire), 1);

        drop(db);
        drop(path);
    }

    #[test]
    fn explicit_commands_wake_and_join_the_blocked_coordinator() {
        let path = TestDatabasePath::new();
        let db = Database::open(&path.0).expect("open test database");
        let source = GlobalSourceDescriptor {
            volume: GlobalVolume {
                id: "gv_control_test".to_string(),
                platform: "test".to_string(),
                stable_volume_id: "control-test-volume".to_string(),
                display_name: "Control test volume".to_string(),
                mount_path: "test://control-volume".to_string(),
                filesystem_type: "test".to_string(),
                drive_kind: "fixed".to_string(),
                enabled: true,
                scope_authorization_state: "authorized".to_string(),
                provider: "control_test".to_string(),
                index_status: INDEX_STATUS_READY.to_string(),
                last_error: None,
                journal_id: None,
                journal_cursor: None,
                last_full_index_at: Some(1),
                last_incremental_sync_at: Some(1),
                entry_count: 0,
                created_at: 1,
                updated_at: 1,
            },
        };
        db.upsert_global_volume(&source.volume)
            .expect("seed durable test source");
        let provider = Arc::new(CommandWakeProvider {
            source,
            discoveries: AtomicUsize::new(0),
            initial_runs: AtomicUsize::new(0),
            incremental_runs: AtomicUsize::new(0),
            rebuild_runs: AtomicUsize::new(0),
            enabled_changes: AtomicUsize::new(0),
            last_enabled: AtomicBool::new(false),
            pauses: AtomicUsize::new(0),
            shutdowns: AtomicUsize::new(0),
        });
        let wake = Arc::new(GlobalIndexWakeSlot::default());
        let coordinator =
            GlobalIndexCoordinator::with_provider(db.clone(), provider.clone(), wake.clone());
        let mut shutdown_guard = CoordinatorShutdownGuard {
            coordinator: coordinator.clone(),
            active: true,
        };

        coordinator.start().expect("start coordinator");
        wait_for_discoveries(&provider.discoveries, 1);
        wait_for_idle_wait(&wake, 0);
        assert_eq!(provider.incremental_runs.load(Ordering::Acquire), 1);

        let prior_discoveries = provider.discoveries.load(Ordering::Acquire);
        let prior_idle_waits = wake.snapshot().blocked_waits;
        coordinator
            .rebuild(Some("gv_control_test".to_string()))
            .expect("request immediate rebuild");
        // Rebuild persists intent, then the explicit wake causes one worker cycle.
        wait_for_discoveries(&provider.discoveries, prior_discoveries + 1);
        wait_for_idle_wait(&wake, prior_idle_waits);
        assert_eq!(provider.rebuild_runs.load(Ordering::Acquire), 1);
        assert_eq!(
            db.get_global_volume("gv_control_test")
                .expect("read rebuilt test source")
                .expect("test source remains present")
                .index_status,
            INDEX_STATUS_READY
        );

        let prior_discoveries = provider.discoveries.load(Ordering::Acquire);
        let prior_idle_waits = wake.snapshot().blocked_waits;
        coordinator
            .set_source_enabled("gv_control_test", false)
            .expect("disable source");
        assert_eq!(provider.enabled_changes.load(Ordering::Acquire), 1);
        assert!(!provider.last_enabled.load(Ordering::Acquire));
        assert!(
            !db.get_global_volume("gv_control_test")
                .expect("read disabled test source")
                .expect("test source remains present")
                .enabled
        );
        wait_for_discoveries(&provider.discoveries, prior_discoveries + 1);
        wait_for_idle_wait(&wake, prior_idle_waits);
        assert_eq!(provider.incremental_runs.load(Ordering::Acquire), 1);

        let prior_discoveries = provider.discoveries.load(Ordering::Acquire);
        let prior_idle_waits = wake.snapshot().blocked_waits;
        coordinator
            .set_source_enabled("gv_control_test", true)
            .expect("enable source");
        assert_eq!(provider.enabled_changes.load(Ordering::Acquire), 2);
        assert!(provider.last_enabled.load(Ordering::Acquire));
        assert!(
            db.get_global_volume("gv_control_test")
                .expect("read enabled test source")
                .expect("test source remains present")
                .enabled
        );
        wait_for_discoveries(&provider.discoveries, prior_discoveries + 1);
        wait_for_idle_wait(&wake, prior_idle_waits);
        assert_eq!(provider.incremental_runs.load(Ordering::Acquire), 2);

        let pause_started = Instant::now();
        coordinator.pause().expect("pause coordinator");
        assert!(
            pause_started.elapsed() < Duration::from_secs(1),
            "pause must release and join the blocked worker promptly"
        );
        assert_eq!(provider.pauses.load(Ordering::Acquire), 1);
        assert!(coordinator
            .worker
            .lock()
            .expect("coordinator worker lock")
            .is_none());

        let prior_discoveries = provider.discoveries.load(Ordering::Acquire);
        let prior_idle_waits = wake.snapshot().blocked_waits;
        coordinator.resume().expect("resume coordinator");
        wait_for_discoveries(&provider.discoveries, prior_discoveries + 1);
        wait_for_idle_wait(&wake, prior_idle_waits);
        assert_eq!(provider.incremental_runs.load(Ordering::Acquire), 3);

        let shutdown_started = Instant::now();
        coordinator.shutdown().expect("shutdown coordinator");
        assert!(
            shutdown_started.elapsed() < Duration::from_secs(1),
            "shutdown must release and join the blocked worker promptly"
        );
        assert_eq!(provider.shutdowns.load(Ordering::Acquire), 1);
        assert!(coordinator
            .worker
            .lock()
            .expect("coordinator worker lock")
            .is_none());
        shutdown_guard.active = false;

        drop(coordinator);
        drop(db);
        drop(path);
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "bounded native smoke; isolated database, wake-only watcher, and direct MFT/USN fallback for test-binary identity"]
    fn windows_native_change_signal_search_smoke() {
        use crate::global_index::models::{
            INDEX_STATUS_READY, INDEX_STATUS_REBUILD_REQUIRED, PROVIDER_WINDOWS_MFT_USN,
        };

        const BASELINE_TIMEOUT: Duration = Duration::from_secs(8 * 60);
        const EVENT_TIMEOUT: Duration = Duration::from_secs(30);

        let mut run = WindowsNativeSmokeRun::new();
        // This test binary is not the installed product image, so the service
        // rejects it before command handling. Use the existing direct MFT/USN
        // provider explicitly while retaining the same wake-only watcher.
        let discovery_provider =
            crate::global_index::windows::DirectWindowsGlobalIndexProvider::new();
        let discovered = discovery_provider
            .discover_sources()
            .expect("discover sources through native Windows discovery");
        let smoke_root = run.root.join("fixture");
        let source = discovered
            .iter()
            .filter(|source| {
                source.volume.provider == PROVIDER_WINDOWS_MFT_USN
                    && source.volume.enabled
                    && Path::new(&smoke_root).starts_with(&source.volume.mount_path)
            })
            .max_by_key(|source| source.volume.mount_path.len())
            .expect("candidate fixture must be on an enabled fixed NTFS source");
        let source_id = source.volume.id.clone();
        let source_mount = source.volume.mount_path.clone();
        let run_id = format!("{}-{}", std::process::id(), unix_now());
        let baseline_name = format!("zb05-native-baseline-{run_id}.txt");
        let baseline_path = smoke_root.join(&baseline_name);
        run.own_file(baseline_path.clone());
        fs::write(
            &baseline_path,
            b"pre-existing task-owned baseline fixture\n",
        )
        .expect("create task-owned fixture before native baseline");

        // Restrict this isolated candidate profile to the one fixture volume.
        // The real/default per-volume policy is untouched in the installed
        // product database.
        for discovered_source in &discovered {
            run.database()
                .upsert_global_volume(&discovered_source.volume)
                .expect("seed candidate source descriptors");
            if discovered_source.volume.id != source_id {
                run.database()
                    .set_global_volume_enabled(&discovered_source.volume.id, false)
                    .expect("disable non-fixture candidate sources");
            }
        }

        run.coordinator()
            .start()
            .expect("start isolated native-smoke coordinator");
        let baseline_started = Instant::now();
        let baseline_deadline = baseline_started + BASELINE_TIMEOUT;
        let ready_source = loop {
            let current = run
                .database()
                .get_global_volume(&source_id)
                .expect("read candidate source state")
                .expect("candidate source remains discovered");
            if current.index_status == INDEX_STATUS_READY && current.last_full_index_at.is_some() {
                break current;
            }
            assert!(
                Instant::now() < baseline_deadline,
                "candidate baseline did not reach ready within the bounded smoke window: status={}, error={:?}",
                current.index_status,
                current.last_error
            );
            assert_ne!(
                current.index_status, INDEX_STATUS_PERMISSION_REQUIRED,
                "native service reported a truthful permission limitation"
            );
            assert_ne!(
                current.index_status, INDEX_STATUS_ERROR,
                "native service reported a source error"
            );
            assert_ne!(
                current.index_status, INDEX_STATUS_REBUILD_REQUIRED,
                "native MFT baseline is incomplete and requires rebuild"
            );
            thread::sleep(Duration::from_millis(100));
        };
        assert!(
            ready_source.entry_count > 0,
            "ready fixed NTFS baseline must emit searchable entries"
        );
        assert!(
            run.database()
                .search_global_entries(&baseline_name, 20, 0)
                .expect("search pre-existing baseline fixture")
                .iter()
                .any(|entry| Path::new(&entry.path) == baseline_path),
            "pre-existing fixture must be searchable from the initial MFT baseline"
        );
        let candidate_status = run
            .database()
            .global_index_status()
            .expect("read isolated candidate index status");
        assert!(candidate_status.enabled);
        assert_eq!(candidate_status.ready_volumes, 1);
        assert!(matches!(
            candidate_status.status.as_str(),
            "ready" | "partial"
        ));

        let original_name = format!("zb05-native-create-{run_id}.txt");
        let renamed_name = format!("zb05-native-rename-{run_id}.txt");
        // The direct-provider smoke uses its pre-existing fixture above to
        // require a complete initial baseline before testing native wakes.
        let original_path = Path::new(&source_mount).join(&original_name);
        let renamed_path = Path::new(&source_mount).join(&renamed_name);
        let baseline_ready_ms = baseline_started.elapsed().as_millis();

        wait_for_wake_idle(&run.coordinator().wake, Duration::from_secs(15));
        let before_create_wake = run.coordinator().wake.snapshot();
        let create_started = Instant::now();
        assert!(!original_path.exists(), "unique smoke path must be unused");
        run.own_file(original_path.clone());
        fs::write(&original_path, b"ZB-05 task-owned metadata smoke fixture\n")
            .expect("create task-owned native smoke file");
        wait_for_provider_signal(
            &run.coordinator().wake,
            before_create_wake.delivered,
            EVENT_TIMEOUT,
        );
        wait_for_search_path(
            run.database(),
            &source_id,
            &original_name,
            &original_path,
            EVENT_TIMEOUT,
        );
        let create_to_search = create_started.elapsed();

        let before_rename_wake = run.coordinator().wake.snapshot();
        let rename_started = Instant::now();
        assert!(!renamed_path.exists(), "unique rename path must be unused");
        run.own_file(renamed_path.clone());
        fs::rename(&original_path, &renamed_path).expect("rename task-owned native smoke file");
        wait_for_provider_signal(
            &run.coordinator().wake,
            before_rename_wake.delivered,
            EVENT_TIMEOUT,
        );
        wait_for_search_path(
            run.database(),
            &source_id,
            &renamed_name,
            &renamed_path,
            EVENT_TIMEOUT,
        );
        assert!(
            run.database()
                .search_global_entries(&original_name, 20, 0)
                .expect("search old native path")
                .is_empty(),
            "renamed metadata must no longer be returned under its old name"
        );
        let rename_to_search = rename_started.elapsed();

        let before_delete_wake = run.coordinator().wake.snapshot();
        let delete_started = Instant::now();
        fs::remove_file(&renamed_path).expect("delete task-owned native smoke file");
        wait_for_provider_signal(
            &run.coordinator().wake,
            before_delete_wake.delivered,
            EVENT_TIMEOUT,
        );
        wait_for_search_absent(run.database(), &renamed_name, EVENT_TIMEOUT);
        assert!(
            run.database()
                .global_entry_for_path(&renamed_path)
                .expect("read deleted native path")
                .is_none(),
            "deleted metadata must not remain active at its old path"
        );
        let delete_to_search = delete_started.elapsed();

        wait_for_wake_idle(&run.coordinator().wake, Duration::from_secs(15));
        let idle_source = source_idle_signature(run.database(), &source_id);
        let idle_wake_waits = run.coordinator().wake.snapshot().waits;
        let idle_started = Instant::now();
        thread::sleep(Duration::from_secs(5));
        assert_eq!(
            source_idle_signature(run.database(), &source_id),
            idle_source,
            "settled idle must not rewrite source status/checkpoint"
        );
        assert_eq!(
            run.coordinator().wake.snapshot().waits,
            idle_wake_waits,
            "settled idle must not run another coordinator cycle"
        );

        eprintln!(
            "ZB05_NATIVE_SMOKE source={} baseline_ready_ms={} indexed_entries={} create_to_search_ms={} rename_to_search_ms={} delete_to_search_ms={} idle_window_ms={} idle_wait_delta=0 provider_route=direct_mft_usn_fallback",
            source_mount,
            baseline_ready_ms,
            ready_source.entry_count,
            create_to_search.as_millis(),
            rename_to_search.as_millis(),
            delete_to_search.as_millis(),
            idle_started.elapsed().as_millis(),
        );
    }

    #[cfg(target_os = "windows")]
    fn wait_for_provider_signal(
        wake: &GlobalIndexWakeSlot,
        delivered_before: u64,
        timeout: Duration,
    ) {
        let deadline = Instant::now() + timeout;
        while wake.snapshot().delivered <= delivered_before && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            wake.snapshot().delivered > delivered_before,
            "native provider change did not wake the coordinator"
        );
    }

    #[cfg(target_os = "windows")]
    fn wait_for_search_path(
        db: &Database,
        source_id: &str,
        query: &str,
        path: &Path,
        timeout: Duration,
    ) {
        let deadline = Instant::now() + timeout;
        loop {
            let results = db
                .search_global_entries(query, 20, 0)
                .expect("query candidate Global Search index");
            if results.iter().any(|entry| {
                entry.name
                    == Path::new(path)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                    && Path::new(&entry.path) == path
            }) {
                return;
            }
            if Instant::now() >= deadline {
                let source = db.get_global_volume(source_id).ok().flatten();
                let source_details = source.map_or_else(
                    || "source missing".to_string(),
                    |source| {
                        format!(
                            "status={} error={:?} journal_id={:?} cursor={:?} entries={} last_incremental_sync_at={:?}",
                            source.index_status,
                            source.last_error,
                            source.journal_id,
                            source.journal_cursor,
                            source.entry_count,
                            source.last_incremental_sync_at
                        )
                    },
                );
                let result_details = results
                    .iter()
                    .take(5)
                    .map(|entry| format!("{} @ {}", entry.name, entry.path))
                    .collect::<Vec<_>>();
                panic!(
                    "Global Search did not find task-owned native path: {}; source={}; query_results={result_details:?}",
                    path.display(),
                    source_details
                );
            }
            thread::sleep(Duration::from_millis(25));
        }
    }

    #[cfg(target_os = "windows")]
    fn wait_for_search_absent(db: &Database, query: &str, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            let results = db
                .search_global_entries(query, 20, 0)
                .expect("query candidate Global Search index");
            if results.is_empty() {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "deleted task-owned file is still returned by Global Search"
            );
            thread::sleep(Duration::from_millis(25));
        }
    }

    #[cfg(target_os = "windows")]
    fn wait_for_wake_idle(wake: &GlobalIndexWakeSlot, stable_for: Duration) {
        let deadline = Instant::now() + stable_for + Duration::from_secs(15);
        let mut last_waits = wake.snapshot().waits;
        let mut stable_since = Instant::now();
        while Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
            let waits = wake.snapshot().waits;
            if waits != last_waits {
                last_waits = waits;
                stable_since = Instant::now();
            } else if Instant::now().duration_since(stable_since) >= stable_for {
                return;
            }
        }
        panic!(
            "Global Index coordinator did not settle into its blocking wait: {:?}",
            wake.snapshot()
        );
    }

    #[cfg(target_os = "windows")]
    fn source_idle_signature(db: &Database, source_id: &str) -> (String, Option<i64>, i64) {
        let source = db
            .get_global_volume(source_id)
            .expect("read idle source")
            .expect("idle source remains available");
        (
            source.index_status,
            source.last_incremental_sync_at,
            source.updated_at,
        )
    }

    struct EmptyMftBaselineProvider {
        source: GlobalSourceDescriptor,
    }

    impl GlobalIndexProvider for EmptyMftBaselineProvider {
        fn discover_sources(&self) -> Result<Vec<GlobalSourceDescriptor>, GlobalIndexError> {
            Ok(vec![self.source.clone()])
        }

        fn start_initial_index(
            &self,
            source: &GlobalSourceDescriptor,
            sink: &mut dyn GlobalIndexSink,
            _cancel: &AtomicBool,
        ) -> Result<(), GlobalIndexError> {
            const ERROR: &str = "windows_mft_baseline_empty: enumerated_records=0 resolved_entries=0 emitted_entries=0 checkpoint_usn=123";
            sink.set_source_state(
                &source.volume.id,
                INDEX_STATUS_REBUILD_REQUIRED,
                Some(ERROR),
            )?;
            Err(GlobalIndexError::Provider(ERROR.to_string()))
        }

        fn resume_incremental_sync(
            &self,
            _source: &GlobalSourceDescriptor,
            _sink: &mut dyn GlobalIndexSink,
            _cancel: &AtomicBool,
        ) -> Result<(), GlobalIndexError> {
            unreachable!("initial source has no completed baseline")
        }

        fn pause(&self) -> Result<(), GlobalIndexError> {
            Ok(())
        }

        fn status(&self) -> Result<String, GlobalIndexError> {
            Ok("test".to_string())
        }

        fn shutdown(&self) -> Result<(), GlobalIndexError> {
            Ok(())
        }
    }

    #[test]
    fn coordinator_preserves_rebuild_required_after_empty_mft_baseline() {
        let path = TestDatabasePath::new();
        let db = Database::open(&path.0).expect("open test database");
        let source = GlobalSourceDescriptor {
            volume: GlobalVolume {
                id: "gv_empty_mft_baseline".to_string(),
                platform: "windows".to_string(),
                stable_volume_id: "empty-mft-baseline".to_string(),
                display_name: "C".to_string(),
                mount_path: "C:\\".to_string(),
                filesystem_type: "ntfs".to_string(),
                drive_kind: "fixed".to_string(),
                enabled: true,
                scope_authorization_state: "authorized".to_string(),
                provider: PROVIDER_WINDOWS_MFT_USN.to_string(),
                index_status: INDEX_STATUS_DISCOVERED.to_string(),
                last_error: None,
                journal_id: None,
                journal_cursor: None,
                last_full_index_at: None,
                last_incremental_sync_at: None,
                entry_count: 0,
                created_at: 1,
                updated_at: 1,
            },
        };
        db.upsert_global_volume(&source.volume)
            .expect("seed fixed NTFS source");
        let provider = EmptyMftBaselineProvider { source };
        let cancel = Arc::new(AtomicBool::new(false));
        let wake = GlobalIndexWakeSlot::default();

        run_index_cycle(&provider, &db, &cancel, &wake)
            .expect("provider error is recorded on the durable source");

        let stored = db
            .get_global_volume("gv_empty_mft_baseline")
            .expect("read durable source")
            .expect("source remains present");
        assert_eq!(stored.index_status, INDEX_STATUS_REBUILD_REQUIRED);
        assert!(stored
            .last_error
            .as_deref()
            .is_some_and(|error| error.contains("windows_mft_baseline_empty")));
        assert_ne!(stored.index_status, INDEX_STATUS_READY);
        assert!(stored.last_full_index_at.is_none());

        drop(db);
        drop(path);
    }
    include!("coordinator_recovery_tests.rs");
    include!("coordinator_cancellation_tests.rs");
    include!("coordinator_completion_fence_tests.rs");
    #[cfg(target_os = "windows")]
    include!("coordinator_watcher_lifecycle_tests.rs");
}
