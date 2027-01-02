use crate::{
    db::{current_unix_seconds, Database, DbError},
    dedupe::DedupeJobManager,
    path_filter::ManagedPathFilter,
    scanner::ScanJobManager,
    settings::{AppSettings, ScanRootSetting},
};
use notify::{event::ModifyKind, recommended_watcher, Event, EventKind, RecursiveMode, Watcher};
use serde::Serialize;
#[cfg(feature = "native-qa")]
use std::sync::atomic::AtomicUsize;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager, Runtime};
use thiserror::Error;

const WATCHER_READY_EVENT_NAME: &str = "fs-watcher-ready";
const WATCHER_ERROR_EVENT_NAME: &str = "fs-watcher-error";
pub const WATCHER_RECONCILIATION_STATUS_EVENT_NAME: &str = "watcher-reconciliation-status";
const WATCHER_CHANNEL_CAPACITY: usize = 2048;
const WATCHER_BATCH_LIMIT: usize = 500;
const WATCHER_MAX_ATTEMPTS: usize = 8;
const WATCHER_RULE_MAX_ATTEMPTS: usize = 3;
const WATCHER_RETRY_DELAYS: [Duration; 4] = [
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
];
const WATCHER_RULE_RETRY_DELAYS: [Duration; 2] =
    [Duration::from_millis(250), Duration::from_millis(500)];
const WATCHER_COALESCE_WINDOW: Duration = Duration::from_millis(150);
#[cfg(feature = "native-qa")]
const NATIVE_QA_WATCHER_TRACE_LIMIT: usize = 256;
#[cfg(feature = "native-qa")]
static NATIVE_QA_WATCHER_TRACE_COUNT: AtomicUsize = AtomicUsize::new(0);

fn native_qa_watcher_trace(event: &'static str, details: impl FnOnce() -> String) {
    #[cfg(feature = "native-qa")]
    {
        if std::env::var("ZC_NATIVE_QA_WATCHER_TRACE").as_deref() != Ok("1") {
            return;
        }
        let sequence = NATIVE_QA_WATCHER_TRACE_COUNT.fetch_add(1, Ordering::Relaxed);
        if sequence >= NATIVE_QA_WATCHER_TRACE_LIMIT {
            return;
        }
        let details = details().chars().take(900).collect::<String>();
        eprintln!("native_qa watcher event={event} {details}");
    }
    #[cfg(not(feature = "native-qa"))]
    {
        let _ = (event, details);
    }
}

#[cfg(feature = "native-qa")]
fn native_qa_watcher_trace_relative_path(path: &Path) -> Option<String> {
    let configured_root = std::env::var_os("ZC_NATIVE_QA_WATCHER_TRACE_ROOT")?;
    let configured_root = PathBuf::from(configured_root);
    if !configured_root.is_absolute() {
        return None;
    }
    let root = configured_root.canonicalize().unwrap_or(configured_root);
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let normalize = |path: &Path| {
        let value = path.to_string_lossy().replace('\\', "/");
        value.strip_prefix("//?/").unwrap_or(&value).to_string()
    };
    let root = normalize(&root).trim_end_matches('/').to_string();
    let path = normalize(&path);
    if path.eq_ignore_ascii_case(&root) {
        return Some(".".to_string());
    }
    let prefix = format!("{root}/");
    if path
        .get(..prefix.len())
        .is_some_and(|candidate| candidate.eq_ignore_ascii_case(&prefix))
    {
        return path
            .get(prefix.len()..)
            .map(|relative| format!("<trace-root>/{relative}"));
    }
    None
}

#[cfg(feature = "native-qa")]
fn native_qa_watcher_trace_path_prefix(path: &Path) -> &'static str {
    let raw = path.to_string_lossy().replace('\\', "/");
    if raw.starts_with("//?/UNC/") {
        "extended_unc"
    } else if raw.starts_with("//?/") {
        "extended_length"
    } else if raw.starts_with("//") {
        "unc"
    } else {
        "ordinary"
    }
}

#[cfg(not(feature = "native-qa"))]
fn native_qa_watcher_trace_relative_path(_path: &Path) -> Option<String> {
    None
}

fn trace_native_qa_notify(source: &'static str, event: &notify::Result<Event>) {
    #[cfg(feature = "native-qa")]
    match event {
        Ok(event) => {
            let paths = event
                .paths
                .iter()
                .filter_map(|path| native_qa_watcher_trace_relative_path(path))
                .take(8)
                .collect::<Vec<_>>();
            let prefixes = event
                .paths
                .iter()
                .filter(|path| native_qa_watcher_trace_relative_path(path).is_some())
                .map(|path| native_qa_watcher_trace_path_prefix(path))
                .take(8)
                .collect::<Vec<_>>();
            if !paths.is_empty() {
                native_qa_watcher_trace("notify_callback", || {
                    format!(
                        "source={source} kind={:?} raw_paths={} raw_path_prefixes={}",
                        event.kind,
                        paths.join("|"),
                        prefixes.join("|"),
                    )
                });
            }
        }
        Err(_) => native_qa_watcher_trace("notify_callback", || {
            format!("source={source} result=error")
        }),
    }
    #[cfg(not(feature = "native-qa"))]
    let _ = (source, event);
}

fn trace_native_qa_notify_queue(
    source: &'static str,
    result: &Result<(), TrySendError<WatcherInput>>,
) {
    #[cfg(feature = "native-qa")]
    {
        let result = match result {
            Ok(()) => "queued",
            Err(TrySendError::Full(_)) => "full",
            Err(TrySendError::Disconnected(_)) => "disconnected",
        };
        native_qa_watcher_trace("notify_queue", || {
            format!("source={source} result={result}")
        });
    }
    #[cfg(not(feature = "native-qa"))]
    let _ = (source, result);
}

fn trace_native_qa_active_roots(roots: &[PathBuf]) {
    #[cfg(feature = "native-qa")]
    native_qa_watcher_trace("active_session", || {
        let scoped = roots
            .iter()
            .filter_map(|root| native_qa_watcher_trace_relative_path(root))
            .take(8)
            .collect::<Vec<_>>();
        format!(
            "registered_root_count={} scoped_roots={}",
            roots.len(),
            scoped.join("|")
        )
    });
    #[cfg(not(feature = "native-qa"))]
    let _ = roots;
}

fn event_to_payload_with_native_qa_trace(
    source: &'static str,
    event: Event,
) -> Option<FileWatchEvent> {
    #[cfg(not(feature = "native-qa"))]
    let _ = source;

    #[cfg(feature = "native-qa")]
    let trace_input = {
        let paths = event
            .paths
            .iter()
            .filter_map(|path| native_qa_watcher_trace_relative_path(path))
            .take(8)
            .collect::<Vec<_>>();
        let prefixes = event
            .paths
            .iter()
            .filter(|path| native_qa_watcher_trace_relative_path(path).is_some())
            .map(|path| native_qa_watcher_trace_path_prefix(path))
            .take(8)
            .collect::<Vec<_>>();
        let ignored = event
            .paths
            .iter()
            .filter(|path| is_ignored_path(path))
            .filter_map(|path| native_qa_watcher_trace_relative_path(path))
            .take(8)
            .collect::<Vec<_>>();
        (!paths.is_empty()).then(|| (format!("{:?}", event.kind), paths, prefixes, ignored))
    };

    let payload = event_to_payload(event);

    #[cfg(feature = "native-qa")]
    if let Some((kind, paths, prefixes, ignored)) = trace_input {
        let normalized = payload
            .as_ref()
            .map(|payload| {
                payload
                    .paths
                    .iter()
                    .filter_map(|path| native_qa_watcher_trace_relative_path(Path::new(path)))
                    .take(8)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        native_qa_watcher_trace("event_to_payload", || {
            format!(
                "source={source} kind={kind} raw_paths={} raw_path_prefixes={} normalized={} ignored={} result={}",
                paths.join("|"),
                prefixes.join("|"),
                normalized.join("|"),
                ignored.join("|"),
                if payload.is_some() {
                    "payload"
                } else {
                    "filtered"
                },
            )
        });
    }

    payload
}

#[derive(Debug, Error)]
enum WatcherError {
    #[error("watch path does not exist: {0}")]
    MissingPath(String),
    #[error("watch path is not a directory: {0}")]
    NotDirectory(String),
    #[error("notify error: {0}")]
    Notify(#[from] notify::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("tauri emit error: {0}")]
    Tauri(#[from] tauri::Error),
    #[error("failed to start watcher thread: {0}")]
    Thread(std::io::Error),
    #[error("Failed to persist watcher coverage loss")]
    Coverage,
    #[error("watcher state lock poisoned")]
    StateLock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsWatcherReloadFailure {
    RootSynchronization,
    RuntimeRestart,
    ReconciliationScheduling,
}

impl SettingsWatcherReloadFailure {
    pub(crate) const fn as_support_code(self) -> &'static str {
        match self {
            Self::RootSynchronization => "watcher_root_sync_failure",
            Self::RuntimeRestart => "watcher_runtime_failure",
            Self::ReconciliationScheduling => "watcher_reconciliation_schedule_failure",
        }
    }
}

impl std::fmt::Display for SettingsWatcherReloadFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_support_code())
    }
}

impl std::error::Error for SettingsWatcherReloadFailure {}

fn restart_and_schedule_for_settings(
    restart: impl FnOnce() -> Result<bool, SettingsWatcherReloadFailure>,
    schedule: impl FnOnce() -> Result<(), SettingsWatcherReloadFailure>,
) -> Result<bool, SettingsWatcherReloadFailure> {
    let restart_result = restart();
    native_qa_watcher_trace("settings_reload_restart", || match &restart_result {
        Ok(changed) => format!("result=success changed={changed}"),
        Err(error) => format!("result=failure code={}", error.as_support_code()),
    });
    let changed = restart_result?;
    let schedule_result = schedule();
    native_qa_watcher_trace(
        "settings_reload_reconciliation_schedule",
        || match &schedule_result {
            Ok(()) => "result=success".to_string(),
            Err(error) => format!("result=failure code={}", error.as_support_code()),
        },
    );
    schedule_result?;
    Ok(changed)
}

// Hints only. Re-observe each path in the owning root transaction instead of
// trusting delivery order or accepting a renderer-supplied stale/upsert action.
#[derive(Debug)]
struct FileWatchEvent {
    paths: Vec<String>,
    reconciliation_paths: Vec<String>,
    rename_paths: HashSet<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WatcherReadyEvent {
    pub roots: Vec<String>,
    pub recursive: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WatcherErrorEvent {
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WatcherReconciliationStatusEvent {
    pub scan_root_id: String,
    pub path: String,
    pub root_revision: i64,
    pub watcher_revision: i64,
    pub watcher_applied_revision: i64,
    pub pending: bool,
    pub needs_reconciliation: bool,
    pub watcher_rule_recovery_required: bool,
    pub health_status: String,
    pub active_run_id: Option<String>,
    pub last_event_at: Option<i64>,
    pub last_applied_at: Option<i64>,
    pub last_error_code: Option<String>,
    pub last_error_message: Option<String>,
    pub pending_batch: i64,
    pub timestamp: i64,
}

#[derive(Debug)]
enum WatcherInput {
    Notify(Event),
    Wake,
    Stop,
}

type ReconciliationRetryMap = HashMap<String, (i64, mpsc::Sender<()>)>;
type SharedReconciliationRetries = Arc<Mutex<ReconciliationRetryMap>>;

pub struct FileWatcherManager {
    session: Mutex<Option<WatcherSession>>,
    reload_lock: Mutex<()>,
    reconciliation_retries: SharedReconciliationRetries,
}

impl Default for FileWatcherManager {
    fn default() -> Self {
        Self {
            session: Mutex::new(None),
            reload_lock: Mutex::new(()),
            reconciliation_retries: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

impl Drop for FileWatcherManager {
    fn drop(&mut self) {
        self.cancel_reconciliation_retries();
    }
}

// Only the native worker owns the strong reference. This is a liveness
// check for the SQLite root ledger, never a second source of scan history.
type Registration = std::sync::Weak<LiveSubscription>;
type WatcherGap = (&'static str, String);

struct LiveSubscription {
    roots: HashSet<String>,
    gaps: Arc<Mutex<UnrecordedGaps>>,
}

// One instance per worker. Never hold this lock during a database call.
// A callback can enqueue another loss while an older gap is being persisted.
#[derive(Default)]
struct UnrecordedGaps {
    queued: Option<WatcherGap>,
    recording: bool,
    paths: HashSet<String>,
}

impl UnrecordedGaps {
    fn take(&mut self) -> Option<WatcherGap> {
        let gap = self.queued.take()?;
        self.recording = true;
        Some(gap)
    }

    fn recorded(&mut self) {
        self.recording = false;
        self.paths.clear();
    }

    fn covers(&self, path: &str) -> bool {
        self.queued.is_none() && !self.recording && !self.paths.contains(path)
    }
}

#[derive(Clone, Default)]
pub(crate) struct WatcherCoverage(Arc<Mutex<Option<Registration>>>);

/// A standalone database has no native lifecycle. Desktop recovery, however,
/// must fail closed from the first use of this shared database, even before
/// settings load. A poisoned lock already denies all coverage.
pub fn require_desktop_coverage(db: &Database) {
    if let Err(error) = db.watcher_coverage.bind(Registration::new()) {
        eprintln!("Could not initialize watcher coverage: {error}");
    }
}

impl WatcherCoverage {
    pub(crate) fn required(&self) -> bool {
        self.0.lock().map_or(true, |binding| binding.is_some())
    }

    fn bind(&self, registration: Registration) -> Result<(), WatcherError> {
        *self.0.lock().map_err(|_| WatcherError::StateLock)? = Some(registration);
        Ok(())
    }

    pub(crate) fn covers(&self, path: &str) -> bool {
        self.check(path, true)
    }

    pub(crate) fn registered(&self, path: &str) -> bool {
        self.check(path, false)
    }

    fn check(&self, path: &str, require_no_gap: bool) -> bool {
        let Ok(binding) = self.0.lock() else {
            return false;
        };
        // A standalone database has no desktop watcher lifecycle.
        let Some(registration) = binding.as_ref() else {
            return true;
        };
        registration.upgrade().is_some_and(|live| {
            let path = crate::path_identity::normalize_text_for_compare(path);
            live.roots.contains(&path)
                && (!require_no_gap || live.gaps.lock().is_ok_and(|gaps| gaps.covers(&path)))
        })
    }
}

struct WatcherSession {
    roots: Vec<PathBuf>,
    shutdown: Option<Box<dyn FnOnce() + Send + 'static>>,
    worker: Option<JoinHandle<()>>,
}

impl WatcherSession {
    fn new(roots: Vec<PathBuf>, shutdown: impl FnOnce() + Send + 'static) -> Self {
        Self {
            roots,
            shutdown: Some(Box::new(shutdown)),
            worker: None,
        }
    }

    fn with_worker(
        roots: Vec<PathBuf>,
        tx: SyncSender<WatcherInput>,
        stop: Arc<AtomicBool>,
        handle: JoinHandle<()>,
    ) -> Self {
        let thread = handle.thread().clone();
        let mut session = Self::new(roots, move || {
            stop.store(true, Ordering::Release);
            let _ = tx.try_send(WatcherInput::Stop);
            // Wake parked backoff even when the bounded queue is full.
            thread.unpark();
        });
        session.worker = Some(handle);
        session
    }

    fn is_running(&self) -> bool {
        self.worker
            .as_ref()
            .is_none_or(|worker| !worker.is_finished())
    }
}

impl Drop for WatcherSession {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            shutdown();
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl FileWatcherManager {
    fn cancel_reconciliation_retries(&self) {
        let Ok(mut retries) = self.reconciliation_retries.lock() else {
            return;
        };
        for (_, (_, cancel)) in retries.drain() {
            let _ = cancel.send(());
        }
    }

    fn cancel_reconciliation_retry(&self, root_id: &str) {
        let Ok(mut retries) = self.reconciliation_retries.lock() else {
            return;
        };
        if let Some((_, cancel)) = retries.remove(root_id) {
            let _ = cancel.send(());
        }
    }

    fn schedule_reconciliation_retry<R: Runtime>(
        &self,
        app: AppHandle<R>,
        db: Database,
        jobs: ScanJobManager,
        dedupe_jobs: DedupeJobManager,
        root_id: String,
        retry_at: i64,
    ) {
        // The durable retry timestamp is authoritative; this is one cancellable wake, not a poll.
        let (cancel_tx, cancel_rx) = mpsc::channel();
        let mut retries = match self.reconciliation_retries.lock() {
            Ok(retries) => retries,
            Err(_) => {
                emit_file_watcher_error(
                    &app,
                    "Unable to schedule watcher reconciliation retry.".to_string(),
                );
                return;
            }
        };
        if retries
            .get(&root_id)
            .is_some_and(|(existing_retry_at, _)| *existing_retry_at == retry_at)
        {
            return;
        }
        let previous = retries.insert(root_id.clone(), (retry_at, cancel_tx));
        drop(retries);
        if let Some((_, cancel)) = previous {
            let _ = cancel.send(());
        }

        let retries = Arc::clone(&self.reconciliation_retries);
        let timer_root_id = root_id.clone();
        let app_for_retry = app.clone();
        let spawn_result = thread::Builder::new()
            .name("fylura-watcher-retry".to_string())
            .spawn(move || {
                let delay = Duration::from_secs(
                    retry_at.saturating_sub(current_unix_seconds()).max(0) as u64,
                );
                if !matches!(
                    cancel_rx.recv_timeout(delay),
                    Err(RecvTimeoutError::Timeout)
                ) {
                    return;
                }

                let is_current = match retries.lock() {
                    Ok(mut retries) => {
                        if retries
                            .get(&timer_root_id)
                            .is_some_and(|(current_retry_at, _)| *current_retry_at == retry_at)
                        {
                            retries.remove(&timer_root_id);
                            true
                        } else {
                            false
                        }
                    }
                    Err(_) => false,
                };
                if !is_current {
                    return;
                }

                if let Err(error) = crate::scanner::schedule_watcher_reconciliation_roots(
                    app_for_retry.clone(),
                    db,
                    jobs,
                    dedupe_jobs,
                    vec![timer_root_id],
                ) {
                    emit_file_watcher_error(&app_for_retry, error);
                }
            });
        if let Err(error) = spawn_result {
            if let Ok(mut retries) = self.reconciliation_retries.lock() {
                if retries
                    .get(&root_id)
                    .is_some_and(|(current_retry_at, _)| *current_retry_at == retry_at)
                {
                    retries.remove(&root_id);
                }
            }
            emit_file_watcher_error(
                &app,
                format!("Unable to start watcher reconciliation retry: {error}"),
            );
        }
    }

    fn restart_backend<R: Runtime>(
        &self,
        app: AppHandle<R>,
        paths: Vec<PathBuf>,
        db: Database,
        jobs: ScanJobManager,
        dedupe_jobs: DedupeJobManager,
    ) -> Result<bool, WatcherError> {
        let mut roots = Vec::new();
        for path in paths {
            // One root may disappear or lose permission after the preflight.
            match normalize_watch_root(&path) {
                Ok(root) => {
                    if !roots.contains(&root) {
                        roots.push(root);
                    }
                }
                Err(_) => emit_file_watcher_error(&app, "watcher_registration_failed".into()),
            }
        }
        let gap_app = app.clone();
        let gap_db = db.clone();
        if roots.is_empty() {
            db.watcher_coverage.bind(Registration::new())?;
        }
        self.restart_with_roots(
            roots,
            |roots| {
                start_backend_watcher_session(app, roots, db, jobs, dedupe_jobs, |watcher, root| {
                    watcher.watch(root, RecursiveMode::Recursive)
                })
            },
            move |old_roots, _| {
                if old_roots.is_empty() {
                    return Ok(());
                }
                // Never install a replacement over an unrecorded handoff.
                mark_all_roots_for_reconciliation(&gap_app, &gap_db, || {
                    gap_db.record_watcher_reload_gap()
                })
            },
        )
    }

    fn restart_with_roots(
        &self,
        roots: Vec<PathBuf>,
        start: impl FnOnce(Vec<PathBuf>) -> Result<WatcherSession, WatcherError>,
        on_handoff_gap: impl Fn(&[PathBuf], &[PathBuf]) -> Result<(), WatcherError>,
    ) -> Result<bool, WatcherError> {
        let _reload_guard = self
            .reload_lock
            .lock()
            .map_err(|_| WatcherError::StateLock)?;
        let mut session = self.session.lock().map_err(|_| WatcherError::StateLock)?;
        if session
            .as_ref()
            .is_some_and(|current| current.roots == roots && current.is_running())
        {
            trace_native_qa_active_roots(&roots);
            return Ok(false);
        }
        let previous = session.take();
        let previous_roots = previous
            .as_ref()
            .map(|current| current.roots.clone())
            .unwrap_or_default();
        drop(session);
        drop(previous);

        let had_previous = !previous_roots.is_empty();
        if had_previous {
            on_handoff_gap(&previous_roots, &roots)?;
        }
        if roots.is_empty() {
            return Ok(true);
        }

        let next = match start(roots.clone()) {
            Ok(next) => next,
            Err(error) => {
                native_qa_watcher_trace("session_install", || "result=failed".to_string());
                if !had_previous {
                    on_handoff_gap(&previous_roots, &roots)?;
                }
                return Err(error);
            }
        };
        let mut session = self.session.lock().map_err(|_| WatcherError::StateLock)?;
        trace_native_qa_active_roots(&next.roots);
        *session = Some(next);
        Ok(true)
    }

    pub fn active_roots(&self) -> Result<Vec<PathBuf>, String> {
        self.session
            .lock()
            .map(|session| {
                session
                    .as_ref()
                    .filter(|session| session.is_running())
                    .map(|session| session.roots.clone())
                    .unwrap_or_default()
            })
            .map_err(|_| WatcherError::StateLock.to_string())
    }
}

pub(crate) fn schedule_reconciliation_retry<R: Runtime>(
    app: AppHandle<R>,
    db: Database,
    jobs: ScanJobManager,
    dedupe_jobs: DedupeJobManager,
    root_id: String,
    retry_at: i64,
) {
    if let Some(manager) = app.try_state::<FileWatcherManager>() {
        manager.schedule_reconciliation_retry(
            app.clone(),
            db,
            jobs,
            dedupe_jobs,
            root_id,
            retry_at,
        );
    } else {
        eprintln!("Watcher reconciliation retry has no active watcher manager state.");
    }
}

pub(crate) fn cancel_reconciliation_retry<R: Runtime>(app: &AppHandle<R>, root_id: &str) {
    if let Some(manager) = app.try_state::<FileWatcherManager>() {
        manager.cancel_reconciliation_retry(root_id);
    }
}

// Cold start restores subscriptions only. Even previously pending roots
// must wait for an authorized reconciliation opportunity (ADR-0016).
pub fn initialize_file_watcher<R: Runtime>(
    app: AppHandle<R>,
    manager: &FileWatcherManager,
    db: &Database,
    jobs: &ScanJobManager,
    dedupe_jobs: &DedupeJobManager,
    settings: &AppSettings,
) {
    let start = || -> Result<(), String> {
        // Bind before the first fallible database operation so a missed
        // startup event cannot leave a healthy projection after hydration.
        db.watcher_coverage
            .bind(Registration::new())
            .map_err(|e| e.to_string())?;
        db.sync_file_library_watcher_roots(&settings.default_scan_folders)
            .map_err(|_| "watcher_root_sync_failure")?;
        db.recover_watcher_coverage()
            .map_err(|_| "watcher_recovery_failure")?;
        restart_configured_watcher(&app, manager, db, jobs, dedupe_jobs, settings)
            .map_err(|e| e.to_string())?;
        Ok(())
    };
    if let Err(error) = start() {
        eprintln!("File watcher init failed (non-fatal): {error}");
        emit_file_watcher_error(&app, error);
    }
}

fn restart_configured_watcher<R: Runtime>(
    app: &AppHandle<R>,
    manager: &FileWatcherManager,
    db: &Database,
    jobs: &ScanJobManager,
    dedupe_jobs: &DedupeJobManager,
    settings: &AppSettings,
) -> Result<bool, SettingsWatcherReloadFailure> {
    manager.cancel_reconciliation_retries();
    let mut paths = existing_watch_paths_from_default_scan_folders(&settings.default_scan_folders);
    if !paths.is_empty() {
        let conn = db
            .conn()
            .map_err(|_| SettingsWatcherReloadFailure::RootSynchronization)?;
        paths.retain(|path| {
            crate::settings::root_is_verified(&conn, &path.to_string_lossy(), true).unwrap_or(false)
        });
    }
    let changed = manager
        .restart_backend(
            app.clone(),
            paths,
            db.clone(),
            jobs.clone(),
            dedupe_jobs.clone(),
        )
        .map_err(|_| SettingsWatcherReloadFailure::RuntimeRestart)?;
    for root in db
        .list_watcher_root_configs()
        .map_err(|_| SettingsWatcherReloadFailure::RootSynchronization)?
    {
        let registered = db.watcher_coverage.covers(&root.path)
            && db.conn().is_ok_and(|c| {
                crate::settings::root_is_verified(&c, &root.path, true).unwrap_or(false)
            });
        if !registered {
            if let Some((code, message)) =
                crate::scanner::watcher_root_unavailable(Path::new(&root.path))
            {
                db.mark_watcher_root_missing(&root.id, code, message)
                    .map_err(|_| SettingsWatcherReloadFailure::RootSynchronization)?;
            }
        }
        // Publish the actual per-root registration result, never the
        // temporary offline state between startup and listener installation.
        if changed || !registered {
            emit_watcher_reconciliation_status(app, db, &root.id, None);
        }
    }
    if changed {
        let active = manager
            .active_roots()
            .map_err(|_| SettingsWatcherReloadFailure::RuntimeRestart)?;
        emit_watcher_ready(
            app,
            active.iter().map(|path| normalize_path(path)).collect(),
        )
        .map_err(|_| SettingsWatcherReloadFailure::RuntimeRestart)?;
    }
    Ok(changed)
}

pub fn reload_file_watcher_for_settings<R: Runtime>(
    app: AppHandle<R>,
    manager: &FileWatcherManager,
    db: &Database,
    jobs: &ScanJobManager,
    dedupe_jobs: &DedupeJobManager,
    settings: &AppSettings,
) -> Result<bool, String> {
    reload_file_watcher_for_settings_with_stage(app, manager, db, jobs, dedupe_jobs, settings)
        .map_err(|failure| failure.as_support_code().to_string())
}

pub(crate) fn reload_file_watcher_for_settings_with_stage<R: Runtime>(
    app: AppHandle<R>,
    manager: &FileWatcherManager,
    db: &Database,
    jobs: &ScanJobManager,
    dedupe_jobs: &DedupeJobManager,
    settings: &AppSettings,
) -> Result<bool, SettingsWatcherReloadFailure> {
    db.sync_file_library_watcher_roots(&settings.default_scan_folders)
        .map_err(|_| SettingsWatcherReloadFailure::RootSynchronization)?;
    // Settings save also retries startup if synchronization or recovery
    // failed before a native session could be established.
    if manager
        .active_roots()
        .map_err(|_| SettingsWatcherReloadFailure::RuntimeRestart)?
        .is_empty()
    {
        db.watcher_coverage
            .bind(Registration::new())
            .map_err(|_| SettingsWatcherReloadFailure::RuntimeRestart)?;
        db.recover_watcher_coverage()
            .map_err(|_| SettingsWatcherReloadFailure::RootSynchronization)?;
    }
    restart_and_schedule_for_settings(
        || restart_configured_watcher(&app, manager, db, jobs, dedupe_jobs, settings),
        || {
            crate::scanner::schedule_watcher_reconciliations(
                app.clone(),
                db.clone(),
                jobs.clone(),
                dedupe_jobs.clone(),
            )
            .map(|_| ())
            .map_err(|_| SettingsWatcherReloadFailure::ReconciliationScheduling)
        },
    )
}

pub(crate) fn stop_file_watcher_for_shutdown(
    manager: &FileWatcherManager,
    db: &Database,
) -> Result<(), String> {
    manager.cancel_reconciliation_retries();
    manager
        .restart_with_roots(Vec::new(), |_| unreachable!(), |_, _| Ok(()))
        .map_err(|e| e.to_string())?;
    db.watcher_coverage
        .bind(Registration::new())
        .map_err(|e| e.to_string())?;
    db.record_watcher_shutdown_gap()
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn suspend_file_watcher_for_lifecycle<R: Runtime>(
    app: AppHandle<R>,
    manager: &FileWatcherManager,
    db: &Database,
    jobs: &ScanJobManager,
    dedupe_jobs: &DedupeJobManager,
) -> Result<bool, String> {
    manager.cancel_reconciliation_retries();
    manager
        .restart_backend(
            app,
            Vec::new(),
            db.clone(),
            jobs.clone(),
            dedupe_jobs.clone(),
        )
        .map_err(|error| error.to_string())
}

pub fn watch_paths_from_default_scan_folders(folders: &[ScanRootSetting]) -> Vec<PathBuf> {
    folders
        .iter()
        .filter(|root| root.enabled)
        .map(|root| root.path.trim())
        .filter(|path| !path.is_empty() && looks_absolute_path(path))
        .map(PathBuf::from)
        .collect()
}

pub fn existing_watch_paths_from_default_scan_folders(folders: &[ScanRootSetting]) -> Vec<PathBuf> {
    watch_paths_from_default_scan_folders(folders)
        .into_iter()
        .filter(|path| {
            std::fs::symlink_metadata(path).is_ok_and(|metadata| {
                metadata.is_dir()
                    && crate::path_filter::managed_entry(path, &metadata)
                        == crate::path_filter::ManagedEntry::Allowed
            })
        })
        .collect()
}

pub fn emit_file_watcher_error<R: Runtime>(app: &AppHandle<R>, message: String) {
    let _ = app.emit(WATCHER_ERROR_EVENT_NAME, WatcherErrorEvent { message });
}

fn start_backend_watcher_session<R: Runtime>(
    app: AppHandle<R>,
    roots: Vec<PathBuf>,
    db: Database,
    jobs: ScanJobManager,
    dedupe_jobs: DedupeJobManager,
    mut register: impl FnMut(&mut notify::RecommendedWatcher, &Path) -> notify::Result<()>,
) -> Result<WatcherSession, WatcherError> {
    // This is reached after the previous subscription has stopped. A failed
    // first registration must also opt into the listener health check.
    db.watcher_coverage.bind(Registration::new())?;
    let (tx, rx) = mpsc::sync_channel::<WatcherInput>(WATCHER_CHANNEL_CAPACITY);
    let stop_tx = tx.clone();
    let stop_requested = Arc::new(AtomicBool::new(false));
    let gaps = Arc::new(Mutex::new(UnrecordedGaps::default()));
    let callback_gaps = Arc::clone(&gaps);

    let mut watcher = recommended_watcher(move |event| {
        trace_native_qa_notify("backend", &event);
        enqueue_backend_event(&tx, &callback_gaps, event);
    })?;

    let registered =
        register_native_watcher_roots(&roots, |root| register(&mut watcher, root), thread::sleep)?;
    if registered.len() != roots.len() {
        emit_file_watcher_error(&app, "watcher_registration_failed".to_string());
    }
    let live = Arc::new(LiveSubscription {
        roots: registered
            .iter()
            .map(|p| crate::path_identity::normalize_for_compare(p))
            .collect(),
        gaps: Arc::clone(&gaps),
    });
    // A snapshot already running when this listener was attached may have
    // missed a change. Fence it before publishing the registration. Changes
    // after watch() are already queued, including the overflow signal.
    let running = db
        .list_scan_roots()
        .map_err(|_| WatcherError::Coverage)?
        .into_iter()
        .filter(|root| {
            root.active_run_id.is_some()
                && live
                    .roots
                    .contains(&crate::path_identity::normalize_text_for_compare(
                        &root.normalized_path,
                    ))
        })
        .map(|root| root.id)
        .collect::<HashSet<_>>();
    if !running.is_empty() {
        db.record_watcher_gap(
            Some(&running),
            "watcher_registration_gap",
            "Scan overlapped a listener change. Reconciliation is required.",
        )
        .map_err(|_| WatcherError::Coverage)?;
    }
    let registration = Arc::downgrade(&live);
    let coverage = db.watcher_coverage.clone();

    let (installed, wait_for_install) = mpsc::channel();
    let loop_stop_requested = Arc::clone(&stop_requested);
    let handle = thread::Builder::new()
        .name("fylura-file-watcher-backend".to_string())
        .spawn(move || {
            let _watcher = watcher;
            let _live = live;
            if wait_for_install.recv() != Ok(true) {
                return;
            }
            run_backend_watcher_loop(app, rx, loop_stop_requested, db, jobs, dedupe_jobs, gaps)
        })
        .map_err(WatcherError::Thread)?;

    let session = WatcherSession::with_worker(registered, stop_tx, stop_requested, handle);
    let bound = coverage.bind(registration);
    installed
        .send(bound.is_ok())
        .map_err(|_| WatcherError::Coverage)?;
    bound?;
    Ok(session)
}

// Retry as a batch: the delay is bounded independently of the root count.
// A failed root must neither uninstall its siblings nor appear in ready events.
// A later explicit reload can retry because active and requested roots differ.
fn register_native_watcher_roots(
    roots: &[PathBuf],
    mut register: impl FnMut(&Path) -> notify::Result<()>,
    mut pause: impl FnMut(Duration),
) -> Result<Vec<PathBuf>, WatcherError> {
    let mut pending: Vec<_> = roots.iter().collect();
    let mut registered = HashSet::new();
    let mut last_error = None;
    for delay in [
        Duration::ZERO,
        WATCHER_RETRY_DELAYS[0],
        WATCHER_RETRY_DELAYS[1],
    ] {
        if pending.is_empty() {
            break;
        }
        if !delay.is_zero() {
            pause(delay);
        }
        pending.retain(|root| {
            let scoped_path = native_qa_watcher_trace_relative_path(root);
            if let Some(path) = scoped_path.as_deref() {
                native_qa_watcher_trace("watch_registration_attempt", || {
                    format!("path={path} recursive=true")
                });
            }
            let result = register(root);
            if let Some(path) = scoped_path {
                native_qa_watcher_trace("watch_registration_result", || {
                    let result = if result.is_ok() { "success" } else { "error" };
                    format!("path={path} result={result}")
                });
            }
            if let Err(error) = result {
                last_error = Some(error);
                return true;
            }
            registered.insert(*root);
            false
        });
    }
    if registered.is_empty() {
        if let Some(error) = last_error {
            return Err(error.into());
        }
    }
    native_qa_watcher_trace("watch_registration_complete", || {
        format!("registered_root_count={}", registered.len())
    });
    // Keep the requested order even when a retry succeeded.
    Ok(roots
        .iter()
        .filter(|root| registered.contains(*root))
        .cloned()
        .collect())
}

fn emit_watcher_ready<R: Runtime>(
    app: &AppHandle<R>,
    roots: Vec<String>,
) -> Result<(), WatcherError> {
    app.emit(
        WATCHER_READY_EVENT_NAME,
        WatcherReadyEvent {
            roots,
            recursive: true,
        },
    )?;
    Ok(())
}

fn recv_watcher_input(
    rx: &Receiver<WatcherInput>,
    stop_requested: &AtomicBool,
) -> Option<WatcherInput> {
    if stop_requested.load(Ordering::Acquire) {
        return None;
    }
    match rx.recv() {
        Ok(WatcherInput::Stop) => None,
        Ok(input) if stop_requested.load(Ordering::Acquire) => {
            drop(input);
            None
        }
        Ok(input) => Some(input),
        Err(_) => None,
    }
}

fn enqueue_backend_event(
    tx: &SyncSender<WatcherInput>,
    gaps: &Mutex<UnrecordedGaps>,
    event: notify::Result<Event>,
) {
    let gap = match event {
        Ok(event) if event.need_rescan() => (
            "watcher_native_rescan",
            "Native watcher reported missed events.".into(),
        ),
        Err(error) => ("watcher_notify_error", error.to_string()),
        Ok(event) => {
            let queued = tx.try_send(WatcherInput::Notify(event));
            trace_native_qa_notify_queue("backend", &queued);
            if !matches!(queued, Err(TrySendError::Full(_))) {
                return;
            }
            (
                "watcher_overflow",
                "The bounded watcher queue overflowed. A managed scan is required.".into(),
            )
        }
    };
    let mut state = gaps
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.queued.is_none() {
        state.queued = Some(gap);
        // The original queue may already have drained since try_send failed.
        // A full queue here also guarantees a wake.
        let _ = tx.try_send(WatcherInput::Wake);
    }
}

pub(crate) fn bounded_retry<T, E>(
    max_attempts: usize,
    operation: impl FnMut() -> Result<T, E>,
    mut delay: impl FnMut(usize),
) -> Result<T, E> {
    bounded_retry_while(max_attempts, operation, |attempt| {
        delay(attempt);
        true
    })
}

fn bounded_retry_while<T, E>(
    max_attempts: usize,
    mut operation: impl FnMut() -> Result<T, E>,
    mut wait_to_retry: impl FnMut(usize) -> bool,
) -> Result<T, E> {
    let mut attempt = 0;
    loop {
        match operation() {
            Ok(value) => return Ok(value),
            Err(error) => {
                if attempt + 1 >= max_attempts || !wait_to_retry(attempt) {
                    return Err(error);
                }
                attempt += 1;
            }
        }
    }
}

fn retry_watcher_while_running<T>(
    stop_requested: &AtomicBool,
    max_attempts: usize,
    delays: &[Duration],
    operation: impl FnMut() -> Result<T, DbError>,
) -> Result<T, DbError> {
    if stop_requested.load(Ordering::Acquire) {
        return Err(DbError::Validation("watcher_stopped".into()));
    }
    bounded_retry_while(max_attempts, operation, |attempt| {
        let deadline = Instant::now() + delays[attempt.min(delays.len() - 1)];
        while !stop_requested.load(Ordering::Acquire) {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return true;
            };
            // A spurious wake must not shorten the backoff.
            thread::park_timeout(remaining);
        }
        false
    })
}

/// Pending work is bounded by the configured roots. A dropped event with no
/// reliable root replaces individual paths with one full reconciliation.
#[derive(Default)]
struct PendingWatcherRecovery {
    gap: Option<WatcherGap>,
    gaps: Arc<Mutex<UnrecordedGaps>>,
    unrecorded: HashSet<String>,
    to_schedule: HashSet<String>,
}

impl PendingWatcherRecovery {
    fn is_empty(&self) -> bool {
        self.gap.is_none() && self.unrecorded.is_empty() && self.to_schedule.is_empty()
    }

    fn recover<R: Runtime>(
        &mut self,
        app: &AppHandle<R>,
        db: &Database,
        jobs: &ScanJobManager,
        dedupe_jobs: &DedupeJobManager,
    ) -> Result<(), String> {
        if self.gap.is_some() || !self.unrecorded.is_empty() {
            let recorded = match &self.gap {
                Some((code, message)) => db.record_watcher_gap(None, code, message),
                None => db.record_watcher_gap(
                    Some(&self.unrecorded),
                    "watcher_batch_not_recorded",
                    "Unable to record the watcher batch.",
                ),
            }
            .map_err(|error| error.to_string())?;
            // The committed watcher revision now fences any older scan.
            self.gaps.lock().map_err(|_| "watcher_gap_lock")?.recorded();
            for root_id in &recorded {
                emit_watcher_reconciliation_status(app, db, root_id, None);
            }
            // Retrying a failed dispatch must not keep advancing the clock.
            self.to_schedule.extend(recorded);
            self.gap = None;
            self.unrecorded.clear();
        }
        if !self.to_schedule.is_empty() {
            let roots = db
                .list_watcher_root_configs()
                .map_err(|error| error.to_string())?
                .into_iter()
                .filter(|root| self.to_schedule.contains(&root.id))
                .map(|root| root.id)
                .collect::<Vec<_>>();
            if !roots.is_empty() {
                crate::scanner::schedule_watcher_reconciliation_roots(
                    app.clone(),
                    db.clone(),
                    jobs.clone(),
                    dedupe_jobs.clone(),
                    roots,
                )?;
            }
            self.to_schedule.clear();
        }
        Ok(())
    }
}

fn run_backend_watcher_loop<R: Runtime>(
    app: AppHandle<R>,
    rx: Receiver<WatcherInput>,
    stop_requested: Arc<AtomicBool>,
    db: Database,
    jobs: ScanJobManager,
    dedupe_jobs: DedupeJobManager,
    gaps: Arc<Mutex<UnrecordedGaps>>,
) {
    let mut pending = PendingWatcherRecovery {
        gaps,
        ..Default::default()
    };
    let mut retry_at = None;
    let mut failures = 0_u32;
    loop {
        if stop_requested.load(Ordering::Acquire) {
            break;
        }

        let loss = pending
            .gaps
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(gap) = loss {
            if gap.0 == "watcher_overflow" {
                emit_file_watcher_error(
                    &app,
                    "File watcher overflowed its bounded queue. Reconciliation is pending.".into(),
                );
            }
            pending.gap = Some(gap);
        }

        if !pending.is_empty() && retry_at.is_none_or(|deadline| Instant::now() >= deadline) {
            match pending.recover(&app, &db, &jobs, &dedupe_jobs) {
                Ok(()) => {
                    retry_at = None;
                    failures = 0;
                }
                Err(error) => {
                    if failures == 0 {
                        emit_file_watcher_error(&app, error);
                    }
                    let delay = Duration::from_secs(1 << failures.min(5));
                    failures = failures.saturating_add(1);
                    retry_at = Some(Instant::now() + delay);
                }
            }
        }

        // Wake only for unrecorded work. A healthy listener remains blocked
        // until the next filesystem event or explicit stop.
        let input = if let Some(deadline) = retry_at {
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(input) => Some(input),
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => None,
            }
        } else {
            recv_watcher_input(&rx, &stop_requested)
        };
        let event = match input {
            Some(WatcherInput::Notify(event)) => event,
            Some(WatcherInput::Wake) => continue,
            _ => break,
        };
        let mut payloads = Vec::new();
        payloads.extend(event_to_payload_with_native_qa_trace("backend", event));
        let deadline = Instant::now() + WATCHER_COALESCE_WINDOW;
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            if stop_requested.load(Ordering::Acquire) {
                return;
            }
            match rx.recv_timeout(remaining) {
                Ok(WatcherInput::Notify(event)) => {
                    payloads.extend(event_to_payload_with_native_qa_trace("backend", event))
                }
                Ok(WatcherInput::Wake) => break,
                Ok(WatcherInput::Stop) => return,
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
            }
        }
        if pending.gap.is_none() {
            if let Some(payload) = coalesce_payloads(payloads) {
                process_backend_payload(
                    &app,
                    &db,
                    &jobs,
                    &dedupe_jobs,
                    payload,
                    &mut pending,
                    &stop_requested,
                );
            }
        }
    }
}

fn process_backend_payload<R: Runtime>(
    app: &AppHandle<R>,
    db: &Database,
    jobs: &ScanJobManager,
    dedupe_jobs: &DedupeJobManager,
    payload: FileWatchEvent,
    pending: &mut PendingWatcherRecovery,
    stop_requested: &AtomicBool,
) {
    if stop_requested.load(Ordering::Acquire) {
        return;
    }
    native_qa_watcher_trace("coalesced_payload", || {
        let paths = payload
            .paths
            .iter()
            .filter_map(|path| native_qa_watcher_trace_relative_path(Path::new(path)))
            .take(8)
            .collect::<Vec<_>>();
        let extended_prefix_count = payload
            .paths
            .iter()
            .filter(|path| path.starts_with("//?/"))
            .count();
        format!(
            "path_count={} scoped_paths={} extended_prefix_count={}",
            payload.paths.len(),
            paths.join("|"),
            extended_prefix_count,
        )
    });
    let Ok(configs) = retry_watcher_while_running(stop_requested, 3, &WATCHER_RETRY_DELAYS, || {
        db.list_watcher_root_configs()
    }) else {
        if stop_requested.load(Ordering::Acquire) {
            return;
        }
        // The event cannot be assigned without the current root list. Prefer
        // durable reconciliation over silently discarding an unknown subset.
        pending
            .gaps
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .recording = true;
        pending.gap = Some((
            "watcher_root_read_failed",
            "Watcher root lookup failed before the batch could be recorded.".into(),
        ));
        emit_file_watcher_error(app, "Unable to load managed watcher roots.".to_string());
        return;
    };
    native_qa_watcher_trace("routing_configs", || {
        let scoped = configs
            .iter()
            .filter_map(|root| {
                native_qa_watcher_trace_relative_path(Path::new(&root.path))
                    .map(|path| format!("{}:{path}", root.id))
            })
            .take(16)
            .collect::<Vec<_>>();
        format!("config_count={} scoped={}", configs.len(), scoped.join("|"))
    });
    let directory_paths = payload
        .reconciliation_paths
        .iter()
        .map(|path| normalize_path(&PathBuf::from(path)))
        .collect::<HashSet<_>>();
    let paths = payload
        .paths
        .iter()
        .map(|path| normalize_path(&PathBuf::from(path)))
        .filter(|path| !is_ignored_path(Path::new(path)))
        .collect::<HashSet<_>>();
    let mut grouped = HashMap::<String, Vec<String>>::new();
    let mut ambiguous = HashMap::<String, Vec<String>>::new();
    let mut roots_requiring_reconciliation = HashSet::new();

    for path in paths {
        if stop_requested.load(Ordering::Acquire) {
            return;
        }
        let matches = configs
            .iter()
            .filter(|root| path_within_root(&root.path, &path))
            .collect::<Vec<_>>();
        if let Some(relative) = native_qa_watcher_trace_relative_path(Path::new(&path)) {
            native_qa_watcher_trace("root_route", || {
                format!(
                    "path={relative} match_count={} root_ids={}",
                    matches.len(),
                    matches
                        .iter()
                        .map(|root| root.id.as_str())
                        .collect::<Vec<_>>()
                        .join("|"),
                )
            });
        }
        match matches.as_slice() {
            [root] => {
                let candidate = Path::new(&path);
                if !ManagedPathFilter::new(Path::new(&root.path))
                    .excludes(candidate, candidate.is_dir())
                {
                    grouped.entry(root.id.clone()).or_default().push(path);
                }
            }
            [] => {}
            _ => {
                for root in matches {
                    ambiguous
                        .entry(root.id.clone())
                        .or_default()
                        .push(path.clone());
                }
            }
        }
    }

    for (root_id, paths) in ambiguous {
        if stop_requested.load(Ordering::Acquire) {
            return;
        }
        let Some(batch) = begin_watcher_batch(app, db, &root_id, &configs, pending, stop_requested)
        else {
            continue;
        };
        let message = format!(
            "Watcher path batch is ambiguous across managed roots: {}",
            paths.join(", ")
        );
        let _ = db.mark_watcher_reconciliation(&root_id, "ambiguous_root", &message);
        emit_watcher_reconciliation_status(app, db, &root_id, Some(batch.watcher_revision));
        roots_requiring_reconciliation.insert(root_id);
    }

    for (root_id, mut paths) in grouped {
        if stop_requested.load(Ordering::Acquire) {
            return;
        }
        let oversized = paths.len() > WATCHER_BATCH_LIMIT;
        if oversized {
            paths.truncate(WATCHER_BATCH_LIMIT);
        }
        let Some(batch) = begin_watcher_batch(app, db, &root_id, &configs, pending, stop_requested)
        else {
            continue;
        };
        trace_native_qa_durable_root_state(db, &root_id);
        let mut should_reconcile = false;
        native_qa_watcher_trace("exact_mutation_attempt", || {
            format!("root_id={root_id} path_count={}", paths.len())
        });
        let result = apply_watcher_exact_mutations_with_retry(
            db,
            &root_id,
            batch.watcher_revision,
            &paths,
            &directory_paths,
            &payload.rename_paths,
            stop_requested,
        );
        match result {
            Ok(result) => {
                native_qa_watcher_trace("exact_mutation_result", || {
                    format!(
                        "root_id={root_id} result=success upserted_count={} reconciliation_required={}",
                        result.upserted_paths.len(),
                        result.reconciliation_required,
                    )
                });
                trace_native_qa_durable_root_state(db, &root_id);
                let mut reconciliation_required = result.reconciliation_required || oversized;
                let mut rule_warning = None;
                if let Some(warning) = result.warning.as_deref() {
                    let _ = db.record_watcher_warning(&root_id, "watcher_partial_update", warning);
                    emit_file_watcher_error(app, warning.to_string());
                }
                if !result.upserted_paths.is_empty() {
                    match execute_rules_for_paths_with_retry(
                        db,
                        &result.upserted_paths,
                        stop_requested,
                    ) {
                        Ok(_) => {}
                        Err(_) if stop_requested.load(Ordering::Acquire) => {
                            // Exact mutations already committed. Keep rule recovery
                            // pending even if the next scan sees unchanged files.
                            let _ = db.mark_watcher_reconciliation(
                                &root_id,
                                "watcher_rule_failure",
                                "Watcher stopped before rule processing completed.",
                            );
                            return;
                        }
                        Err(error) => {
                            let message = error.to_string();
                            rule_warning = Some(message.clone());
                            reconciliation_required = true;
                            emit_file_watcher_error(app, message);
                        }
                    }
                }
                if reconciliation_required {
                    let message = if oversized {
                        "Watcher event batch exceeded the bounded mutation batch; a full reconciliation is required."
                    } else if let Some(rule_warning) = rule_warning.as_deref() {
                        rule_warning
                    } else {
                        result.warning.as_deref().unwrap_or(
                            "Watcher directory or ambiguous event requires reconciliation.",
                        )
                    };
                    let _ = db.mark_watcher_reconciliation(
                        &root_id,
                        "watcher_reconciliation_required",
                        message,
                    );
                    should_reconcile = true;
                } else if !db
                    .complete_applied_watcher_batch(&batch, &result)
                    .unwrap_or(false)
                {
                    let _ = db.mark_watcher_reconciliation(
                        &root_id,
                        "watcher_revision_cas_failed",
                        "Watcher applied revision CAS failed; a full reconciliation is required.",
                    );
                    should_reconcile = true;
                }
                if let Some(message) = rule_warning {
                    let _ = db.record_watcher_warning(&root_id, "watcher_rule_failure", &message);
                }
            }
            // Do not publish the unapplied revision. The handoff gap or
            // startup reconciliation will pick it up.
            Err(_) if stop_requested.load(Ordering::Acquire) => return,
            Err(error) => {
                native_qa_watcher_trace("exact_mutation_result", || {
                    format!("root_id={root_id} result=error")
                });
                let message = error.to_string();
                let _ =
                    db.mark_watcher_reconciliation(&root_id, "watcher_mutation_failed", &message);
                emit_file_watcher_error(app, message);
                should_reconcile = true;
            }
        }
        trace_native_qa_durable_root_state(db, &root_id);
        emit_watcher_reconciliation_status(app, db, &root_id, Some(batch.watcher_revision));
        if should_reconcile {
            roots_requiring_reconciliation.insert(root_id);
        }
    }

    if !stop_requested.load(Ordering::Acquire) && !roots_requiring_reconciliation.is_empty() {
        if let Err(error) = crate::scanner::schedule_watcher_reconciliation_roots(
            app.clone(),
            db.clone(),
            jobs.clone(),
            dedupe_jobs.clone(),
            roots_requiring_reconciliation.iter().cloned().collect(),
        ) {
            pending.to_schedule.extend(roots_requiring_reconciliation);
            emit_file_watcher_error(app, error);
        }
    }
}

fn trace_native_qa_durable_root_state(db: &Database, root_id: &str) {
    #[cfg(feature = "native-qa")]
    {
        let Ok(conn) = db.conn() else {
            native_qa_watcher_trace("durable_root_state", || {
                format!("root_id={root_id} result=read_error")
            });
            return;
        };
        let state = conn.query_row(
            "SELECT watcher_revision, watcher_applied_revision, library_change_revision, watcher_last_event_at FROM scan_roots WHERE id=?1",
            [root_id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                ))
            },
        );
        native_qa_watcher_trace("durable_root_state", || {
            match state {
            Ok((watcher, applied, library, last_event)) => format!(
                "root_id={root_id} watcher_revision={watcher} watcher_applied_revision={applied} library_change_revision={library} watcher_last_event_at={last_event:?}"
            ),
            Err(_) => format!("root_id={root_id} result=query_error"),
        }
        });
    }
    #[cfg(not(feature = "native-qa"))]
    let _ = (db, root_id);
}

fn apply_watcher_exact_mutations_with_retry(
    db: &Database,
    root_id: &str,
    watcher_revision: i64,
    paths: &[String],
    directory_paths: &HashSet<String>,
    rename_paths: &HashSet<String>,
    stop_requested: &AtomicBool,
) -> Result<crate::db::scan::WatcherMutationResult, DbError> {
    retry_watcher_while_running(
        stop_requested,
        WATCHER_MAX_ATTEMPTS,
        &WATCHER_RETRY_DELAYS,
        || {
            db.apply_watcher_mutations(
                root_id,
                watcher_revision,
                paths,
                directory_paths,
                rename_paths,
            )
        },
    )
}

fn execute_rules_for_paths_with_retry(
    db: &Database,
    paths: &[String],
    stop_requested: &AtomicBool,
) -> Result<crate::db::RuleExecutionSummary, DbError> {
    retry_watcher_while_running(
        stop_requested,
        WATCHER_RULE_MAX_ATTEMPTS,
        &WATCHER_RULE_RETRY_DELAYS,
        || db.execute_authoritative_rules_for_paths(paths),
    )
}

fn begin_watcher_batch<R: Runtime>(
    app: &AppHandle<R>,
    db: &Database,
    root_id: &str,
    configs: &[crate::db::scan::WatcherRootConfig],
    pending: &mut PendingWatcherRecovery,
    stop_requested: &AtomicBool,
) -> Option<crate::db::scan::WatcherRevisionStart> {
    match retry_watcher_while_running(stop_requested, 3, &WATCHER_RETRY_DELAYS, || {
        db.begin_watcher_revision(root_id)
    }) {
        Err(_) if stop_requested.load(Ordering::Acquire) => None,
        Ok(Some(batch)) => {
            native_qa_watcher_trace("begin_watcher_revision", || {
                format!(
                    "root_id={root_id} result=some revision={}",
                    batch.watcher_revision
                )
            });
            Some(batch)
        }
        Ok(None) => {
            native_qa_watcher_trace("begin_watcher_revision", || {
                format!("root_id={root_id} result=none")
            });
            None
        }
        Err(error) => {
            native_qa_watcher_trace("begin_watcher_revision", || {
                format!("root_id={root_id} result=error")
            });
            let mut gaps = pending
                .gaps
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(root) = configs.iter().find(|root| root.id == root_id) {
                gaps.paths
                    .insert(crate::path_identity::normalize_text_for_compare(&root.path));
            }
            drop(gaps);
            pending.unrecorded.insert(root_id.to_owned());
            emit_file_watcher_error(app, error.to_string());
            None
        }
    }
}

fn mark_all_roots_for_reconciliation<R: Runtime>(
    app: &AppHandle<R>,
    db: &Database,
    record_gap: impl FnMut() -> Result<Vec<String>, DbError>,
) -> Result<(), WatcherError> {
    match bounded_retry(3, record_gap, |attempt| {
        thread::sleep(WATCHER_RETRY_DELAYS[attempt])
    }) {
        Ok(roots) => {
            for root_id in roots {
                emit_watcher_reconciliation_status(app, db, &root_id, None);
            }
        }
        Err(error) => {
            emit_file_watcher_error(app, error.to_string());
            return Err(WatcherError::Coverage);
        }
    }
    Ok(())
}

pub(crate) fn emit_watcher_reconciliation_status<R: Runtime>(
    app: &AppHandle<R>,
    db: &Database,
    root_id: &str,
    _batch_revision: Option<i64>,
) {
    let Ok(root) = db.get_scan_root_health(Some(root_id), None) else {
        return;
    };
    let payload = WatcherReconciliationStatusEvent::from(root);
    if let Err(error) = app.emit(WATCHER_RECONCILIATION_STATUS_EVENT_NAME, payload) {
        eprintln!("Failed to emit watcher reconciliation status: {error}");
    }
}

impl From<crate::db::scan::ScanRootDto> for WatcherReconciliationStatusEvent {
    fn from(root: crate::db::scan::ScanRootDto) -> Self {
        // Keep the root's more specific health visible while a separate
        // rule retry is pending. Events and a fresh hydration must agree.
        let health_status = match root.health_status.as_str() {
            "permission_required" | "missing" => root.health_status,
            _ if root.watcher_rule_recovery_required => "reconciliation_required".into(),
            _ => root.health_status,
        };
        Self {
            scan_root_id: root.id,
            path: root.normalized_path,
            root_revision: root.revision,
            watcher_revision: root.watcher_revision,
            watcher_applied_revision: root.watcher_applied_revision,
            pending: root.watcher_revision > root.watcher_applied_revision
                || root.needs_reconciliation
                || root.watcher_rule_recovery_required,
            needs_reconciliation: root.needs_reconciliation || root.watcher_rule_recovery_required,
            watcher_rule_recovery_required: root.watcher_rule_recovery_required,
            health_status,
            active_run_id: root.active_run_id,
            last_event_at: root.watcher_last_event_at,
            last_applied_at: root.watcher_last_applied_at,
            last_error_code: root.watcher_last_error_code.or(root.last_error_code),
            last_error_message: root.watcher_last_error_message.or(root.last_error_message),
            pending_batch: (root.watcher_revision - root.watcher_applied_revision).max(0),
            timestamp: current_timestamp_ms() as i64,
        }
    }
}

fn path_within_root(root: &str, path: &str) -> bool {
    let root = normalize_path(Path::new(root))
        .trim_end_matches('/')
        .to_string();
    let path = normalize_path(Path::new(path));
    let (root, path) = if cfg!(windows) {
        (root.to_ascii_lowercase(), path.to_ascii_lowercase())
    } else {
        (root, path)
    };
    path == root
        || path
            .strip_prefix(&root)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

pub fn recover_watcher_reconciliation_state<R: Runtime>(
    app: AppHandle<R>,
    db: Database,
) -> Result<usize, String> {
    // A process can exit while even the FIRST watcher write is blocked.
    // Matching revisions prove nothing about that interval. Reconcile only
    // configured managed roots and keep pending retry budgets intact.
    let recovered = db
        .recover_watcher_coverage()
        .map_err(|error| error.to_string())?;
    for id in &recovered {
        emit_watcher_reconciliation_status(&app, &db, id, None);
    }
    Ok(recovered.len())
}

fn coalesce_payloads(payloads: Vec<FileWatchEvent>) -> Option<FileWatchEvent> {
    if payloads.is_empty() {
        return None;
    }
    let mut paths = HashSet::new();
    let mut reconciliation_paths = HashSet::new();
    let mut rename_paths = HashSet::new();
    let mut directory_paths = HashSet::new();
    for payload in payloads {
        paths.extend(payload.paths);
        for path in payload.reconciliation_paths {
            if payload.rename_paths.contains(&path) {
                rename_paths.insert(path.clone());
            } else {
                directory_paths.insert(path.clone());
            }
            reconciliation_paths.insert(path);
        }
    }
    rename_paths.retain(|path| !directory_paths.contains(path));
    let mut paths = paths.into_iter().collect::<Vec<_>>();
    let mut reconciliation_paths = reconciliation_paths.into_iter().collect::<Vec<_>>();
    paths.sort();
    reconciliation_paths.sort();
    Some(FileWatchEvent {
        paths,
        reconciliation_paths,
        rename_paths,
    })
}

fn event_to_payload(event: Event) -> Option<FileWatchEvent> {
    if matches!(event.kind, EventKind::Access(_)) {
        return None;
    }

    let paths = normalize_event_paths(&event.paths);

    if paths.is_empty() {
        return None;
    }

    let rename = matches!(event.kind, EventKind::Modify(ModifyKind::Name(_)));
    let reconciliation_paths = if rename || is_directory_event(&event.kind) {
        paths.clone()
    } else {
        Vec::new()
    };

    Some(FileWatchEvent {
        rename_paths: if rename {
            paths.iter().cloned().collect()
        } else {
            HashSet::new()
        },
        paths,
        reconciliation_paths,
    })
}

fn is_directory_event(kind: &EventKind) -> bool {
    matches!(
        kind,
        EventKind::Create(notify::event::CreateKind::Folder)
            | EventKind::Remove(notify::event::RemoveKind::Folder)
    )
}

#[cfg(test)]
#[allow(clippy::items_after_test_module)]
mod tests {
    use super::*;
    use crate::settings::{ScanRootSetting, SearchRootSetting};
    use notify::event::{AccessKind, EventAttributes, RenameMode};
    use std::cell::Cell;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    #[cfg(feature = "performance-test-tauri")]
    use std::{fs, time::SystemTime};

    #[cfg(feature = "performance-test-tauri")]
    struct WatcherTestTree(PathBuf);

    #[cfg(feature = "performance-test-tauri")]
    impl WatcherTestTree {
        fn new(label: &str) -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock")
                .as_nanos();
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(".tmp-tests")
                .join(format!("zb-02-{label}-{}-{nonce}", std::process::id()));
            fs::create_dir_all(&path).expect("create watcher test fixture");
            Self(path)
        }
    }

    #[cfg(feature = "performance-test-tauri")]
    impl Drop for WatcherTestTree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn watch_paths_follow_enabled_absolute_scan_root_settings() {
        let folders = vec![
            scan_root("downloads", "/Users/zen/Downloads", true),
            scan_root("projects", "/Volumes/Work/Projects", true),
            scan_root("archive", "/Volumes/Archive", false),
        ];

        let paths = watch_paths_from_default_scan_folders(&folders);

        assert_eq!(
            paths,
            vec![
                PathBuf::from("/Users/zen/Downloads"),
                PathBuf::from("/Volumes/Work/Projects")
            ]
        );
    }

    #[test]
    fn settings_reload_skips_scheduling_after_runtime_restart_failure() {
        let schedule_attempted = Cell::new(false);
        let result = restart_and_schedule_for_settings(
            || Err(SettingsWatcherReloadFailure::RuntimeRestart),
            || {
                schedule_attempted.set(true);
                Ok(())
            },
        );

        assert!(!schedule_attempted.get());
        assert_eq!(result, Err(SettingsWatcherReloadFailure::RuntimeRestart));
    }

    #[test]
    fn watch_paths_ignore_disabled_empty_and_relative_roots() {
        let folders = vec![
            scan_root("downloads", "/Users/zen/Downloads", false),
            scan_root("empty", "", true),
            scan_root("relative", "Downloads", true),
        ];

        let paths = watch_paths_from_default_scan_folders(&folders);

        assert!(paths.is_empty());
    }

    #[test]
    fn managed_watcher_paths_exclude_custom_search_roots() {
        let settings = AppSettings {
            default_scan_folders: vec![scan_root("downloads", "/Users/zen/Downloads", true)],
            custom_search_roots: vec![search_root("projects", "/Users/zen/Projects", true)],
            ..AppSettings::default()
        };

        assert_eq!(
            watch_paths_from_default_scan_folders(&settings.default_scan_folders),
            vec![PathBuf::from("/Users/zen/Downloads")]
        );
    }

    #[test]
    fn reloading_identical_roots_replaces_an_exited_worker_and_marks_the_gap() {
        let manager = FileWatcherManager::default();
        let roots = vec![PathBuf::from("/tmp/worker-test")];
        let (tx, _rx) = mpsc::sync_channel(1);
        let worker = thread::spawn(|| {});
        let deadline = Instant::now() + Duration::from_secs(2);
        while !worker.is_finished() {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        *manager.session.lock().unwrap() = Some(WatcherSession::with_worker(
            roots.clone(),
            tx,
            Arc::new(AtomicBool::new(false)),
            worker,
        ));
        assert!(manager.active_roots().unwrap().is_empty());
        let gap = Cell::new(false);
        assert!(manager
            .restart_with_roots(
                roots.clone(),
                |paths| Ok(WatcherSession::new(paths, || {})),
                |_, _| {
                    gap.set(true);
                    Ok(())
                },
            )
            .unwrap());
        assert!(gap.get());
        assert_eq!(manager.active_roots().unwrap(), roots);
    }

    #[test]
    fn file_watcher_manager_restarts_when_roots_change() {
        let manager = FileWatcherManager::default();
        let starts = Arc::new(AtomicUsize::new(0));
        let shutdowns = Arc::new(AtomicUsize::new(0));

        restart_test_session(&manager, "/tmp/root-a", &starts, &shutdowns);
        manager
            .restart_with_roots(
                vec![PathBuf::from("/tmp/root-a")],
                |_| panic!("unchanged roots should not restart"),
                |_, _| panic!("unchanged roots should not report a handoff gap"),
            )
            .expect("same roots");
        restart_test_session(&manager, "/tmp/root-b", &starts, &shutdowns);

        assert_eq!(starts.load(Ordering::SeqCst), 2);
        assert_eq!(shutdowns.load(Ordering::SeqCst), 1);

        drop(manager);
        assert_eq!(shutdowns.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn file_watcher_manager_stops_when_roots_become_empty() {
        let manager = FileWatcherManager::default();
        let starts = Arc::new(AtomicUsize::new(0));
        let shutdowns = Arc::new(AtomicUsize::new(0));

        restart_test_session(&manager, "/tmp/root-a", &starts, &shutdowns);
        manager
            .restart_with_roots(
                Vec::new(),
                |_| panic!("empty roots should not start"),
                |_, _| Ok(()),
            )
            .expect("empty roots");

        assert_eq!(
            manager.active_roots().expect("active roots"),
            Vec::<PathBuf>::new()
        );
        assert_eq!(starts.load(Ordering::SeqCst), 1);
        assert_eq!(shutdowns.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn watcher_reload_stops_old_owner_before_starting_new_owner() {
        let manager = FileWatcherManager::default();
        let active_owners = Arc::new(AtomicUsize::new(0));
        let handoff_gaps = Arc::new(AtomicUsize::new(0));
        let starts = Arc::new(AtomicUsize::new(0));

        let active_for_first = Arc::clone(&active_owners);
        manager
            .restart_with_roots(
                vec![PathBuf::from("/tmp/root-a")],
                move |roots| {
                    active_for_first.fetch_add(1, Ordering::SeqCst);
                    Ok(WatcherSession::new(roots, move || {
                        active_for_first.fetch_sub(1, Ordering::SeqCst);
                    }))
                },
                |_, _| Ok(()),
            )
            .expect("start first owner");

        let active_for_second = Arc::clone(&active_owners);
        let starts_for_second = Arc::clone(&starts);
        let gaps_for_second = Arc::clone(&handoff_gaps);
        manager
            .restart_with_roots(
                vec![PathBuf::from("/tmp/root-b")],
                move |roots| {
                    assert_eq!(active_for_second.load(Ordering::SeqCst), 0);
                    starts_for_second.fetch_add(1, Ordering::SeqCst);
                    active_for_second.fetch_add(1, Ordering::SeqCst);
                    Ok(WatcherSession::new(roots, move || {
                        active_for_second.fetch_sub(1, Ordering::SeqCst);
                    }))
                },
                move |old_roots, new_roots| {
                    assert_eq!(old_roots, &[PathBuf::from("/tmp/root-a")]);
                    assert_eq!(new_roots, &[PathBuf::from("/tmp/root-b")]);
                    gaps_for_second.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
            )
            .expect("handoff to second owner");

        assert_eq!(active_owners.load(Ordering::SeqCst), 1);
        assert_eq!(starts.load(Ordering::SeqCst), 1);
        assert_eq!(handoff_gaps.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn watcher_reload_start_failure_leaves_no_owner_and_reports_reconciliation_gap() {
        let manager = FileWatcherManager::default();
        let gaps = Arc::new(AtomicUsize::new(0));
        let gaps_for_callback = Arc::clone(&gaps);

        let result = manager.restart_with_roots(
            vec![PathBuf::from("/tmp/root-a")],
            |_| {
                Err(WatcherError::MissingPath(
                    "synthetic start failure".to_string(),
                ))
            },
            move |old_roots, new_roots| {
                assert!(old_roots.is_empty());
                assert_eq!(new_roots, &[PathBuf::from("/tmp/root-a")]);
                gaps_for_callback.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        );

        assert!(result.is_err());
        assert!(manager.active_roots().expect("active roots").is_empty());
        assert_eq!(gaps.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn valid_existing_root_can_fail_during_runtime_start_without_database_contention() {
        let root = std::env::temp_dir().join(format!(
            "zen-canvas-issue-329-watcher-runtime-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).expect("create a valid existing watcher root");
        assert!(root.is_dir());

        let manager = FileWatcherManager::default();
        let result = manager.restart_with_roots(
            vec![root.clone()],
            |_| Err(WatcherError::StateLock),
            |_, _| Ok(()),
        );

        assert!(matches!(result, Err(WatcherError::StateLock)));
        assert!(manager
            .active_roots()
            .expect("read active watcher roots")
            .is_empty());
        std::fs::remove_dir_all(root).expect("remove valid watcher root fixture");
    }

    #[test]
    fn watcher_reload_start_failure_after_handoff_keeps_no_old_or_new_owner() {
        let manager = FileWatcherManager::default();
        let active_owners = Arc::new(AtomicUsize::new(0));
        let gaps = Arc::new(AtomicUsize::new(0));
        let active_for_first = Arc::clone(&active_owners);
        manager
            .restart_with_roots(
                vec![PathBuf::from("/tmp/root-a")],
                move |roots| {
                    active_for_first.fetch_add(1, Ordering::SeqCst);
                    Ok(WatcherSession::new(roots, move || {
                        active_for_first.fetch_sub(1, Ordering::SeqCst);
                    }))
                },
                |_, _| Ok(()),
            )
            .expect("start old owner");

        let active_for_failed_start = Arc::clone(&active_owners);
        let active_for_callback = Arc::clone(&active_owners);
        let gaps_for_callback = Arc::clone(&gaps);
        let result = manager.restart_with_roots(
            vec![PathBuf::from("/tmp/root-b")],
            move |_| {
                assert_eq!(active_for_failed_start.load(Ordering::SeqCst), 0);
                Err(WatcherError::MissingPath(
                    "synthetic reload failure".to_string(),
                ))
            },
            move |old_roots, new_roots| {
                assert_eq!(active_for_callback.load(Ordering::SeqCst), 0);
                assert_eq!(old_roots, &[PathBuf::from("/tmp/root-a")]);
                assert_eq!(new_roots, &[PathBuf::from("/tmp/root-b")]);
                gaps_for_callback.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        );

        assert!(result.is_err());
        assert!(manager.active_roots().expect("active roots").is_empty());
        assert_eq!(active_owners.load(Ordering::SeqCst), 0);
        assert_eq!(gaps.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn event_to_payload_ignores_access_events() {
        let event = Event {
            kind: EventKind::Access(AccessKind::Read),
            paths: vec![PathBuf::from("/Users/zen/Documents/report.pdf")],
            attrs: EventAttributes::new(),
        };

        assert!(event_to_payload(event).is_none());
    }

    #[test]
    fn event_to_payload_splits_rename_old_and_new_paths() {
        let event = Event {
            kind: EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
            paths: vec![
                PathBuf::from("/Users/zen/Documents/old.pdf"),
                PathBuf::from("/Users/zen/Documents/new.pdf"),
            ],
            attrs: EventAttributes::new(),
        };

        let payload = event_to_payload(event).expect("rename payload");

        assert_eq!(
            payload.paths,
            vec![
                "/Users/zen/Documents/old.pdf".to_string(),
                "/Users/zen/Documents/new.pdf".to_string()
            ]
        );
        assert_eq!(
            payload.reconciliation_paths,
            vec![
                "/Users/zen/Documents/old.pdf".to_string(),
                "/Users/zen/Documents/new.pdf".to_string()
            ]
        );
    }

    #[test]
    fn event_to_payload_routes_delete_and_create_paths() {
        let deleted = event_to_payload(Event {
            kind: EventKind::Remove(notify::event::RemoveKind::File),
            paths: vec![PathBuf::from("/Users/zen/Documents/deleted.pdf")],
            attrs: EventAttributes::new(),
        })
        .expect("delete payload");
        let created = event_to_payload(Event {
            kind: EventKind::Create(notify::event::CreateKind::File),
            paths: vec![PathBuf::from("/Users/zen/Documents/created.pdf")],
            attrs: EventAttributes::new(),
        })
        .expect("create payload");

        assert_eq!(deleted.paths, vec!["/Users/zen/Documents/deleted.pdf"]);
        assert_eq!(created.paths, vec!["/Users/zen/Documents/created.pdf"]);
    }

    #[test]
    fn pathless_native_rescan_survives_event_filtering() {
        let (tx, rx) = mpsc::sync_channel(1);
        let gaps = Mutex::new(UnrecordedGaps::default());
        enqueue_backend_event(
            &tx,
            &gaps,
            Ok(Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan)),
        );
        assert!(!gaps.lock().unwrap().covers("root"));
        assert!(matches!(rx.try_recv(), Ok(WatcherInput::Wake)));
        assert!(matches!(
            gaps.lock().unwrap().take(),
            Some(("watcher_native_rescan", _))
        ));
    }

    #[test]
    fn coalesced_rename_preserves_explicit_directory_reconciliation() {
        let old = PathBuf::from("/Users/zen/Documents/before");
        let new = PathBuf::from("/Users/zen/Documents/after");
        let event = |kind, path| event_to_payload(Event::new(kind).add_path(path)).unwrap();
        let from = event(
            EventKind::Modify(ModifyKind::Name(RenameMode::From)),
            old.clone(),
        );
        let to = event(
            EventKind::Modify(ModifyKind::Name(RenameMode::To)),
            new.clone(),
        );
        let batch = coalesce_payloads(vec![from, to]).unwrap();
        assert_eq!(batch.rename_paths.len(), 2);
        let folder = event(
            EventKind::Remove(notify::event::RemoveKind::Folder),
            old.clone(),
        );
        let mixed = coalesce_payloads(vec![batch, folder]).unwrap();
        assert!(!mixed.rename_paths.contains(&normalize_path(&old)));
        assert!(mixed.reconciliation_paths.contains(&normalize_path(&old)));
        assert!(mixed.rename_paths.contains(&normalize_path(&new)));
    }

    #[test]
    fn directory_events_are_marked_for_full_reconciliation() {
        let payload = event_to_payload(Event {
            kind: EventKind::Create(notify::event::CreateKind::Folder),
            paths: vec![PathBuf::from("/Users/zen/Documents/new-folder")],
            attrs: EventAttributes::new(),
        })
        .expect("directory create payload");

        assert_eq!(
            payload.reconciliation_paths,
            vec!["/Users/zen/Documents/new-folder"]
        );
    }

    #[test]
    fn same_root_directory_rename_marks_old_and_new_paths_for_reconciliation() {
        let payload = event_to_payload(Event {
            kind: EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
            paths: vec![
                PathBuf::from("/Users/zen/Documents/old-folder"),
                PathBuf::from("/Users/zen/Documents/new-folder"),
            ],
            attrs: EventAttributes::new(),
        })
        .expect("directory rename payload");

        assert_eq!(
            payload.reconciliation_paths,
            vec![
                "/Users/zen/Documents/old-folder".to_string(),
                "/Users/zen/Documents/new-folder".to_string()
            ]
        );
    }

    #[test]
    fn cross_root_directory_rename_marks_both_roots_for_reconciliation() {
        let payload = event_to_payload(Event {
            kind: EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
            paths: vec![
                PathBuf::from("/Users/zen/Downloads/old-folder"),
                PathBuf::from("/Users/zen/Projects/new-folder"),
            ],
            attrs: EventAttributes::new(),
        })
        .expect("cross-root directory rename payload");

        assert_eq!(
            payload.reconciliation_paths,
            vec![
                "/Users/zen/Downloads/old-folder".to_string(),
                "/Users/zen/Projects/new-folder".to_string()
            ]
        );
    }

    #[test]
    fn watcher_root_matching_is_boundary_aware() {
        assert!(path_within_root(
            "/Users/zen/Library",
            "/Users/zen/Library/report.pdf"
        ));
        assert!(path_within_root("C:/Library", "C:/Library/report.pdf"));
        assert!(!path_within_root(
            "/Users/zen/Library",
            "/Users/zen/Library-old/report.pdf"
        ));
    }

    #[cfg(windows)]
    #[test]
    fn persisted_watcher_scope_avoids_unwatched_nested_ambiguity_and_keeps_watched_overlap() {
        let temp =
            std::env::temp_dir().join(format!("pm02b-watcher-routing-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp).expect("create isolated watcher routing database root");
        let db = Database::open(temp.join("test.sqlite3")).expect("open watcher routing database");
        let conn = db.conn().expect("open fixture connection");
        conn.execute("INSERT INTO scan_roots(id,normalized_path,display_name,source_kind,enabled,health_status,created_at,updated_at) VALUES('parent','C:/Fixture/Root','Parent','file_library',1,'healthy',1,1)", []).expect("insert parent root");
        conn.execute("INSERT INTO scan_roots(id,normalized_path,display_name,source_kind,enabled,health_status,created_at,updated_at) VALUES('child','C:/Fixture/Root/child','Child','file_library',1,'healthy',1,1)", []).expect("insert nested ad-hoc root");
        drop(conn);

        let parent_setting = scan_root("parent-setting", "c:\\fixture\\root", true);
        let mut settings = AppSettings {
            default_scan_folders: vec![parent_setting.clone()],
            ..AppSettings::default()
        };
        crate::settings::save_app_settings(&db, &settings).expect("persist parent watcher scope");
        db.sync_file_library_watcher_roots(&settings.default_scan_folders)
            .expect("sync parent watcher scope");

        let path = "C:/Fixture/Root/child/file.txt";
        let parent_only = db
            .list_watcher_root_configs()
            .expect("parent watcher roots");
        let matches = parent_only
            .iter()
            .filter(|root| path_within_root(&root.path, path))
            .collect::<Vec<_>>();
        assert_eq!(
            matches.len(),
            1,
            "unwatched nested scan roots must not create route ambiguity"
        );
        assert_eq!(matches[0].id, "parent");

        settings.default_scan_folders.push(scan_root(
            "child-setting",
            "c:\\fixture\\root\\child",
            true,
        ));
        crate::settings::save_app_settings(&db, &settings)
            .expect("persist overlapping watcher scope");
        db.sync_file_library_watcher_roots(&settings.default_scan_folders)
            .expect("sync overlapping watcher scope");
        let both_watched = db
            .list_watcher_root_configs()
            .expect("overlapping watcher roots");
        let matches = both_watched
            .iter()
            .filter(|root| path_within_root(&root.path, path))
            .collect::<Vec<_>>();
        assert_eq!(
            matches.len(),
            2,
            "genuine watched overlaps must remain ambiguous"
        );
        assert!(matches.iter().any(|root| root.id == "parent"));
        assert!(matches.iter().any(|root| root.id == "child"));

        drop(db);
        std::fs::remove_dir_all(temp).expect("remove isolated watcher routing database root");
    }

    #[cfg(all(windows, feature = "performance-test-tauri"))]
    #[test]
    fn windows_recommended_watcher_publishes_real_file_create_and_append() {
        struct Fixture {
            root: PathBuf,
            database_path: PathBuf,
            remove_parent: bool,
        }
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.root);
                for suffix in ["", "-wal", "-shm"] {
                    let _ =
                        std::fs::remove_file(format!("{}{}", self.database_path.display(), suffix));
                }
                if self.remove_parent {
                    if let Some(parent) = self.root.parent() {
                        let _ = std::fs::remove_dir(parent);
                    }
                }
            }
        }

        fn durable_state(db: &Database, root_id: &str) -> (i64, i64, i64, Option<i64>) {
            db.conn()
                .expect("open durable-state connection")
                .query_row(
                    "SELECT watcher_revision, watcher_applied_revision, library_change_revision, watcher_last_event_at FROM scan_roots WHERE id=?1",
                    [root_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .expect("read durable watcher state")
        }

        fn wait_for_publication(
            db: &Database,
            root_id: &str,
            previous: (i64, i64, i64, Option<i64>),
            file_path: &Path,
            settled: bool,
        ) -> (i64, i64, i64, Option<i64>) {
            let metadata = std::fs::metadata(file_path).expect("read external metadata");
            let expected_size = metadata.len() as i64;
            let expected_mtime = metadata
                .modified()
                .unwrap()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs() as i64;
            let normalized_path = crate::db::normalize_path_text(&file_path.to_string_lossy());
            let deadline = Instant::now() + Duration::from_secs(12);
            loop {
                let current = durable_state(db, root_id);
                let root_health = db.get_scan_root_health(Some(root_id), None).unwrap();
                let persisted = db.conn().unwrap().query_row(
                    "SELECT id, size, mtime FROM files WHERE path=?1 AND is_stale=0",
                    [&normalized_path],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, i64>(1)?,
                            row.get::<_, i64>(2)?,
                        ))
                    },
                );
                if current.0 > previous.0
                    && current.2 > previous.2
                    && current.3.is_some()
                    && (!settled
                        || (current.1 >= current.0
                            && !root_health.needs_reconciliation
                            && root_health.active_run_id.is_none()
                            && root_health.health_status == "healthy"))
                {
                    if let Ok((id, size, mtime)) = persisted {
                        if size == expected_size && mtime == expected_mtime {
                            use crate::db::{
                                FileLibraryScopeV2, FileQueryFiltersV2, FileQueryRequestV2,
                                FileQuerySpecV2,
                            };
                            let page = db
                                .query_file_library_v2(FileQueryRequestV2 {
                                    version: 2,
                                    request_id: "m1-r2-watcher-metadata".to_string(),
                                    query: FileQuerySpecV2 {
                                        scope: FileLibraryScopeV2::AllEnabledRoots,
                                        text: None,
                                        filters: FileQueryFiltersV2::default(),
                                        sort: Default::default(),
                                    },
                                    page_size: 50,
                                    cursor: None,
                                })
                                .expect("query actual File Library DTO");
                            let detail = db
                                .get_file_library_detail(&id)
                                .expect("read actual Details DTO");
                            if !settled
                                && detail.size == expected_size
                                && detail.modified_at == expected_mtime
                            {
                                // Query V2 intentionally excludes an unavailable root;
                                // do not weaken that scope/CAS boundary to inspect an
                                // in-flight lease. The DB and Details remain inspectable.
                                assert_ne!(page.scope_health.state, "healthy");
                                assert!(page.files.is_empty());
                                return current;
                            }
                            if let Some(row) = page.files.iter().find(|row| row.id == id) {
                                if row.size == expected_size
                                    && row.modified_at == expected_mtime
                                    && detail.size == expected_size
                                    && detail.modified_at == expected_mtime
                                    && (!settled || page.scope_health.state == "healthy")
                                {
                                    return current;
                                }
                            }
                        }
                    }
                }
                assert!(Instant::now() < deadline,
                    "watcher publication did not settle: current={current:?}, previous={previous:?}, settled={settled}");
                thread::sleep(Duration::from_millis(25));
            }
        }

        let supplied_root =
            std::env::var_os("ZC_NATIVE_QA_WATCHER_FIXTURE_ROOT").map(PathBuf::from);
        let remove_parent = supplied_root.is_none();
        let root = supplied_root.unwrap_or_else(|| {
            // Windows Temp can be under protected AppData. Use an ordinary
            // fixture directory so the production path policy stays enabled.
            crate::path_filter::managed_test_temp_dir()
                .join(format!("pm02b-windows-notify-{}", uuid::Uuid::new_v4()))
                .join("watch-root")
        });
        assert!(root.is_absolute(), "watch fixture root must be absolute");
        assert!(
            !root.exists(),
            "watch fixture root must be fresh and disposable: {}",
            root.display()
        );
        let parent = root.parent().expect("fixture root parent").to_path_buf();
        std::fs::create_dir_all(&parent).expect("create fixture parent");
        std::fs::create_dir_all(&root).expect("create disposable watched root");
        let database_path = parent.join(format!("state-{}.sqlite3", uuid::Uuid::new_v4()));
        let _fixture = Fixture {
            root: root.clone(),
            database_path: database_path.clone(),
            remove_parent,
        };

        let db = Database::open(&database_path).expect("open isolated watcher database");
        let setting = scan_root("native-event-root", &root.to_string_lossy(), true);
        let settings = AppSettings {
            default_scan_folders: vec![setting.clone()],
            ..AppSettings::default()
        };
        crate::settings::save_app_settings(&db, &settings).expect("persist enabled default root");
        db.sync_file_library_watcher_roots(&settings.default_scan_folders)
            .expect("enroll default scan folder as a watcher-owned root");
        let root_config = db
            .list_watcher_root_configs()
            .expect("load settings-owned watcher roots")
            .into_iter()
            .find(|root_config| {
                root_config.path == crate::db::normalize_path_text(&root.to_string_lossy())
            })
            .expect("persistent watcher-owned root from default_scan_folders");

        let app = tauri::test::mock_app();
        let app_handle = app.handle().clone();
        let manager = FileWatcherManager::default();
        let jobs = ScanJobManager::default();
        let dedupe_jobs = DedupeJobManager::default();
        std::fs::write(root.join("initial.txt"), b"initial scan fixture").unwrap();
        let initial = crate::scanner::start_performance_managed_scan(
            app.handle().clone(),
            db.clone(),
            jobs.clone(),
            dedupe_jobs.clone(),
            root.clone(),
            format!("m1-r2-initial-{}", uuid::Uuid::new_v4()),
            "background",
        )
        .expect("initial managed scan");
        initial.worker.join().expect("initial scan completes");
        assert_eq!(
            db.get_scan_run_record(&initial.run_id).unwrap().dto.status,
            "completed"
        );
        assert!(
            !db.get_scan_root_health(Some(&root_config.id), None)
                .unwrap()
                .needs_reconciliation
        );
        let watch_paths =
            existing_watch_paths_from_default_scan_folders(&settings.default_scan_folders);
        assert_eq!(watch_paths.len(), 1);
        assert!(manager
            .restart_backend(
                app_handle,
                watch_paths,
                db.clone(),
                jobs.clone(),
                dedupe_jobs.clone(),
            )
            .expect("start production backend watcher session"));
        assert_eq!(
            manager.active_roots().expect("active watcher roots"),
            vec![root.canonicalize().expect("canonical watched root")]
        );

        let before_create = durable_state(&db, &root_config.id);
        let file_path = root.join("native-event.txt");
        std::fs::write(&file_path, b"first durable event").expect("create file through std::fs");
        let after_create =
            wait_for_publication(&db, &root_config.id, before_create, &file_path, true);

        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&file_path)
            .expect("open file for a real append");
        use std::io::Write as _;
        file.write_all(b" plus append")
            .expect("append through std::fs");
        drop(file);
        let after_append =
            wait_for_publication(&db, &root_config.id, after_create, &file_path, true);

        // Same-size external modification with a distinct filesystem mtime.
        let same_size = std::fs::metadata(&file_path).unwrap().len() as usize;
        std::fs::write(&file_path, vec![b'x'; same_size]).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&file_path)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(UNIX_EPOCH + Duration::from_secs(1_900_000_000)),
            )
            .unwrap();
        let after_modify =
            wait_for_publication(&db, &root_config.id, after_append, &file_path, true);

        let renamed = root.join("renamed.txt");
        std::fs::rename(&file_path, &renamed).unwrap();
        let after_rename = wait_for_publication(&db, &root_config.id, after_modify, &renamed, true);

        // Hold an admitted running scan's durable lease while real Windows
        // rename/write notifications are applied. Finalize it as superseded
        // coverage, then run the same reconciliation admission used on completion.
        let active_scan = db
            .admit_managed_scan(&crate::db::scan::ScanAdmissionOptions {
                request: crate::db::scan::ManagedScanRequest {
                    roots: vec![root.to_string_lossy().into_owned()],
                    request_key: Some("m1-r2-active-scan".to_string()),
                    dedupe: false,
                },
                run_id_override: None,
            })
            .expect("admit active scan fixture");
        let active_run = active_scan.runs[0].id.clone();
        db.claim_queued_scan_run(&active_run)
            .expect("claim the scan lease");
        let final_path = root.join("renamed-during-scan.txt");
        std::fs::rename(&renamed, &final_path).unwrap();
        std::fs::write(&final_path, b"changed during the held scan").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&final_path)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(UNIX_EPOCH + Duration::from_secs(1_900_000_100)),
            )
            .unwrap();
        wait_for_publication(&db, &root_config.id, after_rename, &final_path, false);
        let pending = db
            .get_scan_root_health(Some(&root_config.id), None)
            .unwrap();
        assert_eq!(pending.active_run_id.as_deref(), Some(active_run.as_str()));
        assert!(
            pending.needs_reconciliation,
            "a held scan must not claim synchronization"
        );
        let competing = db
            .admit_managed_scan(&crate::db::scan::ScanAdmissionOptions {
                request: crate::db::scan::ManagedScanRequest {
                    roots: vec![root.to_string_lossy().into_owned()],
                    request_key: Some("m1-r2-competing".to_string()),
                    dedupe: false,
                },
                run_id_override: None,
            })
            .expect_err("the existing root lease must reject duplicate admission");
        assert!(competing.to_string().contains("active run"));
        assert_eq!(
            db.get_scan_root_health(Some(&root_config.id), None)
                .unwrap()
                .active_run_id
                .as_deref(),
            Some(active_run.as_str())
        );
        let record = db.get_scan_run_record(&active_run).unwrap();
        let finalized = db
            .finalize_scan_run(
                &active_run,
                record.dto.revision,
                record.root_revision,
                record.session_revision,
                &crate::db::scan::ScanFinalizeInput {
                    terminal_status: "completed".to_string(),
                    error_code: None,
                    error_message: None,
                    allow_stale_reconciliation: false,
                    rule_recovery_succeeded: false,
                },
            )
            .expect("finalize scan whose snapshot was superseded by watcher changes");
        assert_eq!(finalized.run.dto.status, "completed_with_warnings");
        assert!(
            db.get_scan_root_health(Some(&root_config.id), None)
                .unwrap()
                .needs_reconciliation
        );
        crate::scanner::schedule_watcher_reconciliation_roots(
            app.handle().clone(),
            db.clone(),
            jobs.clone(),
            dedupe_jobs.clone(),
            vec![root_config.id.clone()],
        )
        .expect("admit or join reconciliation after the scan releases its lease");
        let after_active_scan =
            wait_for_publication(&db, &root_config.id, after_rename, &final_path, true);
        let old_paths: i64 = db.conn().unwrap().query_row(
            "SELECT COUNT(*) FROM files WHERE name IN ('native-event.txt','renamed.txt') AND is_stale=0", [], |row| row.get(0),
        ).unwrap();
        assert_eq!(old_paths, 0);
        std::fs::write(&final_path, b"changed again after automatic reconciliation").unwrap();
        let updated =
            wait_for_publication(&db, &root_config.id, after_active_scan, &final_path, true);
        fs::remove_file(&final_path).expect("delete this test's disposable file");
        wait_for_watcher_root_reconciliation(&db, &root_config.id, updated.0 + 1);
        let live: bool = db
            .conn()
            .unwrap()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM files WHERE path = ?1 AND is_stale = 0)",
                [normalize_path(&final_path)],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            !live,
            "the removed file must disappear from managed results"
        );

        assert!(after_create.0 > before_create.0);
        assert!(after_create.1 >= after_create.0);
        assert!(after_create.2 > before_create.2);
        assert!(after_create.3.is_some());
        assert!(after_append.0 > after_create.0);
        assert!(after_append.1 >= after_append.0);
        assert!(after_append.2 > after_create.2);
        assert!(after_append.3.is_some());
    }

    #[test]
    fn overflow_signal_is_once_per_burst() {
        let (tx, rx) = mpsc::sync_channel(1);
        let gaps = Mutex::new(UnrecordedGaps::default());
        let send = || enqueue_backend_event(&tx, &gaps, Ok(Event::default()));
        send();
        send();
        send();
        assert!(!gaps.lock().unwrap().covers("root"));
        assert!(matches!(rx.try_recv(), Ok(WatcherInput::Notify(_))));
        assert!(matches!(
            gaps.lock().unwrap().take(),
            Some(("watcher_overflow", _))
        ));
        assert!(gaps.lock().unwrap().take().is_none());
        assert!(!gaps.lock().unwrap().covers("root"));
        send();
        send();
        gaps.lock().unwrap().recorded();
        assert!(
            !gaps.lock().unwrap().covers("root"),
            "newer overflow remains pending"
        );
        let mut state = gaps.lock().unwrap();
        assert!(matches!(state.take(), Some(("watcher_overflow", _))));
        state.recorded();
        assert!(state.covers("root"));
    }

    #[test]
    fn old_worker_cannot_acknowledge_the_next_registration_gap() {
        let coverage = WatcherCoverage::default();
        let root = crate::path_identity::normalize_text_for_compare("managed");
        let worker = || {
            Arc::new(LiveSubscription {
                roots: HashSet::from([root.clone()]),
                gaps: Default::default(),
            })
        };
        let old = worker();
        let current = worker();
        coverage.bind(Arc::downgrade(&old)).unwrap();
        old.gaps.lock().unwrap().recording = true;
        assert!(!coverage.covers(&root));
        coverage.bind(Arc::downgrade(&current)).unwrap();
        let (tx, _rx) = mpsc::sync_channel(1);
        enqueue_backend_event(
            &tx,
            &current.gaps,
            Err(notify::Error::generic("native failure")),
        );
        old.gaps.lock().unwrap().recorded();
        assert!(coverage.registered(&root));
        assert!(!coverage.covers(&root));
        let mut state = current.gaps.lock().unwrap();
        assert!(state.take().is_some());
        state.recorded();
        drop(state);
        assert!(coverage.covers(&root));
        drop(current);
        assert!(!coverage.covers(&root));
    }

    #[test]
    fn idle_watcher_receiver_unblocks_on_explicit_stop() {
        let (tx, rx) = mpsc::sync_channel(1);
        let stop_requested = Arc::new(AtomicBool::new(false));
        let stop_for_waiter = Arc::clone(&stop_requested);
        let (waiting_tx, waiting_rx) = mpsc::channel();
        let (finished_tx, finished_rx) = mpsc::channel();
        let waiter = thread::spawn(move || {
            waiting_tx.send(()).expect("announce idle receiver");
            assert!(recv_watcher_input(&rx, &stop_for_waiter).is_none());
            finished_tx.send(()).expect("announce receiver exit");
        });

        waiting_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("receiver reached idle wait");
        assert!(finished_rx.recv_timeout(Duration::from_millis(25)).is_err());
        stop_requested.store(true, Ordering::Release);
        tx.try_send(WatcherInput::Stop)
            .expect("send explicit stop signal");
        finished_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("idle receiver exits promptly");
        waiter.join().expect("idle receiver exits");
    }

    #[test]
    fn idle_watcher_receiver_delivers_filesystem_events_without_a_timer_tick() {
        let (tx, rx) = mpsc::sync_channel(1);
        let event = Event {
            kind: EventKind::Create(notify::event::CreateKind::File),
            paths: vec![PathBuf::from("/Users/zen/Documents/created.pdf")],
            attrs: EventAttributes::new(),
        };
        tx.try_send(WatcherInput::Notify(event))
            .expect("queue filesystem event");

        assert!(matches!(
            recv_watcher_input(&rx, &AtomicBool::new(false)),
            Some(WatcherInput::Notify(_))
        ));
    }

    /// #381 updates the #375 characterization to required user coverage.
    /// Exercise Notify conversion and actual backend publication, retaining
    /// dependency/IDE exclusions and separate selected-root routing.
    #[cfg(feature = "performance-test-tauri")]
    #[test]
    fn issue375_watcher_covers_user_names_and_selected_build_root() {
        let fixture = WatcherTestTree::new("issue375-filter");
        let project_root = fixture.0.join("project");
        let selected_build_root = fixture.0.join("chosen").join("build");
        fs::create_dir_all(&project_root).expect("create project watcher root");
        fs::create_dir_all(&selected_build_root).expect("create selected build watcher root");

        let ignored_relative_paths = [
            "Projects/Windows/README.md",
            "Design/build/logo.ai",
            "Configs/AppData/important.json",
            "Project/.vscode/settings.json",
            "Project/node_modules/pkg/index.js",
            "Project/.venv/pyvenv.cfg",
            "Project/build/generated.js",
        ];
        let mut ignored_paths = ignored_relative_paths
            .iter()
            .map(|relative| project_root.join(relative))
            .collect::<Vec<_>>();
        ignored_paths.push(selected_build_root.join("README.md"));
        for path in &ignored_paths {
            fs::create_dir_all(path.parent().expect("ignored event parent"))
                .expect("create ignored event directory");
            fs::write(path, b"watcher fixture").expect("create ignored event file");
        }
        fs::write(project_root.join("Project/package.json"), b"{}").unwrap();
        fs::write(
            selected_build_root.parent().unwrap().join("package.json"),
            b"{}",
        )
        .unwrap();
        let ordinary_path = project_root.join("Project/src/current.rs");
        fs::create_dir_all(ordinary_path.parent().expect("ordinary event parent"))
            .expect("create ordinary event directory");
        fs::write(&ordinary_path, b"ordinary watcher event").expect("create ordinary event file");

        let db = Database::open(fixture.0.join("watcher.sqlite3"))
            .expect("open isolated watcher database");
        let roots = [
            scan_root("issue375-project", &project_root.to_string_lossy(), true),
            scan_root(
                "issue375-explicit-build",
                &selected_build_root.to_string_lossy(),
                true,
            ),
        ];
        let mut settings =
            crate::settings::get_app_settings(&db).expect("read isolated watcher test settings");
        settings.default_scan_folders = roots.to_vec();
        crate::settings::save_app_settings(&db, &settings)
            .expect("persist project and selected build watcher roots");
        db.sync_file_library_watcher_roots(&roots)
            .expect("register project and selected build watcher roots");
        let root_configs = db
            .list_watcher_root_configs()
            .expect("read watcher root configs");
        let project_config = root_configs
            .iter()
            .find(|root| root.path == normalize_path(&project_root))
            .expect("project watcher config");
        let build_config = root_configs
            .iter()
            .find(|root| root.path == normalize_path(&selected_build_root))
            .expect("selected build watcher config");
        let project_before = db
            .get_scan_root_health(Some(&project_config.id), None)
            .expect("read project watcher state before events");
        let build_before = db
            .get_scan_root_health(Some(&build_config.id), None)
            .expect("read selected build watcher state before events");

        for path in &ignored_paths {
            let payload = event_to_payload(Event {
                kind: EventKind::Create(notify::event::CreateKind::File),
                paths: vec![path.clone()],
                attrs: EventAttributes::new(),
            });
            assert!(
                payload.is_some()
                    == (!normalize_path(path).contains("Project/")
                        || normalize_path(path).contains("Project/build/")),
                "only dependency/IDE Notify events should be discarded: {}",
                path.display()
            );
        }
        let project_after_ignored = db
            .get_scan_root_health(Some(&project_config.id), None)
            .expect("read project watcher state after ignored events");
        let build_after_ignored = db
            .get_scan_root_health(Some(&build_config.id), None)
            .expect("read selected build watcher state after ignored events");
        assert_eq!(
            project_after_ignored.watcher_revision,
            project_before.watcher_revision
        );
        assert_eq!(
            project_after_ignored.watcher_applied_revision,
            project_before.watcher_applied_revision
        );
        assert_eq!(
            build_after_ignored.watcher_revision,
            build_before.watcher_revision
        );

        let app = tauri::test::mock_app();
        let app_handle = app.handle().clone();
        let jobs = ScanJobManager::default();
        let dedupe_jobs = DedupeJobManager::default();
        for path in &ignored_paths {
            if let Some(payload) = event_to_payload(Event {
                kind: EventKind::Create(notify::event::CreateKind::File),
                paths: vec![path.clone()],
                attrs: EventAttributes::new(),
            }) {
                process_backend_payload(
                    &app_handle,
                    &db,
                    &jobs,
                    &dedupe_jobs,
                    payload,
                    &mut PendingWatcherRecovery::default(),
                    &AtomicBool::new(false),
                );
            }
        }
        let ordinary_payload = event_to_payload(Event {
            kind: EventKind::Create(notify::event::CreateKind::File),
            paths: vec![ordinary_path.clone()],
            attrs: EventAttributes::new(),
        })
        .expect("ordinary file create reaches backend payload processing");
        process_backend_payload(
            &app_handle,
            &db,
            &jobs,
            &dedupe_jobs,
            ordinary_payload,
            &mut PendingWatcherRecovery::default(),
            &AtomicBool::new(false),
        );

        let project_after = db
            .get_scan_root_health(Some(&project_config.id), None)
            .expect("read project watcher state after ordinary event");
        let build_after = db
            .get_scan_root_health(Some(&build_config.id), None)
            .expect("read selected build watcher state after events");
        assert!(project_after.watcher_revision > project_before.watcher_revision);
        assert_eq!(
            project_after.watcher_revision,
            project_after.watcher_applied_revision
        );
        assert!(build_after.watcher_revision > build_before.watcher_revision);
        assert_eq!(
            build_after.watcher_applied_revision,
            build_after.watcher_revision
        );

        let conn = db.conn().expect("open watcher publication connection");
        let exists = |path: &Path| {
            let normalized = normalize_path(path);
            conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM files WHERE path = ?1 AND is_stale = 0)",
                [&normalized],
                |row| row.get::<_, bool>(0),
            )
            .expect("read watcher publication")
        };
        assert!(exists(&ordinary_path), "ordinary event reaches file upsert");
        for path in &ignored_paths {
            assert!(
                exists(path) != normalize_path(path).contains("Project/"),
                "user data reaches file upsert, dependencies stay excluded: {}",
                path.display()
            );
        }
    }

    #[cfg(all(windows, feature = "performance-test-tauri"))]
    #[test]
    fn issue375_windows_case_and_extended_paths_keep_filter_and_root_identity() {
        let ignored = event_to_payload(Event {
            kind: EventKind::Create(notify::event::CreateKind::File),
            paths: vec![PathBuf::from(r"\\?\C:\ZC-375\Design\bUiLd\logo.ai")],
            attrs: EventAttributes::new(),
        });
        assert!(
            ignored.is_some(),
            "extended mixed-case user build path is admitted"
        );
        assert!(!crate::path_filter::is_ignored_dir_name(
            std::ffi::OsStr::new("aPpDaTa")
        ));

        let root = r"\\?\C:\ZC-375\Project";
        let child = r"\\?\c:\zc-375\project\src\main.rs";
        assert!(path_within_root(root, child));
        assert_eq!(
            normalize_path(Path::new(child)),
            "c:/zc-375/project/src/main.rs"
        );
    }

    #[test]
    fn watcher_lifecycle_cancels_delayed_reconciliation_wakes() {
        let manager = FileWatcherManager::default();
        let (cancel_tx, cancel_rx) = mpsc::channel();
        manager
            .reconciliation_retries
            .lock()
            .expect("retry registry")
            .insert("root-a".to_string(), (i64::MAX, cancel_tx));

        manager.cancel_reconciliation_retries();

        assert!(cancel_rx.recv_timeout(Duration::from_secs(1)).is_ok());
        assert!(manager
            .reconciliation_retries
            .lock()
            .expect("retry registry")
            .is_empty());
    }

    #[cfg(feature = "performance-test-tauri")]
    #[test]
    fn filesystem_event_reconciles_only_the_affected_root_without_a_periodic_tick() {
        let fixture = WatcherTestTree::new("event-reconciliation");
        let first_root_path = fixture.0.join("library-a");
        let second_root_path = fixture.0.join("library-b");
        fs::create_dir_all(&first_root_path).expect("create first managed root");
        fs::create_dir_all(&second_root_path).expect("create second managed root");
        let db = Database::open(fixture.0.join("state.sqlite3")).expect("open watcher test db");
        let roots = [
            scan_root("library-a", &first_root_path.to_string_lossy(), true),
            scan_root("library-b", &second_root_path.to_string_lossy(), true),
        ];
        crate::settings::save_app_settings(
            &db,
            &AppSettings {
                default_scan_folders: roots.to_vec(),
                ..AppSettings::default()
            },
        )
        .expect("persist settings-owned roots");
        db.sync_file_library_watcher_roots(&roots)
            .expect("sync managed roots");
        let app = tauri::test::mock_app();
        app.manage(FileWatcherManager::default());
        let app_handle = app.handle().clone();
        let jobs = ScanJobManager::default();
        let dedupe_jobs = DedupeJobManager::default();
        let initial_roots = db.list_scan_roots().expect("list initial managed roots");
        assert_eq!(
            crate::scanner::schedule_watcher_reconciliations(
                app_handle.clone(),
                db.clone(),
                jobs.clone(),
                dedupe_jobs.clone(),
            )
            .expect("schedule initial root reconciliation"),
            2
        );
        for root in &initial_roots {
            wait_for_watcher_root_reconciliation(&db, &root.id, root.watcher_revision);
        }
        let first = db
            .get_scan_root_health(None, Some(&first_root_path.to_string_lossy()))
            .expect("read first root before event");
        let second = db
            .get_scan_root_health(None, Some(&second_root_path.to_string_lossy()))
            .expect("read second root before event");
        let new_directory = first_root_path.join("new-folder");
        fs::create_dir_all(&new_directory).expect("create directory from watcher event");
        let payload = event_to_payload(Event {
            kind: EventKind::Create(notify::event::CreateKind::Folder),
            paths: vec![new_directory],
            attrs: EventAttributes::new(),
        })
        .expect("directory event requests reconciliation");

        process_backend_payload(
            &app_handle,
            &db,
            &jobs,
            &dedupe_jobs,
            payload,
            &mut PendingWatcherRecovery::default(),
            &AtomicBool::new(false),
        );

        let reconciled =
            wait_for_watcher_root_reconciliation(&db, &first.id, first.watcher_revision + 1);
        let untouched = db
            .get_scan_root_health(Some(&second.id), None)
            .expect("read unaffected root after event");
        assert_eq!(
            reconciled.watcher_revision,
            reconciled.watcher_applied_revision
        );
        assert!(!reconciled.needs_reconciliation);
        assert!(reconciled.last_successful_generation.is_some());
        assert_eq!(untouched.watcher_revision, second.watcher_revision);
        assert_eq!(untouched.current_generation, second.current_generation);
        assert!(untouched.active_run_id.is_none());
    }

    #[cfg(feature = "performance-test-tauri")]
    #[test]
    fn watcher_failed_admission_wakes_after_database_recovery_without_new_input() {
        use tauri::Listener;
        let fixture = WatcherTestTree::new("database-outage");
        let root_path = fixture.0.join("library");
        fs::create_dir_all(&root_path).unwrap();
        let path = root_path.join("unrecorded.txt");
        fs::write(&path, b"arrived before outage").unwrap();
        let db = Database::open(fixture.0.join("state.sqlite3")).unwrap();
        let root = scan_root("library", &root_path.to_string_lossy(), true);
        crate::settings::save_app_settings(
            &db,
            &AppSettings {
                default_scan_folders: vec![root.clone()],
                ..AppSettings::default()
            },
        )
        .unwrap();
        db.sync_file_library_watcher_roots(&[root]).unwrap();
        let root_id = db.list_watcher_root_configs().unwrap()[0].id.clone();
        db.conn().unwrap().execute_batch(
            "CREATE TRIGGER block_watcher_registration BEFORE UPDATE OF watcher_revision ON scan_roots
             BEGIN SELECT RAISE(ABORT, 'fixture_registration_failure'); END;"
        ).unwrap();
        let app = tauri::test::mock_app();
        app.manage(FileWatcherManager::default());
        let (failure_tx, failure_rx) = mpsc::channel();
        app.listen_any(WATCHER_ERROR_EVENT_NAME, move |event| {
            if event.payload().contains("fixture_registration_failure") {
                let _ = failure_tx.send(());
            }
        });
        let (tx, rx) = mpsc::sync_channel(2);
        let handle = app.handle().clone();
        let loop_db = db.clone();
        let gaps = Arc::new(Mutex::new(UnrecordedGaps::default()));
        let registration = Arc::new(LiveSubscription {
            roots: HashSet::from([crate::path_identity::normalize_for_compare(&root_path)]),
            gaps: gaps.clone(),
        });
        db.watcher_coverage
            .bind(Arc::downgrade(&registration))
            .unwrap();
        assert!(db.watcher_coverage.covers(&root_path.to_string_lossy()));
        let worker = thread::spawn(move || {
            run_backend_watcher_loop(
                handle,
                rx,
                Arc::new(AtomicBool::new(false)),
                loop_db,
                ScanJobManager::default(),
                DedupeJobManager::default(),
                gaps,
            )
        });
        tx.send(WatcherInput::Notify(
            Event::new(EventKind::Create(notify::event::CreateKind::File)).add_path(path.clone()),
        ))
        .unwrap();
        // The initial admission and its fallback marker must both fail.
        for _ in 0..2 {
            failure_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        assert_eq!(
            db.get_scan_root_health(Some(&root_id), None)
                .unwrap()
                .watcher_revision,
            0
        );
        assert!(db.watcher_coverage.registered(&root_path.to_string_lossy()));
        assert!(!db.watcher_coverage.covers(&root_path.to_string_lossy()));
        assert!(
            db.get_scan_root_health(Some(&root_id), None)
                .unwrap()
                .needs_reconciliation
        );
        db.conn()
            .unwrap()
            .execute_batch("DROP TRIGGER block_watcher_registration")
            .unwrap();
        let recovered = wait_for_watcher_root_reconciliation(&db, &root_id, 1);
        assert!(db.watcher_coverage.covers(&root_path.to_string_lossy()));
        tx.send(WatcherInput::Stop).unwrap();
        worker.join().unwrap();
        assert_eq!(recovered.watcher_revision, 1);
        let visible: bool = db
            .conn()
            .unwrap()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM files WHERE path = ?1 AND is_stale = 0)",
                [normalize_path(&path)],
                |row| row.get(0),
            )
            .unwrap();
        assert!(visible);
    }

    #[cfg(feature = "performance-test-tauri")]
    #[test]
    fn watcher_recovers_after_process_exit_before_the_first_durable_write() {
        const CHILD: &str = "FYLURA_TEST_WATCHER_CRASH_FIXTURE";
        if let Some(name) = std::env::var_os(CHILD) {
            let name = name.to_str().unwrap();
            assert!(
                name.starts_with("zb-02-crash-")
                    && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            );
            let base = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(".tmp-tests")
                .join(name);
            let db = Database::open(base.join("state.sqlite3")).unwrap();
            let app = tauri::test::mock_app();
            let jobs = ScanJobManager::default();
            let dedupe = DedupeJobManager::default();
            db.for_each_test_connection(|conn| conn.busy_timeout(Duration::from_millis(10)))
                .unwrap();
            let writer = db.conn().unwrap();
            writer.execute_batch("BEGIN IMMEDIATE").unwrap();
            let file = base.join("library/arrived.txt");
            fs::write(&file, b"before exit").unwrap();
            let event =
                Event::new(EventKind::Create(notify::event::CreateKind::File)).add_path(file);
            let mut pending = PendingWatcherRecovery::default();
            process_backend_payload(
                app.handle(),
                &db,
                &jobs,
                &dedupe,
                event_to_payload(event).unwrap(),
                &mut pending,
                &AtomicBool::new(false),
            );
            assert_eq!(pending.unrecorded.len(), 1);
            assert!(pending.recover(app.handle(), &db, &jobs, &dedupe).is_err());
            // No destructor, handoff, retry, or chance to commit a gap marker.
            std::process::exit(76);
        }

        let fixture = WatcherTestTree::new("crash");
        let path = fixture.0.join("state.sqlite3");
        let root = fixture.0.join("library");
        fs::create_dir(&root).unwrap();
        let settings = AppSettings {
            default_scan_folders: vec![scan_root("library", &root.to_string_lossy(), true)],
            ..AppSettings::default()
        };
        let id = {
            let db = Database::open(&path).unwrap();
            crate::settings::save_app_settings(&db, &settings).unwrap();
            db.sync_file_library_watcher_roots(&settings.default_scan_folders)
                .unwrap();
            // A newly configured root already needs a scan. Complete one first
            // so only the missed event can cause the restart reconciliation.
            let app = tauri::test::mock_app();
            let initial = crate::scanner::start_performance_managed_scan(
                app.handle().clone(),
                db.clone(),
                ScanJobManager::default(),
                DedupeJobManager::default(),
                root.clone(),
                format!("crash-baseline-{}", uuid::Uuid::new_v4()),
                "background",
            )
            .unwrap();
            initial.worker.join().unwrap();
            let id = db.list_watcher_root_configs().unwrap()[0].id.clone();
            let healthy = db.get_scan_root_health(Some(&id), None).unwrap();
            assert_eq!(healthy.health_status, "healthy");
            assert!(!healthy.needs_reconciliation);
            id
        };
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "watcher::tests::watcher_recovers_after_process_exit_before_the_first_durable_write", "--nocapture"])
            .env(CHILD, fixture.0.file_name().unwrap())
            .status().unwrap();
        assert_eq!(status.code(), Some(76));

        let app = tauri::test::mock_app();
        app.manage(FileWatcherManager::default());
        let db = Database::open(&path).unwrap();
        let before = db.get_scan_root_health(Some(&id), None).unwrap();
        assert_eq!(before.watcher_revision, before.watcher_applied_revision);
        assert!(!before.needs_reconciliation);
        let manager = app.state::<FileWatcherManager>();
        initialize_file_watcher(
            app.handle().clone(),
            &manager,
            &db,
            &ScanJobManager::default(),
            &DedupeJobManager::default(),
            &settings,
        );
        let pending = db.get_scan_root_health(Some(&id), None).unwrap();
        assert!(pending.needs_reconciliation);
        assert_eq!(
            pending.watcher_last_error_code.as_deref(),
            Some("watcher_session_gap")
        );
        assert_eq!(pending.current_generation, before.current_generation);
        assert!(pending.active_run_id.is_none());
        assert_eq!(
            db.conn()
                .unwrap()
                .query_row("SELECT COUNT(*) FROM scan_runs", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert!(
            db.recover_watcher_coverage().unwrap().is_empty(),
            "pending retry budget must survive repeated recovery"
        );
        crate::scanner::schedule_watcher_reconciliations(
            app.handle().clone(),
            db.clone(),
            ScanJobManager::default(),
            DedupeJobManager::default(),
        )
        .unwrap();
        let recovered = wait_for_watcher_root_reconciliation(&db, &id, 1);
        assert_eq!(recovered.watcher_revision, 1);
        let visible: bool = db
            .conn()
            .unwrap()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM files WHERE path = ?1 AND is_stale = 0)",
                [normalize_path(&root.join("arrived.txt"))],
                |row| row.get(0),
            )
            .unwrap();
        // The mock app owns the manager and the worker holds an app handle.
        // Use production shutdown to release the database before fixture drop.
        stop_file_watcher_for_shutdown(&manager, &db).unwrap();
        assert!(visible);
    }

    #[cfg(feature = "performance-test-tauri")]
    fn complete_snapshot<R: Runtime>(app: &AppHandle<R>, db: &Database, root: &Path) {
        let run = crate::scanner::start_performance_managed_scan(
            app.clone(),
            db.clone(),
            ScanJobManager::default(),
            DedupeJobManager::default(),
            root.to_owned(),
            format!("coverage-{}", uuid::Uuid::new_v4()),
            "background",
        )
        .unwrap();
        run.worker.join().unwrap();
        assert_eq!(
            db.get_scan_run_record(&run.run_id).unwrap().dto.status,
            "completed"
        );
    }

    #[cfg(feature = "performance-test-tauri")]
    #[test]
    fn clean_shutdown_and_pending_relaunch_do_not_dispatch_or_reset_budget() {
        let fixture = WatcherTestTree::new("clean-stop");
        let root = fixture.0.join("managed");
        fs::create_dir(&root).unwrap();
        let db = Database::open(fixture.0.join("state.sqlite3")).unwrap();
        let settings = AppSettings {
            default_scan_folders: vec![
                scan_root("managed", &root.to_string_lossy(), true),
                scan_root(
                    "disabled",
                    &fixture.0.join("disabled").to_string_lossy(),
                    false,
                ),
            ],
            ..AppSettings::default()
        };
        crate::settings::save_app_settings(&db, &settings).unwrap();
        let app = tauri::test::mock_app();
        let manager = FileWatcherManager::default();
        let start = || {
            initialize_file_watcher(
                app.handle().clone(),
                &manager,
                &db,
                &ScanJobManager::default(),
                &DedupeJobManager::default(),
                &settings,
            )
        };
        start();
        complete_snapshot(app.handle(), &db, &root);
        let id = db.list_watcher_root_configs().unwrap()[0].id.clone();
        let health = || db.get_scan_root_health(Some(&id), None).unwrap();
        assert_eq!(health().health_status, "healthy");
        stop_file_watcher_for_shutdown(&manager, &db).unwrap();
        let state = || -> (i64, i64, i64, i64) {
            db.conn()
                .unwrap()
                .query_row(
                    "SELECT watcher_revision, revision, (SELECT COUNT(*) FROM scan_runs),
                        (SELECT revision FROM dedupe_authority_state WHERE id=1)
                 FROM scan_roots WHERE id=?1",
                    [&id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .unwrap()
        };
        let before = state();
        assert_eq!(before.2, 1);
        fs::write(root.join("offline.txt"), b"offline").unwrap();
        start();
        assert_eq!(state(), before);
        assert!(health().needs_reconciliation);
        assert_eq!(
            health().watcher_last_error_code.as_deref(),
            Some("watcher_shutdown_gap")
        );
        db.mark_watcher_reconciliation(&id, "watcher_reconciliation_retry_exhausted", "existing")
            .unwrap();
        let exhausted = state();
        stop_file_watcher_for_shutdown(&manager, &db).unwrap();
        start();
        assert_eq!(state(), exhausted);
        assert_eq!(
            health().watcher_last_error_code.as_deref(),
            Some("watcher_reconciliation_retry_exhausted")
        );
    }

    #[cfg(feature = "performance-test-tauri")]
    #[test]
    fn all_registrations_failed_does_not_let_a_manual_snapshot_claim_coverage() {
        let fixture = WatcherTestTree::new("no-registration");
        let root = fixture.0.join("managed");
        fs::create_dir(&root).unwrap();
        let db = Database::open(fixture.0.join("state.sqlite3")).unwrap();
        let settings = AppSettings {
            default_scan_folders: vec![scan_root("managed", &root.to_string_lossy(), true)],
            ..AppSettings::default()
        };
        crate::settings::save_app_settings(&db, &settings).unwrap();
        db.sync_file_library_watcher_roots(&settings.default_scan_folders)
            .unwrap();
        let app = tauri::test::mock_app();
        let manager = FileWatcherManager::default();
        let jobs = ScanJobManager::default();
        let dedupe = DedupeJobManager::default();
        let mut attempts = 0;
        let result = start_backend_watcher_session(
            app.handle().clone(),
            vec![root.clone()],
            db.clone(),
            jobs.clone(),
            dedupe.clone(),
            |_, _| {
                attempts += 1;
                Err(notify::Error::generic("fixture failure"))
            },
        );
        assert!(matches!(result, Err(WatcherError::Notify(_))));
        assert_eq!(attempts, 3);
        complete_snapshot(app.handle(), &db, &root);
        let missed = db
            .get_scan_root_health(None, Some(&root.to_string_lossy()))
            .unwrap();
        assert!(missed.needs_reconciliation);
        assert_eq!(missed.health_status, "reconciliation_required");
        let file = root.join("after-scan.txt");
        fs::write(&file, b"offline").unwrap();
        reload_file_watcher_for_settings(
            app.handle().clone(),
            &manager,
            &db,
            &jobs,
            &dedupe,
            &settings,
        )
        .unwrap();
        let recovered =
            wait_for_watcher_root_reconciliation(&db, &missed.id, missed.watcher_revision);
        assert_eq!(recovered.health_status, "healthy");
        assert!(recovered.current_generation > missed.current_generation);
        assert!(db
            .conn()
            .unwrap()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM files WHERE path=?1 AND is_stale=0)",
                [normalize_path(&file)],
                |row| row.get::<_, bool>(0),
            )
            .unwrap());
    }

    #[cfg(feature = "performance-test-tauri")]
    #[test]
    fn failed_registration_survives_snapshot_until_live_reconciliation_and_keeps_sibling() {
        let fixture = WatcherTestTree::new("partial-registration");
        let a = fixture.0.join("available");
        let b = fixture.0.join("failed");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        let settings = AppSettings {
            default_scan_folders: vec![
                scan_root("a", &a.to_string_lossy(), true),
                scan_root("b", &b.to_string_lossy(), true),
            ],
            ..AppSettings::default()
        };
        let app = tauri::test::mock_app();
        let db = Database::open(fixture.0.join("state.sqlite3")).unwrap();
        crate::settings::save_app_settings(&db, &settings).unwrap();
        db.sync_file_library_watcher_roots(&settings.default_scan_folders)
            .unwrap();
        let manager = FileWatcherManager::default();
        let jobs = ScanJobManager::default();
        let dedupe = DedupeJobManager::default();
        let roots = vec![
            normalize_watch_root(&b).unwrap(),
            normalize_watch_root(&a).unwrap(),
        ];
        let mut attempts = (0, 0);
        manager
            .restart_with_roots(
                roots,
                |roots| {
                    start_backend_watcher_session(
                        app.handle().clone(),
                        roots,
                        db.clone(),
                        jobs.clone(),
                        dedupe.clone(),
                        |watcher, path| {
                            if path.ends_with("failed") {
                                attempts.1 += 1;
                                Err(notify::Error::generic("fixture failure"))
                            } else {
                                attempts.0 += 1;
                                watcher.watch(path, RecursiveMode::Recursive)
                            }
                        },
                    )
                },
                |_, _| unreachable!(),
            )
            .unwrap();
        assert_eq!(attempts, (1, 3));
        assert_eq!(manager.active_roots().unwrap(), [a.canonicalize().unwrap()]);
        complete_snapshot(app.handle(), &db, &a);
        complete_snapshot(app.handle(), &db, &b);
        let health = |p: &Path| {
            db.get_scan_root_health(None, Some(&p.to_string_lossy()))
                .unwrap()
        };
        assert_eq!(health(&a).health_status, "healthy");
        let missed = health(&b);
        assert!(missed.needs_reconciliation);
        assert_eq!(
            missed.watcher_last_error_code.as_deref(),
            Some("watcher_registration_failed")
        );
        let persisted: bool = db.conn().unwrap().query_row(
            "SELECT needs_reconciliation=1 AND health_status='reconciliation_required' AND watcher_last_error_code='watcher_registration_failed' FROM scan_roots WHERE id=?1", [&missed.id], |row| row.get(0)).unwrap();
        assert!(persisted);
        assert_eq!(
            crate::scanner::schedule_watcher_reconciliations(
                app.handle().clone(),
                db.clone(),
                jobs.clone(),
                dedupe.clone()
            )
            .unwrap(),
            0
        );
        let sibling = health(&a);
        fs::write(a.join("still-watched.txt"), b"live").unwrap();
        wait_for_watcher_root_reconciliation(&db, &sibling.id, sibling.watcher_revision + 1);
        assert_eq!(health(&b).current_generation, missed.current_generation);
        let file = b.join("between.txt");
        fs::write(&file, b"unobserved").unwrap();
        reload_file_watcher_for_settings(
            app.handle().clone(),
            &manager,
            &db,
            &jobs,
            &dedupe,
            &settings,
        )
        .unwrap();
        assert_eq!(manager.active_roots().unwrap().len(), 2);
        let recovered =
            wait_for_watcher_root_reconciliation(&db, &missed.id, missed.watcher_revision);
        assert_eq!(recovered.health_status, "healthy");
        assert!(recovered.current_generation > missed.current_generation);
        assert!(db
            .conn()
            .unwrap()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM files WHERE path=?1 AND is_stale=0)",
                [normalize_path(&file)],
                |row| row.get::<_, bool>(0)
            )
            .unwrap());
        wait_for_watcher_root_reconciliation(&db, &health(&a).id, 1);
        drop(manager);
        assert!(health(&a).needs_reconciliation);
        assert!(health(&b).needs_reconciliation);
    }

    #[cfg(feature = "performance-test-tauri")]
    fn start_global(db: &Database) -> Result<String, DbError> {
        let admitted = db.start_dedupe_run(&crate::db::StartDedupeRunRequest {
            scope: crate::db::DedupeScopeRequest {
                kind: "allManagedFileLibrary".to_string(),
                root_ids: Vec::new(),
            },
            request_key: Some(uuid::Uuid::new_v4().to_string()),
            parent_scan_session_id: None,
        })?;
        db.claim_dedupe_run(&admitted.run.id)?
            .expect("dedupe claimed");
        Ok(admitted.run.id)
    }

    #[cfg(feature = "performance-test-tauri")]
    fn publish_global(db: &Database, id: &str) {
        db.publish_dedupe_groups(id, &[], &crate::db::DedupeCheckpoint::default())
            .unwrap();
    }

    #[cfg(feature = "performance-test-tauri")]
    #[test]
    fn desktop_restart_defers_pending_dedupe_until_live_reconciliation() {
        let fixture = WatcherTestTree::new("startup-dispatch");
        let root = fixture.0.join("managed");
        fs::create_dir(&root).unwrap();
        let path = fixture.0.join("state.sqlite3");
        let settings = AppSettings {
            default_scan_folders: vec![scan_root("root", &root.to_string_lossy(), true)],
            ..AppSettings::default()
        };
        let app = tauri::test::mock_app();
        let db = Database::open(&path).unwrap();
        crate::settings::save_app_settings(&db, &settings).unwrap();
        db.sync_file_library_watcher_roots(&settings.default_scan_folders)
            .unwrap();
        complete_snapshot(app.handle(), &db, &root);
        let id = db.list_watcher_root_configs().unwrap()[0].id.clone();
        let session: String = db.conn().unwrap().query_row(
            "UPDATE scan_sessions SET dedupe_requested=1, dedupe_dispatch_state='pending' RETURNING id",
            [], |r| r.get(0)).unwrap();
        let baseline = start_global(&db).unwrap();
        publish_global(&db, &baseline);
        drop(db);

        let db = Database::open(&path).unwrap();
        require_desktop_coverage(&db);
        db.recover_dedupe_runs().unwrap();
        let manager = FileWatcherManager::default();
        let jobs = ScanJobManager::default();
        let dedupe = DedupeJobManager::default();
        let check_deferred = || {
            assert_eq!(
                db.get_dedupe_authority().unwrap().status,
                "rebuild_required"
            );
            assert_eq!(
                crate::scanner::resume_pending_dedupe_dispatches(
                    app.handle().clone(),
                    db.clone(),
                    dedupe.clone()
                )
                .unwrap(),
                0
            );
            assert!(db.claim_dedupe_dispatch(&session).unwrap().is_none());
            let pending = db.get_scan_session(&session).unwrap();
            assert_eq!(pending.dedupe_dispatch_state, "pending");
            assert_eq!(pending.dedupe_attempt_count, 0);
        };
        check_deferred();
        db.conn().unwrap().execute_batch(
            "CREATE TRIGGER no_gap BEFORE UPDATE OF watcher_revision ON scan_roots BEGIN SELECT RAISE(ABORT,'busy'); END;"
        ).unwrap();
        initialize_file_watcher(
            app.handle().clone(),
            &manager,
            &db,
            &jobs,
            &dedupe,
            &settings,
        );
        check_deferred();
        db.conn()
            .unwrap()
            .execute_batch("DROP TRIGGER no_gap")
            .unwrap();
        initialize_file_watcher(
            app.handle().clone(),
            &manager,
            &db,
            &jobs,
            &dedupe,
            &settings,
        );
        assert!(!manager.active_roots().unwrap().is_empty());
        check_deferred();
        assert!(db
            .get_scan_root_health(Some(&id), None)
            .unwrap()
            .active_run_id
            .is_none());
        crate::scanner::schedule_watcher_reconciliations(
            app.handle().clone(),
            db.clone(),
            jobs,
            dedupe,
        )
        .unwrap();
        wait_for_watcher_root_reconciliation(&db, &id, 1);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let result = db.get_scan_session(&session).unwrap();
            if result.dedupe_dispatch_state == "dispatched"
                && db.get_active_dedupe_run().unwrap().is_none()
            {
                assert_eq!(result.dedupe_attempt_count, 1);
                break;
            }
            assert!(
                Instant::now() < deadline,
                "dispatch did not resume: {result:?}"
            );
            thread::sleep(Duration::from_millis(20));
        }
        stop_file_watcher_for_shutdown(&manager, &db).unwrap();
    }

    #[cfg(feature = "performance-test-tauri")]
    #[test]
    fn recovery_sql_failure_is_nonfatal_visible_and_retryable() {
        use tauri::Listener;
        let fixture = WatcherTestTree::new("recovery-failure");
        let root = fixture.0.join("managed");
        fs::create_dir(&root).unwrap();
        let settings = AppSettings {
            default_scan_folders: vec![scan_root("root", &root.to_string_lossy(), true)],
            ..AppSettings::default()
        };
        let app = tauri::test::mock_app();
        let db = Database::open(fixture.0.join("state.sqlite3")).unwrap();
        crate::settings::save_app_settings(&db, &settings).unwrap();
        db.sync_file_library_watcher_roots(&settings.default_scan_folders)
            .unwrap();
        complete_snapshot(app.handle(), &db, &root);
        let id = db.list_watcher_root_configs().unwrap()[0].id.clone();
        let baseline = start_global(&db).unwrap();
        publish_global(&db, &baseline);
        let healthy = db.get_dedupe_authority().unwrap();
        assert_eq!(healthy.status, "healthy");
        let interrupted = start_global(&db).unwrap();
        db.conn().unwrap().execute_batch(
            "CREATE TRIGGER fixture_recovery_failure BEFORE UPDATE OF watcher_revision ON scan_roots BEGIN SELECT RAISE(ABORT, 'fixture'); END;"
        ).unwrap();
        let manager = FileWatcherManager::default();
        let jobs = ScanJobManager::default();
        let dedupe = DedupeJobManager::default();
        let (tx, rx) = mpsc::channel();
        app.listen_any(WATCHER_ERROR_EVENT_NAME, move |e| {
            let _ = tx.send(e.payload().to_owned());
        });
        initialize_file_watcher(
            app.handle().clone(),
            &manager,
            &db,
            &jobs,
            &dedupe,
            &settings,
        );
        assert!(rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .contains("watcher_recovery_failure"));
        assert!(manager.active_roots().unwrap().is_empty());
        assert!(
            db.get_scan_root_health(Some(&id), None)
                .unwrap()
                .needs_reconciliation
        );
        assert_eq!(
            db.list_scan_roots().unwrap()[0].health_status,
            "reconciliation_required"
        );
        assert!(crate::settings::get_app_settings(&db).is_ok());
        let degraded = db.get_dedupe_authority().unwrap();
        assert_eq!(healthy.revision, degraded.revision);
        assert_eq!(degraded.status, "rebuild_required");
        assert!(start_global(&db).is_err());
        publish_global(&db, &interrupted);
        assert_eq!(
            db.get_dedupe_run(&interrupted).unwrap().status,
            "completed_with_warnings"
        );
        assert_eq!(
            db.get_dedupe_authority()
                .unwrap()
                .last_authoritative_run_id
                .as_deref(),
            Some(baseline.as_str())
        );
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            use crate::file_workspace::{
                integration::{
                    types::{BrowseOpenRequest, BrowseStartEnumerationRequest},
                    FileWorkspaceRuntime,
                },
                WorkspacePlatform,
            };
            use crate::platform::macos::quick_look::MacThumbnailService;

            let ordinary = fixture.0.join("ordinary");
            fs::create_dir(&ordinary).unwrap();
            fs::write(ordinary.join("visible.txt"), b"files").unwrap();
            let files = FileWorkspaceRuntime::new(
                db.clone(),
                MacThumbnailService::new(fixture.0.join("thumbs")),
                fixture.0.join("cache"),
            )
            .unwrap();
            let opened = files
                .open_browse(BrowseOpenRequest {
                    platform: if cfg!(windows) {
                        WorkspacePlatform::Windows
                    } else {
                        WorkspacePlatform::Macos
                    },
                    routing_hint: ordinary.to_string_lossy().into_owned(),
                    display_hint: None,
                    global_entry_id: None,
                })
                .unwrap();
            let page = files
                .start_enumeration(BrowseStartEnumerationRequest {
                    session_id: opened.session_id,
                    request_id: "watcher-degraded".into(),
                    path_ref: opened.root_path_ref,
                    page_size: 16,
                    query: Default::default(),
                })
                .unwrap();
            assert!(page.entries.iter().any(|entry| entry.name == "visible.txt"));
        }
        db.conn()
            .unwrap()
            .execute_batch("DROP TRIGGER fixture_recovery_failure")
            .unwrap();
        reload_file_watcher_for_settings(
            app.handle().clone(),
            &manager,
            &db,
            &jobs,
            &dedupe,
            &settings,
        )
        .unwrap();
        assert_eq!(
            wait_for_watcher_root_reconciliation(&db, &id, 1).health_status,
            "healthy"
        );
        let restored = start_global(&db).unwrap();
        publish_global(&db, &restored);
        assert_eq!(db.get_dedupe_authority().unwrap().status, "healthy");
        // Drop the worker without a handoff write. The durable row remains
        // healthy and must still be masked until the next verified rebuild.
        drop(manager);
        assert_eq!(
            db.get_dedupe_authority().unwrap().status,
            "rebuild_required"
        );
        assert!(start_global(&db).is_err());
    }

    #[cfg(feature = "performance-test-tauri")]
    #[test]
    fn watcher_pending_gap_rechecks_revoked_settings_before_dispatch() {
        let fixture = WatcherTestTree::new("revoke-pending");
        let path = fixture.0.join("library");
        fs::create_dir_all(&path).unwrap();
        let db = Database::open(fixture.0.join("state.sqlite3")).unwrap();
        let root = scan_root("library", &path.to_string_lossy(), true);
        crate::settings::save_app_settings(
            &db,
            &AppSettings {
                default_scan_folders: vec![root.clone()],
                ..AppSettings::default()
            },
        )
        .unwrap();
        db.sync_file_library_watcher_roots(&[root]).unwrap();
        let id = db.list_watcher_root_configs().unwrap()[0].id.clone();
        let mut pending = PendingWatcherRecovery::default();
        pending.unrecorded.insert(id.clone());
        pending.to_schedule.insert(id.clone());
        crate::settings::save_app_settings(&db, &AppSettings::default()).unwrap();
        let app = tauri::test::mock_app();
        pending
            .recover(
                app.handle(),
                &db,
                &ScanJobManager::default(),
                &DedupeJobManager::default(),
            )
            .unwrap();
        assert!(pending.is_empty());
        assert!(db.recover_watcher_coverage().unwrap().is_empty());
        let after = db.get_scan_root_health(Some(&id), None).unwrap();
        assert_eq!(after.watcher_revision, 0);
        assert!(after.active_run_id.is_none());
        assert_eq!(after.current_generation, 0);
    }

    #[cfg(feature = "performance-test-tauri")]
    #[test]
    fn overflow_marks_managed_roots_for_durable_reconciliation() {
        let fixture = WatcherTestTree::new("overflow-state");
        let root_path = fixture.0.join("library");
        fs::create_dir_all(&root_path).expect("create managed root");
        let db = Database::open(fixture.0.join("state.sqlite3")).expect("open watcher test db");
        let root = scan_root("library", &root_path.to_string_lossy(), true);
        crate::settings::save_app_settings(
            &db,
            &AppSettings {
                default_scan_folders: vec![root.clone()],
                ..AppSettings::default()
            },
        )
        .expect("persist settings-owned root");
        db.sync_file_library_watcher_roots(&[root])
            .expect("sync managed root");
        let app = tauri::test::mock_app();
        let app_handle = app.handle().clone();
        let before = db
            .get_scan_root_health(None, Some(&root_path.to_string_lossy()))
            .expect("read root before overflow");

        mark_all_roots_for_reconciliation(&app_handle, &db, || {
            db.record_watcher_gap(
                None,
                "watcher_overflow",
                "The bounded watcher queue overflowed. A managed scan is required.",
            )
        })
        .unwrap();

        let after = db
            .get_scan_root_health(Some(&before.id), None)
            .expect("read root after overflow");
        assert!(after.needs_reconciliation);
        assert!(after.watcher_revision > before.watcher_revision);
        assert_eq!(
            after.watcher_last_error_code.as_deref(),
            Some("watcher_overflow")
        );
    }

    #[cfg(feature = "performance-test-tauri")]
    #[test]
    fn non_directory_managed_root_keeps_permission_required_health() {
        let fixture = WatcherTestTree::new("permission-state");
        let file_path = fixture.0.join("not-a-directory");
        fs::write(&file_path, b"fixture").expect("create non-directory root target");
        let db = Database::open(fixture.0.join("state.sqlite3")).expect("open watcher test db");
        db.sync_file_library_watcher_roots(&[scan_root(
            "library",
            &file_path.to_string_lossy(),
            true,
        )])
        .expect("sync managed root");
        let app = tauri::test::mock_app();
        app.manage(FileWatcherManager::default());
        let root = db
            .get_scan_root_health(None, Some(&file_path.to_string_lossy()))
            .expect("read root before permission check");

        let scheduled = crate::scanner::schedule_watcher_reconciliations(
            app.handle().clone(),
            db.clone(),
            ScanJobManager::default(),
            DedupeJobManager::default(),
        )
        .expect("check watcher roots");

        let after = db
            .get_scan_root_health(Some(&root.id), None)
            .expect("read root after permission check");
        assert_eq!(scheduled, 0);
        assert_eq!(after.health_status, "permission_required");
        assert_eq!(
            after.watcher_last_error_code.as_deref(),
            Some("permission_required")
        );
    }

    #[test]
    fn watcher_stop_interrupts_retry_backoff_even_with_a_full_event_queue() {
        let (tx, _rx) = mpsc::sync_channel(1);
        tx.send(WatcherInput::Notify(Event::default())).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let (started_tx, started_rx) = mpsc::channel();
        let (finished_tx, finished_rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            let mut calls = 0;
            let result =
                retry_watcher_while_running(&worker_stop, 3, &[Duration::from_secs(30)], || {
                    calls += 1;
                    started_tx.send(()).unwrap();
                    Err::<(), _>(DbError::Validation("transient_failure".into()))
                });
            finished_tx
                .send((calls, result.unwrap_err().to_string()))
                .unwrap();
        });

        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(finished_rx.recv_timeout(Duration::from_millis(25)).is_err());
        let stopper =
            thread::spawn(move || drop(WatcherSession::with_worker(Vec::new(), tx, stop, worker)));
        let (calls, error) = finished_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("stop must wake the parked retry without waiting for the deadline");
        stopper.join().unwrap();
        assert_eq!(calls, 1);
        assert_eq!(error, "transient_failure");
    }

    #[test]
    fn watcher_stop_prevents_starting_a_new_rule_or_mutation_attempt() {
        let stop = AtomicBool::new(true);
        let result = retry_watcher_while_running::<()>(&stop, 3, &WATCHER_RETRY_DELAYS, || {
            panic!("a stopped session cannot begin new work");
        });
        assert_eq!(result.unwrap_err().to_string(), "watcher_stopped");
    }

    #[test]
    fn bounded_retry_recovers_after_a_transient_rule_failure() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let delays = Arc::new(AtomicUsize::new(0));
        let attempts_for_operation = Arc::clone(&attempts);
        let delays_for_callback = Arc::clone(&delays);

        let result = bounded_retry(
            3,
            move || {
                let attempt = attempts_for_operation.fetch_add(1, Ordering::SeqCst);
                if attempt < 2 {
                    Err("temporary rule failure")
                } else {
                    Ok("recovered")
                }
            },
            move |_| {
                delays_for_callback.fetch_add(1, Ordering::SeqCst);
            },
        );

        assert_eq!(result.expect("bounded retry recovery"), "recovered");
        assert_eq!(attempts.load(Ordering::SeqCst), 3);
        assert_eq!(delays.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn bounded_retry_returns_the_last_permanent_rule_failure() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_for_operation = Arc::clone(&attempts);

        let result = bounded_retry(
            3,
            move || {
                attempts_for_operation.fetch_add(1, Ordering::SeqCst);
                Err::<(), _>("permanent rule failure")
            },
            |_| {},
        );

        assert_eq!(
            result.expect_err("permanent failure must remain visible"),
            "permanent rule failure"
        );
        assert_eq!(attempts.load(Ordering::SeqCst), 3);
    }

    fn scan_root(id: &str, path: &str, enabled: bool) -> ScanRootSetting {
        ScanRootSetting {
            id: id.to_string(),
            path: path.to_string(),
            label: id.to_string(),
            enabled,
            created_at: "2026-06-22T00:00:00.000Z".to_string(),
        }
    }

    #[cfg(feature = "performance-test-tauri")]
    fn wait_for_watcher_root_reconciliation(
        db: &Database,
        root_id: &str,
        minimum_revision: i64,
    ) -> crate::db::scan::ScanRootDto {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let root = db
                .get_scan_root_health(Some(root_id), None)
                .expect("read watcher root reconciliation state");
            if root.watcher_revision >= minimum_revision
                && root.watcher_revision == root.watcher_applied_revision
                && !root.needs_reconciliation
                && root.active_run_id.is_none()
            {
                return root;
            }
            assert!(
                Instant::now() < deadline,
                "watcher root reconciliation did not finish: {root:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn repeated_or_reordered_events_request_one_fresh_observation() {
        let path = "/Users/zen/Projects/replaced.txt";
        let hint = |kind| event_to_payload(Event::new(kind).add_path(path.into())).unwrap();
        let create = EventKind::Create(notify::event::CreateKind::File);
        let remove = EventKind::Remove(notify::event::RemoveKind::File);
        for events in [[create, remove, remove], [remove, create, create]] {
            let batch = coalesce_payloads(events.into_iter().map(hint).collect()).unwrap();
            assert_eq!(batch.paths, [path]);
            assert!(batch.reconciliation_paths.is_empty());
        }
    }

    fn search_root(id: &str, path: &str, enabled: bool) -> SearchRootSetting {
        SearchRootSetting {
            id: id.to_string(),
            path: path.to_string(),
            label: id.to_string(),
            enabled,
            created_at: "2026-06-22T00:00:00.000Z".to_string(),
        }
    }

    fn restart_test_session(
        manager: &FileWatcherManager,
        root: &str,
        starts: &Arc<AtomicUsize>,
        shutdowns: &Arc<AtomicUsize>,
    ) {
        let starts = Arc::clone(starts);
        let shutdowns = Arc::clone(shutdowns);
        manager
            .restart_with_roots(
                vec![PathBuf::from(root)],
                move |roots| {
                    starts.fetch_add(1, Ordering::SeqCst);
                    Ok(WatcherSession::new(roots, move || {
                        shutdowns.fetch_add(1, Ordering::SeqCst);
                    }))
                },
                |_, _| Ok(()),
            )
            .expect("restart test session");
    }
}

fn normalize_watch_root(path: &Path) -> Result<PathBuf, WatcherError> {
    if !path.exists() {
        return Err(WatcherError::MissingPath(normalize_path(path)));
    }
    if !path.is_dir() {
        return Err(WatcherError::NotDirectory(normalize_path(path)));
    }
    Ok(path.canonicalize()?)
}

fn is_ignored_path(path: &Path) -> bool {
    // Early filtering has no selected-root authority. Generated-build decisions
    // are made after root routing; dependencies/protected paths never override.
    ManagedPathFilter::new(path).excludes(path, path.is_dir())
}

fn normalize_event_paths(paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .filter(|path| !is_ignored_path(path))
        .map(|path| normalize_path(path))
        .collect()
}

fn normalize_path(path: &Path) -> String {
    crate::db::normalize_path_text(&path.to_string_lossy())
}

fn looks_absolute_path(path: &str) -> bool {
    Path::new(path).is_absolute()
        || path.starts_with('/')
        || path.starts_with('\\')
        || path.as_bytes().get(0..3).is_some_and(|prefix| {
            prefix[0].is_ascii_alphabetic()
                && prefix[1] == b':'
                && (prefix[2] == b'/' || prefix[2] == b'\\')
        })
}

fn current_timestamp_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}
