#[cfg(windows)]
#[test]
fn usn_replay_never_indexes_the_open_catalog_or_its_sidecars() {
    let path = TestDatabasePath::new();
    let db = Database::open(&path.0).unwrap();
    let mut volume = crate::global_index::tests::test_volume();
    volume.mount_path = path.0.parent().unwrap().to_string_lossy().into_owned();
    db.upsert_global_volume(&volume).unwrap();
    let mut sink = DatabaseIndexSink::new(db.clone(), None);
    sink.admit_source_operation(
        &volume, &uuid::Uuid::new_v4().to_string(),
        SourceOperationKind::Incremental, SourceOperationRoute::Service,
    ).unwrap();
    let entries = ["", "-wal", "-shm", "-journal"].map(|suffix| {
        let mut file = path.0.as_os_str().to_os_string();
        file.push(suffix);
        GlobalEntryInput::from_path(&volume.id, &PathBuf::from(file), PROVIDER_WINDOWS_MFT_USN)
    });
    for _ in 0..2 {
        assert_eq!(sink.write_batch(&entries).unwrap(), 0);
        for entry in &entries {
            assert!(db.get_global_entry(&entry.entry_id()).unwrap().is_none());
        }
    }
}

struct BusyCycleWorkerProvider {
    source: GlobalSourceDescriptor,
    discoveries: AtomicUsize,
    operations: AtomicUsize,
    discovered: SyncSender<usize>,
}

impl GlobalIndexProvider for BusyCycleWorkerProvider {
    fn discover_sources(&self) -> Result<Vec<GlobalSourceDescriptor>, GlobalIndexError> {
        let count = self.discoveries.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.discovered.send(count);
        Ok(vec![self.source.clone()])
    }

    fn start_initial_index(
        &self,
        _source: &GlobalSourceDescriptor,
        _sink: &mut dyn GlobalIndexSink,
        _cancel: &AtomicBool,
    ) -> Result<(), GlobalIndexError> {
        unreachable!("fixture source has an existing full-index baseline")
    }

    fn resume_incremental_sync(
        &self,
        source: &GlobalSourceDescriptor,
        sink: &mut dyn GlobalIndexSink,
        _cancel: &AtomicBool,
    ) -> Result<(), GlobalIndexError> {
        self.operations.fetch_add(1, Ordering::AcqRel);
        sink.checkpoint(&source.volume.id, Some("journal"), Some("43"))
    }

    fn pause(&self) -> Result<(), GlobalIndexError> {
        Ok(())
    }

    fn status(&self) -> Result<String, GlobalIndexError> {
        Ok("test".into())
    }

    fn shutdown(&self) -> Result<(), GlobalIndexError> {
        Ok(())
    }
}

#[test]
fn transient_sqlite_busy_keeps_coordinator_alive_until_a_new_wake() {
    let path = TestDatabasePath::new();
    let db = Database::open(&path.0).expect("open isolated coordinator test database");
    let source = diagnostic_source("source-worker-busy", INDEX_STATUS_READY, Some(1));
    db.upsert_global_volume(&source.volume)
        .expect("seed source before locking the database");
    db.set_test_busy_timeout_for_all_connections(
        5_000,
        std::time::Duration::from_millis(20),
    )
    .expect("bound only this test's lock wait");
    let blocker = rusqlite::Connection::open(&path.0).expect("open external writer");
    blocker
        .execute_batch("BEGIN IMMEDIATE")
        .expect("hold the database writer reservation");

    let (discovered_tx, discovered_rx) = sync_channel(4);
    let provider = Arc::new(BusyCycleWorkerProvider {
        source: source.clone(),
        discoveries: AtomicUsize::new(0),
        operations: AtomicUsize::new(0),
        discovered: discovered_tx,
    });
    let cancel = Arc::new(AtomicBool::new(false));
    let wake = Arc::new(GlobalIndexWakeSlot::default());
    let worker = {
        let db = db.clone();
        let provider = provider.clone();
        let cancel = cancel.clone();
        let wake = wake.clone();
        thread::spawn(move || run_index(provider, db, cancel, wake))
    };

    assert_eq!(
        discovered_rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .expect("first startup discovery"),
        1
    );
    wait_for_idle_wait(&wake, 0);
    assert!(!worker.is_finished(), "SQLite BUSY must not end the worker");
    assert_eq!(provider.operations.load(Ordering::Acquire), 0);
    assert!(matches!(
        discovered_rx.recv_timeout(std::time::Duration::from_millis(100)),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    ));

    blocker
        .execute_batch("ROLLBACK")
        .expect("release database writer reservation");
    let prior_waits = wake.snapshot().blocked_waits;
    wake.notify(GlobalIndexWakeReason::ExplicitCommand);
    assert_eq!(
        discovered_rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .expect("explicit event starts one new cycle"),
        2
    );
    wait_for_idle_wait(&wake, prior_waits);
    assert_eq!(provider.discoveries.load(Ordering::Acquire), 2);
    assert_eq!(provider.operations.load(Ordering::Acquire), 1);

    cancel.store(true, Ordering::Release);
    wake.shutdown();
    worker
        .join()
        .expect("join coordinator worker")
        .expect("worker shuts down after the event-driven recovery");
    let recovered = db
        .get_global_volume(&source.volume.id)
        .expect("read recovered source")
        .expect("source remains present");
    assert_eq!(recovered.index_status, INDEX_STATUS_READY);
    assert_eq!(recovered.journal_cursor.as_deref(), Some("43"));
    let operation = db
        .global_index_operation_state(&source.volume.id)
        .expect("read recovered operation")
        .expect("source operation remains present");
    assert_eq!(operation.revision, 1);
    assert_eq!(operation.owner_id, None);
}

struct BusyTopologyAuditProvider {
    initial_source: GlobalSourceDescriptor,
    added_source: GlobalSourceDescriptor,
    discoveries: AtomicUsize,
    audits: AtomicUsize,
    indexed_sources: AtomicUsize,
    discovered: SyncSender<(usize, Vec<String>)>,
    audited: SyncSender<(usize, Vec<String>)>,
}

impl GlobalIndexProvider for BusyTopologyAuditProvider {
    fn discover_sources(&self) -> Result<Vec<GlobalSourceDescriptor>, GlobalIndexError> {
        let count = self.discoveries.fetch_add(1, Ordering::AcqRel) + 1;
        let sources = if count == 1 {
            vec![self.initial_source.clone()]
        } else {
            vec![self.initial_source.clone(), self.added_source.clone()]
        };
        let ids = sources
            .iter()
            .map(|source| source.volume.id.clone())
            .collect();
        let _ = self.discovered.send((count, ids));
        Ok(sources)
    }

    fn start_initial_index(
        &self,
        _source: &GlobalSourceDescriptor,
        _sink: &mut dyn GlobalIndexSink,
        _cancel: &AtomicBool,
    ) -> Result<(), GlobalIndexError> {
        self.indexed_sources.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    fn resume_incremental_sync(
        &self,
        _source: &GlobalSourceDescriptor,
        _sink: &mut dyn GlobalIndexSink,
        _cancel: &AtomicBool,
    ) -> Result<(), GlobalIndexError> {
        self.indexed_sources.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    fn pause(&self) -> Result<(), GlobalIndexError> {
        Ok(())
    }

    fn status(&self) -> Result<String, GlobalIndexError> {
        Ok("test".into())
    }

    fn shutdown(&self) -> Result<(), GlobalIndexError> {
        Ok(())
    }

    fn audit_source_topology(
        &self,
    ) -> Result<Option<Vec<GlobalSourceDescriptor>>, GlobalIndexError> {
        let count = self.audits.fetch_add(1, Ordering::AcqRel) + 1;
        let sources = if count == 1 {
            vec![self.initial_source.clone()]
        } else {
            vec![self.initial_source.clone(), self.added_source.clone()]
        };
        let ids = sources
            .iter()
            .map(|source| source.volume.id.clone())
            .collect();
        let _ = self.audited.send((count, ids));
        Ok(Some(sources))
    }

    fn topology_audit_interval(&self) -> Option<std::time::Duration> {
        Some(std::time::Duration::from_millis(100))
    }
}

#[test]
fn sqlite_busy_keeps_low_frequency_topology_audit_without_command_retry() {
    let path = TestDatabasePath::new();
    let db = Database::open(&path.0).expect("open topology-audit test database");
    let initial = diagnostic_source("source-topology-initial", INDEX_STATUS_READY, None);
    let added = diagnostic_source("source-topology-added", INDEX_STATUS_READY, None);
    db.upsert_global_volume(&initial.volume)
        .expect("seed initial source before locking database");
    db.set_test_busy_timeout_for_all_connections(
        5_000,
        std::time::Duration::from_millis(20),
    )
    .expect("bound only this test's lock wait");
    let blocker = rusqlite::Connection::open(&path.0).expect("open external writer");
    blocker
        .execute_batch("BEGIN IMMEDIATE")
        .expect("hold database writer reservation");

    let (discovered_tx, discovered_rx) = sync_channel(4);
    let (audited_tx, audited_rx) = sync_channel(4);
    let provider = Arc::new(BusyTopologyAuditProvider {
        initial_source: initial.clone(),
        added_source: added.clone(),
        discoveries: AtomicUsize::new(0),
        audits: AtomicUsize::new(0),
        indexed_sources: AtomicUsize::new(0),
        discovered: discovered_tx,
        audited: audited_tx,
    });
    let cancel = Arc::new(AtomicBool::new(false));
    let wake = Arc::new(GlobalIndexWakeSlot::default());
    let worker = {
        let db = db.clone();
        let provider = provider.clone();
        let cancel = cancel.clone();
        let wake = wake.clone();
        thread::spawn(move || run_index(provider, db, cancel, wake))
    };

    assert_eq!(
        discovered_rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .expect("startup source discovery"),
        (1, vec![initial.volume.id.clone()])
    );
    assert_eq!(
        audited_rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .expect("low-frequency audit runs after SQLite BUSY"),
        (1, vec![initial.volume.id.clone()]),
        "unchanged topology must not replay the failed indexing cycle"
    );
    assert_eq!(provider.discoveries.load(Ordering::Acquire), 1);
    assert_eq!(provider.indexed_sources.load(Ordering::Acquire), 0);
    assert_eq!(
        wake.snapshot().notifications,
        0,
        "unchanged topology must not enqueue an indexing wake"
    );

    blocker
        .execute_batch("ROLLBACK")
        .expect("release writer without notifying the coordinator");
    assert_eq!(
        audited_rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .expect("next low-frequency audit observes topology change"),
        (2, vec![initial.volume.id.clone(), added.volume.id.clone()])
    );
    assert_eq!(
        discovered_rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .expect("topology change starts one cycle without an explicit command"),
        (2, vec![initial.volume.id.clone(), added.volume.id.clone()])
    );
    let before_completion_wait = wake.snapshot().blocked_waits;
    wait_for_idle_wait(&wake, before_completion_wait);
    assert_eq!(provider.discoveries.load(Ordering::Acquire), 2);
    assert_eq!(provider.indexed_sources.load(Ordering::Acquire), 2);
    assert_eq!(provider.audits.load(Ordering::Acquire), 2);
    assert_eq!(
        wake.snapshot().notifications,
        1,
        "only the detected topology change wakes the follow-up cycle"
    );
    let indexed_added_source = db
        .get_global_volume(&added.volume.id)
        .expect("read topology-added source")
        .expect("topology-added source was persisted");
    assert_eq!(indexed_added_source.index_status, INDEX_STATUS_READY);

    cancel.store(true, Ordering::Release);
    wake.shutdown();
    worker
        .join()
        .expect("join topology-audit worker")
        .expect("topology-audit worker exits cleanly");
}

struct RecoveryOutcomeProvider {
    source: GlobalSourceDescriptor,
    outcome: u8,
    rebuilds: AtomicUsize,
}
impl GlobalIndexProvider for RecoveryOutcomeProvider {
    fn discover_sources(&self) -> Result<Vec<GlobalSourceDescriptor>, GlobalIndexError> {
        Ok(vec![self.source.clone()])
    }
    fn start_initial_index(
        &self,
        _: &GlobalSourceDescriptor,
        _: &mut dyn GlobalIndexSink,
        _: &AtomicBool,
    ) -> Result<(), GlobalIndexError> {
        unreachable!()
    }
    fn resume_incremental_sync(
        &self,
        source: &GlobalSourceDescriptor,
        sink: &mut dyn GlobalIndexSink,
        cancel: &AtomicBool,
    ) -> Result<(), GlobalIndexError> {
        match self.outcome {
            0 => Err(GlobalIndexError::RebuildRequired("changed journal".into())),
            1 => {
                cancel.store(true, Ordering::Release);
                Err(GlobalIndexError::Paused)
            }
            2 => Err(GlobalIndexError::Paused),
            _ => {
                sink.set_source_state(
                    &source.volume.id,
                    INDEX_STATUS_PERMISSION_REQUIRED,
                    Some("access denied"),
                )?;
                Err(GlobalIndexError::Provider("access denied".into()))
            }
        }
    }
    fn rebuild(
        &self,
        source: &GlobalSourceDescriptor,
        sink: &mut dyn GlobalIndexSink,
        _: &AtomicBool,
    ) -> Result<(), GlobalIndexError> {
        self.rebuilds.fetch_add(1, Ordering::AcqRel);
        sink.checkpoint(&source.volume.id, Some("new-journal"), Some("100"))?;
        Ok(())
    }
    fn pause(&self) -> Result<(), GlobalIndexError> {
        Ok(())
    }
    fn status(&self) -> Result<String, GlobalIndexError> {
        Ok("test".into())
    }
    fn shutdown(&self) -> Result<(), GlobalIndexError> {
        Ok(())
    }
}

#[test]
fn typed_recovery_survives_cycle_and_next_admitted_rebuild_reaches_ready() {
    for outcome in 0..4 {
        let path = TestDatabasePath::new();
        let db = Database::open(&path.0).unwrap();
        let source = GlobalSourceDescriptor {
            volume: GlobalVolume {
                id: "recovery-test".into(),
                platform: "windows".into(),
                stable_volume_id: "recovery-test".into(),
                display_name: "test".into(),
                mount_path: "test://metadata-only".into(),
                filesystem_type: "NTFS".into(),
                drive_kind: "fixed".into(),
                enabled: true,
                scope_authorization_state: "authorized".to_string(),
                provider: PROVIDER_WINDOWS_MFT_USN.into(),
                index_status: INDEX_STATUS_READY.into(),
                last_error: None,
                journal_id: Some("old".into()),
                journal_cursor: Some("42".into()),
                last_full_index_at: Some(1),
                last_incremental_sync_at: Some(1),
                entry_count: 0,
                created_at: 1,
                updated_at: 1,
            },
        };
        db.upsert_global_volume(&source.volume).unwrap();
        let provider = RecoveryOutcomeProvider {
            source,
            outcome,
            rebuilds: AtomicUsize::new(0),
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let wake = GlobalIndexWakeSlot::default();
        run_index_cycle(&provider, &db, &cancel, &wake).unwrap();
        let first = db.get_global_volume("recovery-test").unwrap().unwrap();
        match outcome {
            0 => {
                assert_eq!(first.index_status, INDEX_STATUS_REBUILD_REQUIRED);
                assert_eq!(wake.snapshot().notifications, 1);
                assert_eq!(provider.rebuilds.load(Ordering::Acquire), 0);
                run_index_cycle(&provider, &db, &cancel, &wake).unwrap();
                assert_eq!(provider.rebuilds.load(Ordering::Acquire), 1);
                let final_source = db.get_global_volume("recovery-test").unwrap().unwrap();
                assert_eq!(final_source.index_status, INDEX_STATUS_READY);
                assert_eq!(final_source.journal_cursor.as_deref(), Some("100"));
                assert!(final_source.last_full_index_at.unwrap() > 1);
            }
            1 | 2 => {
                assert_eq!(first.index_status, INDEX_STATUS_PAUSED);
                assert!(first.last_error.is_none());
            }
            _ => assert_eq!(first.index_status, INDEX_STATUS_PERMISSION_REQUIRED),
        }
    }
}

const SERVICE_BUSY_MESSAGE: &str = "Another global index operation is already running";
const DIAGNOSTIC_EVIDENCE_LIMIT: usize = 8;
const DIAGNOSTIC_ID_MAX_BYTES: usize = 128;

enum DiagnosticOutcome {
    Success,
    ServiceBusy,
    PermissionDenied,
    PauseAfterRetirement,
    CompleteBaseline(Box<GlobalEntryInput>),
}

struct BoundedDiagnosticEvidence {
    events: std::collections::VecDeque<serde_json::Value>,
}

struct DiagnosticEvent<'a> {
    source_id: &'a str,
    operation_id: &'a str,
    request_id: &'a str,
    service_status: Option<&'a str>,
    request_result: &'a str,
    error_category: &'a str,
    persisted_source_status: &'a str,
}

impl BoundedDiagnosticEvidence {
    fn new() -> Self {
        Self {
            events: std::collections::VecDeque::new(),
        }
    }

    fn push(&mut self, event: DiagnosticEvent<'_>) {
        for (field, value) in [
            ("source_id", event.source_id),
            ("operation_id", event.operation_id),
            ("request_id", event.request_id),
        ] {
            assert!(
                value.len() <= DIAGNOSTIC_ID_MAX_BYTES,
                "diagnostic {field} exceeds the fixed evidence bound"
            );
        }
        assert_ne!(event.operation_id, event.request_id);
        if self.events.len() == DIAGNOSTIC_EVIDENCE_LIMIT {
            self.events.pop_front();
        }
        self.events.push_back(serde_json::json!({
            "source_id": event.source_id,
            "operation_id": event.operation_id,
            "request_id": event.request_id,
            "service_status": event.service_status,
            "request_result": event.request_result,
            "error_category": event.error_category,
            "persisted_source_status": event.persisted_source_status,
            "identity_kind": "test_fixture"
        }));
    }

    fn json(&self) -> String {
        serde_json::json!({
            "limit": DIAGNOSTIC_EVIDENCE_LIMIT,
            "events": &self.events
        })
        .to_string()
    }

    fn assert_sanitized(&self) {
        let evidence = self.json();
        assert!(!evidence.contains("mount_path"));
        assert!(!evidence.contains("test://"));
        assert!(!evidence.contains("file_content"));
    }

    fn emit(&self) {
        self.assert_sanitized();
        println!("issue328_diagnostic_evidence {}", self.json());
    }
}

fn diagnostic_source(
    id: &str,
    index_status: &str,
    last_full_index_at: Option<i64>,
) -> GlobalSourceDescriptor {
    GlobalSourceDescriptor {
        volume: GlobalVolume {
            id: id.to_string(),
            platform: "windows".to_string(),
            stable_volume_id: format!("test-volume-{id}"),
            display_name: format!("test-{id}"),
            mount_path: format!("test://{id}"),
            filesystem_type: "ntfs".to_string(),
            drive_kind: "fixed".to_string(),
            enabled: true,
            scope_authorization_state: "authorized".to_string(),
            provider: PROVIDER_WINDOWS_MFT_USN.to_string(),
            index_status: index_status.to_string(),
            last_error: None,
            journal_id: None,
            journal_cursor: None,
            last_full_index_at,
            last_incremental_sync_at: last_full_index_at,
            entry_count: 0,
            created_at: 1,
            updated_at: 1,
        },
    }
}

struct MultiVolumeDiagnosticProvider {
    sources: Vec<GlobalSourceDescriptor>,
    discoveries: AtomicUsize,
    audit_schedules: AtomicUsize,
    outcomes: std::sync::Mutex<
        std::collections::HashMap<String, std::collections::VecDeque<DiagnosticOutcome>>,
    >,
    operations: std::sync::Mutex<Vec<(String, &'static str)>>,
    operation_signal: Option<std::sync::mpsc::SyncSender<(String, &'static str)>>,
    operation_gate: Option<OperationGate>,
}

struct OperationGate {
    source_id: String,
    started: std::sync::mpsc::SyncSender<()>,
    release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
    used: AtomicBool,
}

impl MultiVolumeDiagnosticProvider {
    fn new(
        sources: Vec<GlobalSourceDescriptor>,
        outcomes: std::collections::HashMap<
            String,
            std::collections::VecDeque<DiagnosticOutcome>,
        >,
        operation_signal: Option<std::sync::mpsc::SyncSender<(String, &'static str)>>,
        operation_gate: Option<OperationGate>,
    ) -> Self {
        Self {
            sources,
            discoveries: AtomicUsize::new(0),
            audit_schedules: AtomicUsize::new(0),
            outcomes: std::sync::Mutex::new(outcomes),
            operations: std::sync::Mutex::new(Vec::new()),
            operation_signal,
            operation_gate,
        }
    }

    fn run_operation(
        &self,
        source: &GlobalSourceDescriptor,
        sink: &mut dyn GlobalIndexSink,
        operation: &'static str,
    ) -> Result<(), GlobalIndexError> {
        let source_id = source.volume.id.clone();
        let outcome = self
            .outcomes
            .lock()
            .expect("diagnostic outcomes")
            .get_mut(&source_id)
            .and_then(std::collections::VecDeque::pop_front)
            .unwrap_or(DiagnosticOutcome::Success);
        if !matches!(outcome, DiagnosticOutcome::ServiceBusy) {
            let kind = match operation {
                "start_initial_index" => SourceOperationKind::Initial,
                "rebuild" => SourceOperationKind::Rebuild,
                _ => SourceOperationKind::Incremental,
            };
            sink.admit_source_operation(
                &source.volume,
                &uuid::Uuid::new_v4().to_string(),
                kind,
                SourceOperationRoute::Service,
            )?;
        }
        self.operations
            .lock()
            .expect("diagnostic operation log")
            .push((source_id.clone(), operation));
        if let Some(signal) = &self.operation_signal {
            let _ = signal.try_send((source_id.clone(), operation));
        }
        if let Some(gate) = &self.operation_gate {
            if gate.source_id == source_id
                && !matches!(outcome, DiagnosticOutcome::ServiceBusy)
                && !gate.used.swap(true, Ordering::AcqRel)
            {
                gate.started
                    .send(())
                    .expect("multi-volume test observes the active source");
                gate.release
                    .lock()
                    .expect("multi-volume operation gate")
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .expect("multi-volume test releases the active source");
            }
        }
        match outcome {
            DiagnosticOutcome::Success => Ok(()),
            DiagnosticOutcome::ServiceBusy => {
                Err(GlobalIndexError::ServiceBusy(SERVICE_BUSY_MESSAGE.to_string()))
            }
            DiagnosticOutcome::PauseAfterRetirement => {
                sink.mark_volume_entries_stale(&source_id)?;
                Err(GlobalIndexError::Paused)
            }
            DiagnosticOutcome::CompleteBaseline(entry) => {
                assert_eq!(operation, "rebuild", "a retired baseline cannot resume USN");
                sink.mark_volume_entries_stale(&source_id)?;
                sink.write_batch(std::slice::from_ref(entry.as_ref()))?;
                sink.checkpoint(&source_id, Some("9"), Some("200"))
            }
            DiagnosticOutcome::PermissionDenied => {
                sink.set_source_state(
                    &source_id,
                    INDEX_STATUS_PERMISSION_REQUIRED,
                    Some("source_access_denied"),
                )?;
                Err(GlobalIndexError::Provider("source_access_denied".to_string()))
            }
        }
    }

    fn operation_count(&self, source_id: &str) -> usize {
        self.operations
            .lock()
            .expect("diagnostic operation log")
            .iter()
            .filter(|(id, _)| id.as_str() == source_id)
            .count()
    }
}

impl GlobalIndexProvider for MultiVolumeDiagnosticProvider {
    fn has_external_source_operation_admission(&self) -> bool {
        true
    }

    fn topology_audit_interval(&self) -> Option<Duration> {
        self.audit_schedules.fetch_add(1, Ordering::AcqRel);
        Some(Duration::from_secs(300))
    }

    fn discover_sources(&self) -> Result<Vec<GlobalSourceDescriptor>, GlobalIndexError> {
        self.discoveries.fetch_add(1, Ordering::AcqRel);
        Ok(self.sources.clone())
    }

    fn start_initial_index(
        &self,
        source: &GlobalSourceDescriptor,
        sink: &mut dyn GlobalIndexSink,
        _: &AtomicBool,
    ) -> Result<(), GlobalIndexError> {
        self.run_operation(source, sink, "start_initial_index")
    }

    fn resume_incremental_sync(
        &self,
        source: &GlobalSourceDescriptor,
        sink: &mut dyn GlobalIndexSink,
        _: &AtomicBool,
    ) -> Result<(), GlobalIndexError> {
        self.run_operation(source, sink, "resume_incremental_sync")
    }

    fn rebuild(
        &self,
        source: &GlobalSourceDescriptor,
        sink: &mut dyn GlobalIndexSink,
        _: &AtomicBool,
    ) -> Result<(), GlobalIndexError> {
        self.run_operation(source, sink, "rebuild")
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
fn multivolume_busy_and_source_failures_keep_independent_durable_statuses() {
    let path = TestDatabasePath::new();
    let db = Database::open(&path.0).expect("open isolated multi-volume database");
    let source_a = diagnostic_source("source-a", INDEX_STATUS_READY, Some(1));
    let mut source_b = diagnostic_source("source-b", INDEX_STATUS_ERROR, Some(1));
    source_b.volume.last_error = Some("previous_service_busy".to_string());
    let mut source_c = diagnostic_source(
        "source-c",
        INDEX_STATUS_PERMISSION_REQUIRED,
        Some(1),
    );
    source_c.volume.last_error = Some("source_access_denied".to_string());
    let sources = vec![source_a, source_b, source_c];
    for source in &sources {
        db.upsert_global_volume(&source.volume)
            .expect("seed fixture source");
    }

    let outcomes = std::collections::HashMap::from([
        (
            "source-a".to_string(),
            std::collections::VecDeque::from([DiagnosticOutcome::Success]),
        ),
        (
            "source-b".to_string(),
            std::collections::VecDeque::from([
                DiagnosticOutcome::ServiceBusy,
                DiagnosticOutcome::Success,
            ]),
        ),
        (
            "source-c".to_string(),
            std::collections::VecDeque::from([DiagnosticOutcome::PermissionDenied]),
        ),
    ]);
    let (operation_started_tx, operation_started_rx) = std::sync::mpsc::sync_channel(1);
    let (release_operation_tx, release_operation_rx) = std::sync::mpsc::sync_channel(1);
    let provider = Arc::new(MultiVolumeDiagnosticProvider::new(
        sources,
        outcomes,
        None,
        Some(OperationGate {
            source_id: "source-a".to_string(),
            started: operation_started_tx,
            release: std::sync::Mutex::new(release_operation_rx),
            used: AtomicBool::new(false),
        }),
    ));
    let cancel = Arc::new(AtomicBool::new(false));
    let wake = Arc::new(GlobalIndexWakeSlot::default());

    let cycle_db = db.clone();
    let cycle_cancel = cancel.clone();
    let cycle_wake = wake.clone();
    let cycle_provider = provider.clone();
    let cycle = thread::spawn(move || {
        run_index_cycle(
            cycle_provider.as_ref(),
            &cycle_db,
            &cycle_cancel,
            &cycle_wake,
        )
    });
    operation_started_rx
        .recv_timeout(std::time::Duration::from_secs(3))
        .expect("first volume enters the active indexing operation");

    let active_source = db.get_global_volume("source-a").unwrap().unwrap();
    let prior_busy_source = db.get_global_volume("source-b").unwrap().unwrap();
    let prior_permission_source = db.get_global_volume("source-c").unwrap().unwrap();
    assert_eq!(active_source.index_status, INDEX_STATUS_SYNCING);
    let active_operation = db
        .global_index_operation_state("source-a")
        .unwrap()
        .unwrap();
    assert_eq!(active_operation.operation_state.as_deref(), Some("running"));
    assert!(active_operation.owner_id.is_some());
    assert_eq!(prior_busy_source.index_status, INDEX_STATUS_ERROR);
    assert_eq!(
        prior_busy_source.last_error.as_deref(),
        Some("previous_service_busy")
    );
    assert_eq!(
        prior_permission_source.index_status,
        INDEX_STATUS_PERMISSION_REQUIRED
    );
    assert_eq!(
        prior_permission_source.last_error.as_deref(),
        Some("source_access_denied")
    );
    let active_aggregate = db.global_index_status().expect("active aggregate status");
    assert_eq!(active_aggregate.status, INDEX_STATUS_ERROR);
    assert_eq!(active_aggregate.indexed_volumes, 3);
    assert_eq!(active_aggregate.ready_volumes, 0);
    assert_eq!(active_aggregate.pending_volumes, 1);
    assert_eq!(active_aggregate.total_entries, 0);
    assert!(!active_aggregate.collection_complete);

    let mut evidence = BoundedDiagnosticEvidence::new();
    evidence.push(DiagnosticEvent {
        source_id: "source-a",
        operation_id: "fixture-operation-a-active",
        request_id: "fixture-request-a-active",
        service_status: None,
        request_result: "accepted",
        error_category: "none",
        persisted_source_status: &active_source.index_status,
    });
    evidence.push(DiagnosticEvent {
        source_id: "source-b",
        operation_id: "fixture-operation-b-prior",
        request_id: "fixture-request-b-prior",
        service_status: None,
        request_result: "prior_rejected",
        error_category: "service_busy",
        persisted_source_status: &prior_busy_source.index_status,
    });
    evidence.push(DiagnosticEvent {
        source_id: "source-c",
        operation_id: "fixture-operation-c-prior",
        request_id: "fixture-request-c-prior",
        service_status: None,
        request_result: "prior_failed",
        error_category: "source_permission_error",
        persisted_source_status: &prior_permission_source.index_status,
    });

    release_operation_tx
        .send(())
        .expect("release active first volume");
    cycle
        .join()
        .expect("multi-volume cycle thread remains alive")
        .expect("source-level outcomes do not abort the remaining volume cycle");

    let source_a = db.get_global_volume("source-a").unwrap().unwrap();
    let source_b = db.get_global_volume("source-b").unwrap().unwrap();
    let source_c = db.get_global_volume("source-c").unwrap().unwrap();
    assert_eq!(source_a.index_status, INDEX_STATUS_READY);
    assert_eq!(source_b.index_status, INDEX_STATUS_ERROR);
    assert_eq!(source_b.last_error.as_deref(), Some("previous_service_busy"));
    assert_eq!(
        source_c.index_status,
        INDEX_STATUS_PERMISSION_REQUIRED,
        "a genuine source error keeps its typed source state"
    );
    assert_eq!(provider.operation_count("source-a"), 1);
    assert_eq!(provider.operation_count("source-b"), 1);
    assert_eq!(provider.operation_count("source-c"), 1);
    assert_eq!(wake.snapshot().notifications, 0);

    let aggregate = db.global_index_status().expect("aggregate source status");
    assert_eq!(aggregate.status, "partial");
    assert_eq!(aggregate.indexed_volumes, 3);
    assert_eq!(aggregate.ready_volumes, 1);
    assert_eq!(aggregate.pending_volumes, 0);
    assert!(!aggregate.collection_complete);

    evidence.push(DiagnosticEvent {
        source_id: "source-a",
        operation_id: "fixture-operation-a-cycle-1",
        request_id: "fixture-request-a-cycle-1",
        service_status: None,
        request_result: "accepted",
        error_category: "none",
        persisted_source_status: &source_a.index_status,
    });
    evidence.push(DiagnosticEvent {
        source_id: "source-b",
        operation_id: "fixture-operation-b-cycle-1",
        request_id: "fixture-request-b-cycle-1",
        service_status: Some("indexing"),
        request_result: "rejected",
        error_category: "service_busy",
        persisted_source_status: &source_b.index_status,
    });
    evidence.push(DiagnosticEvent {
        source_id: "source-c",
        operation_id: "fixture-operation-c-cycle-1",
        request_id: "fixture-request-c-cycle-1",
        service_status: None,
        request_result: "failed",
        error_category: "source_permission_error",
        persisted_source_status: &source_c.index_status,
    });
    evidence.emit();

    // The explicit second cycle is the only retry exercised here. The cycle
    // itself neither retries the busy volume nor signals an automatic retry.
    wake.notify(GlobalIndexWakeReason::ExplicitCommand);
    run_index_cycle(provider.as_ref(), &db, &cancel, &wake)
        .expect("a later explicit cycle can retry the busy source");
    let retried_source = db.get_global_volume("source-b").unwrap().unwrap();
    assert_eq!(retried_source.index_status, INDEX_STATUS_READY);
    assert_eq!(provider.operation_count("source-b"), 2);
    assert_eq!(provider.operation_count("source-c"), 2);
    evidence.push(DiagnosticEvent {
        source_id: "source-b",
        operation_id: "fixture-operation-b-retry",
        request_id: "fixture-request-b-retry",
        service_status: None,
        request_result: "explicit_wake_succeeded",
        error_category: "none",
        persisted_source_status: &retried_source.index_status,
    });
    evidence.emit();

    drop(db);
    drop(path);
}

#[test]
fn diagnostic_evidence_is_bounded_and_excludes_paths_and_content() {
    let mut evidence = BoundedDiagnosticEvidence::new();
    for index in 0..(DIAGNOSTIC_EVIDENCE_LIMIT + 3) {
        evidence.push(DiagnosticEvent {
            source_id: &format!("source-{index}"),
            operation_id: &format!("fixture-operation-{index}"),
            request_id: &format!("fixture-request-{index}"),
            service_status: Some("indexing"),
            request_result: "rejected",
            error_category: "service_busy",
            persisted_source_status: INDEX_STATUS_ERROR,
        });
    }

    assert_eq!(evidence.events.len(), DIAGNOSTIC_EVIDENCE_LIMIT);
    let serialized = evidence.json();
    assert!(serialized.contains("source_id"));
    assert!(serialized.contains("operation_id"));
    assert!(serialized.contains("request_id"));
    assert!(serialized.contains("service_status"));
    assert!(serialized.contains("request_result"));
    assert!(serialized.contains("error_category"));
    assert!(!serialized.contains("mount_path"));
    assert!(!serialized.contains("test://"));
    assert!(!serialized.contains("file_content"));
    evidence.emit();
}

struct BlockingLifecycleProvider {
    source: GlobalSourceDescriptor,
    operations: std::sync::Mutex<Vec<&'static str>>,
    first_started: std::sync::mpsc::SyncSender<()>,
    release_first: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
    active_operations: AtomicUsize,
    max_active_operations: AtomicUsize,
}

impl BlockingLifecycleProvider {
    fn run_operation(&self, operation: &'static str) -> Result<(), GlobalIndexError> {
        let active = self.active_operations.fetch_add(1, Ordering::AcqRel) + 1;
        self.max_active_operations
            .fetch_max(active, Ordering::AcqRel);
        let call_number = {
            let mut operations = self.operations.lock().expect("lifecycle operation log");
            operations.push(operation);
            operations.len()
        };
        if call_number == 1 {
            self.first_started
                .send(())
                .expect("lifecycle test waits for first operation");
            self.release_first
                .lock()
                .expect("lifecycle release receiver")
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("test releases the first operation");
        }
        self.active_operations.fetch_sub(1, Ordering::AcqRel);
        Ok(())
    }

    fn operation_log(&self) -> Vec<&'static str> {
        self.operations
            .lock()
            .expect("lifecycle operation log")
            .clone()
    }
}

impl GlobalIndexProvider for BlockingLifecycleProvider {
    fn discover_sources(&self) -> Result<Vec<GlobalSourceDescriptor>, GlobalIndexError> {
        Ok(vec![self.source.clone()])
    }

    fn start_initial_index(
        &self,
        _: &GlobalSourceDescriptor,
        _: &mut dyn GlobalIndexSink,
        _: &AtomicBool,
    ) -> Result<(), GlobalIndexError> {
        self.run_operation("start_initial_index")
    }

    fn resume_incremental_sync(
        &self,
        _: &GlobalSourceDescriptor,
        _: &mut dyn GlobalIndexSink,
        _: &AtomicBool,
    ) -> Result<(), GlobalIndexError> {
        self.run_operation("resume_incremental_sync")
    }

    fn rebuild(
        &self,
        _: &GlobalSourceDescriptor,
        _: &mut dyn GlobalIndexSink,
        _: &AtomicBool,
    ) -> Result<(), GlobalIndexError> {
        self.run_operation("rebuild")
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
fn repeated_same_source_lifecycle_requests_are_serialized_and_rebuild_wakes_coalesce() {
    let path = TestDatabasePath::new();
    let db = Database::open(&path.0).expect("open isolated lifecycle database");
    let source = diagnostic_source("source-lifecycle", INDEX_STATUS_DISCOVERED, None);
    db.upsert_global_volume(&source.volume)
        .expect("seed lifecycle source");
    let (started_tx, started_rx) = std::sync::mpsc::sync_channel(1);
    let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
    let provider = Arc::new(BlockingLifecycleProvider {
        source: source.clone(),
        operations: std::sync::Mutex::new(Vec::new()),
        first_started: started_tx,
        release_first: std::sync::Mutex::new(release_rx),
        active_operations: AtomicUsize::new(0),
        max_active_operations: AtomicUsize::new(0),
    });
    let wake = Arc::new(GlobalIndexWakeSlot::default());
    let coordinator =
        GlobalIndexCoordinator::with_provider(db.clone(), provider.clone(), wake.clone());
    let mut shutdown_guard = CoordinatorShutdownGuard {
        coordinator: coordinator.clone(),
        active: true,
    };

    coordinator.start().expect("start coordinator");
    started_rx
        .recv_timeout(std::time::Duration::from_secs(3))
        .expect("initial Start request enters provider");

    coordinator.start().expect("repeat Start while operation is active");
    coordinator.resume().expect("Resume while operation is active");
    coordinator
        .rebuild(Some(source.volume.id.clone()))
        .expect("first rebuild request while operation is active");
    coordinator
        .rebuild(Some(source.volume.id.clone()))
        .expect("duplicate rebuild request while operation is active");
    release_tx.send(()).expect("release in-flight Start request");

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while provider.operation_log().len() < 2 && std::time::Instant::now() < deadline {
        thread::yield_now();
    }
    wait_for_idle_wait(&wake, 0);

    assert_eq!(
        provider.operation_log(),
        vec!["start_initial_index", "rebuild"],
        "repeated lifecycle signals coalesce to one follow-up cycle for this source"
    );
    assert_eq!(provider.max_active_operations.load(Ordering::Acquire), 1);
    assert_eq!(
        db.get_global_volume(&source.volume.id)
            .unwrap()
            .unwrap()
            .index_status,
        INDEX_STATUS_READY
    );

    let mut evidence = BoundedDiagnosticEvidence::new();
    evidence.push(DiagnosticEvent {
        source_id: &source.volume.id,
        operation_id: "fixture-operation-lifecycle-1",
        request_id: "fixture-request-start-1",
        service_status: Some("indexing"),
        request_result: "accepted",
        error_category: "none",
        persisted_source_status: "indexing",
    });
    evidence.push(DiagnosticEvent {
        source_id: &source.volume.id,
        operation_id: "fixture-operation-lifecycle-2",
        request_id: "fixture-request-rebuild-1",
        service_status: Some("indexing"),
        request_result: "accepted_after_coalesced_wake",
        error_category: "none",
        persisted_source_status: INDEX_STATUS_READY,
    });
    evidence.emit();

    coordinator.shutdown().expect("shutdown lifecycle coordinator");
    shutdown_guard.active = false;
    drop(coordinator);
    drop(db);
    drop(path);
}

#[test]
fn watcher_bursts_reconcile_only_live_dirty_volumes_and_manual_wake_is_global() {
    let path = TestDatabasePath::new();
    let db = Database::open(&path.0).unwrap();
    let sources = ["drive-a", "drive-b", "drive-c", "drive-d"]
        .map(|id| diagnostic_source(id, INDEX_STATUS_READY, Some(1)));
    for source in &sources {
        db.upsert_global_volume(&source.volume).unwrap();
    }
    let (tx, rx) = sync_channel(16);
    let provider = Arc::new(MultiVolumeDiagnosticProvider::new(
        sources.into(),
        HashMap::from([(
            "drive-b".into(),
            std::collections::VecDeque::from([DiagnosticOutcome::ServiceBusy]),
        )]),
        Some(tx),
        None,
    ));
    let wake = Arc::new(GlobalIndexWakeSlot::default());
    let coordinator = GlobalIndexCoordinator::with_provider(db.clone(), provider.clone(), wake.clone());
    let _guard = CoordinatorShutdownGuard { coordinator: coordinator.clone(), active: true };
    let observe = |expected: &[&str]| {
        for &id in expected {
            assert_eq!(
                rx.recv_timeout(Duration::from_secs(3)).unwrap(),
                (id.to_owned(), "resume_incremental_sync")
            );
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while expected.iter().any(|id| db.global_index_operation_state(id).unwrap().unwrap().owner_id.is_some()) {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
    };
    coordinator.start().unwrap();
    observe(&["drive-a", "drive-b", "drive-c", "drive-d"]);
    wait_for_idle_wait(&wake, 0);
    assert_eq!(coordinator.status().unwrap().status, INDEX_STATUS_SERVICE_BUSY);
    for _ in 0..500 {
        wake.notify_source("drive-a");
    }
    observe(&["drive-a"]);
    assert_eq!(coordinator.status().unwrap().status, INDEX_STATUS_SERVICE_BUSY);
    assert_eq!(provider.discoveries.load(Ordering::Acquire), 1);
    assert_eq!(provider.operation_count("drive-d"), 1);
    let revision = |id| db.global_index_operation_state(id).unwrap().unwrap().revision;
    assert_eq!(revision("drive-a"), 2);
    assert_eq!(revision("drive-d"), 1);
    // A queued hint cannot re-enable a source disabled before delivery.
    wake.notify_source("drive-c");
    db.set_global_volume_enabled("drive-c", false).unwrap();
    wake.notify_source("drive-a");
    wake.notify_source("drive-b");
    observe(&["drive-a", "drive-b"]);
    assert_eq!(provider.operation_count("drive-c"), 1);
    assert_eq!(provider.discoveries.load(Ordering::Acquire), 1);
    assert_eq!(
        provider.audit_schedules.load(Ordering::Acquire), 1,
        "change notifications must not restart the global audit interval"
    );
    assert_ne!(coordinator.status().unwrap().status, INDEX_STATUS_SERVICE_BUSY);
    wake.notify_source("drive-a");
    wake.notify(GlobalIndexWakeReason::ExplicitCommand);
    observe(&["drive-a", "drive-b", "drive-d"]);
    assert_eq!(provider.discoveries.load(Ordering::Acquire), 2);
    assert_eq!(provider.operation_count("drive-c"), 1);
    assert_eq!(revision("drive-d"), 2);
    assert_eq!(revision("drive-a"), 4);
    assert_eq!(revision("drive-b"), 2);
    // Losing the in-memory dirty set at restart still reconciles every
    // authorized drive, even if the old watcher only signalled one.
    wake.notify_source("drive-a");
    coordinator.shutdown().unwrap();
    let after_restart = Arc::new(GlobalIndexWakeSlot::default());
    let resumed = GlobalIndexCoordinator::with_provider(db.clone(), provider.clone(), after_restart);
    let _resumed_guard = CoordinatorShutdownGuard { coordinator: resumed.clone(), active: true };
    resumed.start().unwrap();
    observe(&["drive-a", "drive-b", "drive-d"]);
    assert_eq!(provider.discoveries.load(Ordering::Acquire), 3);
    assert_eq!(revision("drive-d"), 3);
}

#[test]
fn mft_recovery_intent_is_coalesced_and_scoped_to_owned_retirement() {
    let path = TestDatabasePath::new();
    let db = Database::open(&path.0).unwrap();
    let source = diagnostic_source("recovery-scope", INDEX_STATUS_DISCOVERED, None);
    let id = &source.volume.id;
    db.upsert_global_volume(&source.volume).unwrap();
    let state = || db.global_index_operation_state(id).unwrap().unwrap();
    let mut sink = DatabaseIndexSink::new(db.clone(), None);
    let admit = |sink: &mut DatabaseIndexSink<'_>, kind| {
        sink.admit_source_operation(
            &source.volume,
            &uuid::Uuid::new_v4().to_string(),
            kind,
            SourceOperationRoute::Service,
        )
        .unwrap();
    };
    admit(&mut sink, SourceOperationKind::Initial);
    sink.mark_volume_entries_stale(id).unwrap();
    sink.checkpoint(id, Some("7"), Some("100")).unwrap();
    sink.finish_source_operation(id, INDEX_STATUS_READY, None, Some(1), Some(1), false)
        .unwrap();
    assert!(!state().rebuild_pending());
    admit(&mut sink, SourceOperationKind::Incremental);
    assert!(!state().rebuild_pending());
    // Whole-volume USN invalidation may be the final event before a
    // disconnect, with no RebuildRequired or Pause response.
    sink.mark_volume_entries_stale(id).unwrap();
    assert!(state().rebuild_pending());
    sink.mark_source_operation_unknown(id).unwrap();
    assert!(db.request_global_index_rebuild(id).unwrap());
    admit(&mut sink, SourceOperationKind::Rebuild);
    assert_eq!(state().rebuild_intent_revision, 1);
    db.set_global_volume_enabled(id, false).unwrap();
    assert!(sink.mark_volume_entries_stale(id).is_err());
    assert_eq!(state().rebuild_intent_revision, 1);
    assert!(!db.request_global_index_rebuild(id).unwrap());
}

#[test]
fn paused_empty_mft_source_with_only_normal_deletes_keeps_incremental_sync() {
    let path = TestDatabasePath::new();
    let db = Database::open(&path.0).unwrap();
    let root = TestDirectoryPath::new(path.0.with_extension("deletion"));
    let mut source = diagnostic_source("empty-mft", INDEX_STATUS_PAUSED, Some(1));
    source.volume.mount_path = root.0.to_string_lossy().into_owned();
    let id = source.volume.id.clone();
    db.upsert_global_volume(&source.volume).unwrap();
    let file = root.0.join("removed-file.txt");
    fs::write(&file, b"old data").unwrap();
    let mut entry = GlobalEntryInput::from_path(&id, &file, PROVIDER_WINDOWS_MFT_USN);
    crate::global_index::coverage::enrich_fixture_identity(&mut entry);
    db.upsert_global_entries_batch(std::slice::from_ref(&entry)).unwrap();
    assert!(db.mark_global_entry_stale(&entry.entry_id()).unwrap());
    assert_eq!(db.get_global_volume(&id).unwrap().unwrap().entry_count, 0);
    let provider = MultiVolumeDiagnosticProvider::new(vec![source], HashMap::new(), None, None);
    run_index_cycle(
        &provider,
        &db,
        &Arc::new(AtomicBool::new(false)),
        &GlobalIndexWakeSlot::default(),
    )
    .unwrap();
    assert_eq!(
        provider.operations.into_inner().unwrap(),
        [(id, "resume_incremental_sync")]
    );
}

#[test]
fn interrupted_mft_rebuild_recovers_before_incremental_sync() {
    for legacy in [false, true] {
        let path = TestDatabasePath::new();
        let root = TestDirectoryPath::new(path.0.with_extension("recovery"));
        let file = root.0.join("recoverable-file.txt");
        fs::write(&file, b"baseline fixture").unwrap();
        let mut source = diagnostic_source("recover-mft", INDEX_STATUS_REBUILD_REQUIRED, Some(1));
        source.volume.mount_path = root.0.to_string_lossy().into_owned();
        source.volume.journal_id = Some("7".into());
        source.volume.journal_cursor = Some("100".into());
        let id = source.volume.id.clone();
        let mut entry = GlobalEntryInput::from_path(&id, &file, PROVIDER_WINDOWS_MFT_USN);
        crate::global_index::coverage::enrich_fixture_identity(&mut entry);
        let entry_id = entry.entry_id();
        let db = Database::open(&path.0).unwrap();
        db.upsert_global_volume(&source.volume).unwrap();
        db.upsert_global_entries_batch(std::slice::from_ref(&entry)).unwrap();
        assert!(!db.get_global_entry(&entry_id).unwrap().unwrap().is_stale);
        let cancel = Arc::new(AtomicBool::new(false));
        let wake = GlobalIndexWakeSlot::default();
        let run = |db: &Database, outcome: DiagnosticOutcome| {
            let provider = MultiVolumeDiagnosticProvider::new(
                vec![source.clone()],
                HashMap::from([(id.clone(), std::collections::VecDeque::from([outcome]))]),
                None,
                None,
            );
            run_index_cycle(&provider, db, &cancel, &wake).unwrap();
            provider.operations.into_inner().unwrap()
        };
        if legacy {
            // Simulate a database left by a version with no durable automatic
            // rebuild intent, using the unowned retirement fixture path.
            db.mark_global_entries_stale_for_volume(&id).unwrap();
            db.update_global_volume_state(&id, INDEX_STATUS_PAUSED, None, None, None, None, None)
                .unwrap();
        } else {
            assert_eq!(
                run(&db, DiagnosticOutcome::PauseAfterRetirement),
                [(id.clone(), "rebuild")]
            );
        }
        let paused = db.get_global_volume(&id).unwrap().unwrap();
        assert_eq!(paused.index_status, INDEX_STATUS_PAUSED);
        assert_eq!(paused.entry_count, 0);
        assert_eq!(paused.journal_cursor.as_deref(), Some("100"));
        assert_eq!(paused.last_full_index_at, Some(1));
        assert!(db.get_global_entry(&entry_id).unwrap().unwrap().is_stale);
        assert_eq!(wake.snapshot().notifications, 0);
        drop(db);

        let db = Database::open(&path.0).unwrap();
        let pending = db.global_index_operation_state(&id).unwrap().unwrap();
        assert_eq!(pending.rebuild_pending(), !legacy);
        assert_eq!(
            run(&db, DiagnosticOutcome::CompleteBaseline(Box::new(entry))),
            [(id.clone(), "rebuild")]
        );
        let recovered = db.get_global_volume(&id).unwrap().unwrap();
        assert_eq!(recovered.index_status, INDEX_STATUS_READY);
        assert_eq!(recovered.journal_cursor.as_deref(), Some("200"));
        assert_eq!(recovered.entry_count, 1);
        assert!(!db.get_global_entry(&entry_id).unwrap().unwrap().is_stale);
        let complete = db.global_index_operation_state(&id).unwrap().unwrap();
        assert_eq!(complete.rebuild_intent_revision, 1);
        assert!(!complete.rebuild_pending());
        assert_eq!(
            run(&db, DiagnosticOutcome::Success),
            [(id.clone(), "resume_incremental_sync")]
        );
    }
}

#[test]
fn busy_source_remains_visible_while_a_different_volume_is_admitted() {
    let path = TestDatabasePath::new();
    let db = Database::open(&path.0).unwrap();
    let rejected = diagnostic_source("a-busy", INDEX_STATUS_READY, Some(1));
    let accepted = diagnostic_source("b-sync", INDEX_STATUS_READY, Some(1));
    db.upsert_global_volume(&rejected.volume).unwrap();
    db.upsert_global_volume(&accepted.volume).unwrap();
    let (started_tx, started_rx) = sync_channel(1);
    let (release_tx, release_rx) = sync_channel(1);
    let provider = MultiVolumeDiagnosticProvider::new(
        vec![rejected, accepted],
        HashMap::from([(
            "a-busy".into(),
            std::collections::VecDeque::from([DiagnosticOutcome::ServiceBusy]),
        )]),
        None,
        Some(OperationGate {
            source_id: "b-sync".into(),
            started: started_tx,
            release: Mutex::new(release_rx),
            used: AtomicBool::new(false),
        }),
    );
    let state = Mutex::new(CoordinatorState::default());
    thread::scope(|scope| {
        let cycle = scope.spawn(|| {
            run_index_cycle_with_topology(
                &provider,
                &db,
                &Arc::new(AtomicBool::new(false)),
                &GlobalIndexWakeSlot::default(),
                &mut None,
                &state,
                None,
            )
        });
        started_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(
            state.lock().unwrap().transient_busy_status,
            Some(TransientBusyStatus::Service)
        );
        release_tx.send(()).unwrap();
        cycle.join().unwrap().unwrap();
    });
    assert_eq!(provider.operation_count("a-busy"), 1);
    assert_eq!(
        state.lock().unwrap().transient_busy_status,
        Some(TransientBusyStatus::Service)
    );
}

#[test]
fn busy_source_waits_for_a_new_wake_before_an_explicit_retry() {
    let path = TestDatabasePath::new();
    let db = Database::open(&path.0).expect("open isolated retry database");
    let source = diagnostic_source("source-retry", INDEX_STATUS_READY, Some(1));
    db.upsert_global_volume(&source.volume)
        .expect("seed retry source");
    let (operation_tx, operation_rx) = std::sync::mpsc::sync_channel(2);
    let outcomes = std::collections::HashMap::from([(
        source.volume.id.clone(),
        std::collections::VecDeque::from([
            DiagnosticOutcome::ServiceBusy,
            DiagnosticOutcome::Success,
        ]),
    )]);
    let (started_tx, started_rx) = sync_channel(1);
    let (release_tx, release_rx) = sync_channel(1);
    let provider = Arc::new(MultiVolumeDiagnosticProvider::new(
        vec![source.clone()],
        outcomes,
        Some(operation_tx),
        Some(OperationGate {
            source_id: source.volume.id.clone(),
            started: started_tx,
            release: Mutex::new(release_rx),
            used: AtomicBool::new(false),
        }),
    ));
    let cancel = Arc::new(AtomicBool::new(false));
    let wake = Arc::new(GlobalIndexWakeSlot::default());
    let state = Arc::new(Mutex::new(CoordinatorState::default()));
    let worker = {
        let db = db.clone();
        let cancel = cancel.clone();
        let wake = wake.clone();
        let provider = provider.clone();
        let state = state.clone();
        thread::spawn(move || run_index_with_state(provider, db, cancel, wake, state))
    };

    assert_eq!(
        operation_rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .expect("initial busy attempt"),
        (source.volume.id.clone(), "resume_incremental_sync")
    );
    wait_for_idle_wait(&wake, 0);
    assert_eq!(provider.operation_count(&source.volume.id), 1);
    assert_eq!(wake.snapshot().notifications, 0);
    assert_eq!(
        state.lock().unwrap().transient_busy_status,
        Some(TransientBusyStatus::Service)
    );
    assert_eq!(
        db.get_global_volume(&source.volume.id)
            .unwrap()
            .unwrap()
            .index_status,
        INDEX_STATUS_READY
    );

    let prior_blocked_waits = wake.snapshot().blocked_waits;
    wake.notify(GlobalIndexWakeReason::ExplicitCommand);
    assert_eq!(
        operation_rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .expect("explicit wake triggers one retry"),
        (source.volume.id.clone(), "resume_incremental_sync")
    );
    started_rx
        .recv_timeout(Duration::from_secs(3))
        .expect("retry admitted and still running");
    assert_eq!(
        db.get_global_volume(&source.volume.id)
            .unwrap()
            .unwrap()
            .index_status,
        INDEX_STATUS_SYNCING
    );
    assert_eq!(
        state.lock().unwrap().transient_busy_status,
        None,
        "an admitted retry must not display the old rejection until the whole cycle finishes"
    );
    release_tx.send(()).expect("finish the admitted retry");
    wait_for_idle_wait(&wake, prior_blocked_waits);
    let recovered = db.get_global_volume(&source.volume.id).unwrap().unwrap();
    assert_eq!(recovered.index_status, INDEX_STATUS_READY);
    assert_eq!(provider.operation_count(&source.volume.id), 2);
    assert_eq!(state.lock().unwrap().transient_busy_status, None);

    cancel.store(true, Ordering::Release);
    wake.notify(GlobalIndexWakeReason::Shutdown);
    worker
        .join()
        .expect("join retry lifecycle worker")
        .expect("retry lifecycle exits cleanly");

    drop(db);
    drop(path);
}

#[test]
fn sqlite_busy_while_finishing_releases_the_local_owner_for_service_recovery() {
    let path = TestDatabasePath::new();
    let db = Database::open(&path.0).expect("open completion contention database");
    let source = diagnostic_source("source-finish-busy", INDEX_STATUS_READY, Some(1));
    db.upsert_global_volume(&source.volume)
        .expect("seed source health");
    db.set_test_busy_timeout_for_all_connections(5_000, std::time::Duration::from_millis(20))
        .expect("bound lock wait for this contention regression");

    let mut sink = DatabaseIndexSink::new(db.clone(), None);
    sink.admit_source_operation(
        &source.volume,
        "service-operation-with-contended-completion",
        SourceOperationKind::Incremental,
        SourceOperationRoute::Service,
    )
    .expect("persist service admission before provider effects");

    let blocker = rusqlite::Connection::open(&path.0).expect("open SQLite writer contender");
    blocker
        .execute_batch("BEGIN IMMEDIATE")
        .expect("hold the SQLite writer lock");
    let result = sink.finish_source_operation(
        &source.volume.id,
        INDEX_STATUS_READY,
        None,
        None,
        Some(2),
        false,
    );
    assert!(matches!(
        result,
        Err(GlobalIndexError::Database(DbError::Sqlite(
            rusqlite::Error::SqliteFailure(error, _)
        ))) if error.code == rusqlite::ErrorCode::DatabaseBusy
    ));
    drop(sink);
    blocker
        .execute_batch("ROLLBACK")
        .expect("release the SQLite writer lock");

    let before_retry = db
        .get_global_volume(&source.volume.id)
        .expect("read committed health after lock release")
        .expect("source remains present");
    assert_eq!(before_retry.index_status, INDEX_STATUS_SYNCING);
    assert_eq!(before_retry.last_error, None);

    let mut retry_sink = DatabaseIndexSink::new(db.clone(), None);
    retry_sink
        .admit_source_operation(
            &source.volume,
            "service-operation-after-contended-completion",
            SourceOperationKind::Incremental,
            SourceOperationRoute::Service,
        )
        .expect("a fresh admitted service operation reconciles the old owner");
    retry_sink
        .finish_source_operation(
            &source.volume.id,
            INDEX_STATUS_READY,
            None,
            None,
            Some(3),
            false,
        )
        .expect("successful follow-up completion commits source health");
    assert_eq!(
        db.get_global_volume(&source.volume.id)
            .expect("read completed source")
            .expect("source remains present")
            .index_status,
        INDEX_STATUS_READY
    );
}

#[test]
fn service_mft_keeps_verified_handle_metadata_in_bulk_and_memory_fallback() {
    for (route, kind, fallback) in [
        (
            SourceOperationRoute::Service,
            SourceOperationKind::Initial,
            false,
        ),
        (
            SourceOperationRoute::Service,
            SourceOperationKind::Rebuild,
            true,
        ),
        (
            SourceOperationRoute::Direct,
            SourceOperationKind::Rebuild,
            true,
        ),
    ] {
        let path = TestDatabasePath::new();
        let db = Database::open(&path.0).expect("open isolated MFT test database");
        let source_root = TestDirectoryPath::new(path.0.with_extension("source"));
        let mut volume = crate::global_index::tests::test_volume();
        volume.mount_path = source_root.0.to_string_lossy().into_owned();
        db.upsert_global_volume(&volume).unwrap();
        let operation_id = uuid::Uuid::new_v4().to_string();
        let mut sink = DatabaseIndexSink::new(db.clone(), None);
        sink.admit_source_operation(&volume, &operation_id, kind, route)
            .unwrap();
        sink.mark_volume_entries_stale(&volume.id).unwrap();
        // Exercise the filename-first path independently of OS defaults and
        // environment overrides, without a service, scanner or mounted volume.
        if !sink.defer_initial_mft_metadata(&volume.id) {
            db.filename_search
                .begin_transient_catalog(&volume.id, &operation_id);
            sink.deferred_initial_sources.insert(volume.id.clone());
        }
        let mut ids = Vec::new();
        for i in 0..2 {
            let file = source_root.0.join(format!("service-handle-{i}.txt"));
            fs::write(&file, b"replacement data").unwrap();
            let mut entry =
                GlobalEntryInput::from_path(&volume.id, &file, PROVIDER_WINDOWS_MFT_USN);
            crate::global_index::coverage::enrich_fixture_identity(&mut entry);
            // The path now describes data different from the verified handle.
            // Zero is also a valid size, never a signal to stat a path again.
            entry.size = i;
            entry.created_at_fs = Some(10 + i);
            entry.modified_at_fs = Some(20 + i);
            ids.push(entry.entry_id());
            assert_eq!(sink.write_batch(&[entry]).unwrap(), 1);
            if fallback && i == 0 {
                let owner = sink.owner(&volume.id).unwrap().clone();
                sink.fallback_initial_sources.insert(volume.id.clone());
                sink.persist_transient_catalog_fallback(&volume.id, &owner)
                    .unwrap();
            }
        }
        sink.checkpoint(&volume.id, Some("42"), Some("101"))
            .unwrap();
        if route == SourceOperationRoute::Service {
            assert_eq!(
                sink.write_timings[&volume.id].deferred_metadata,
                Duration::ZERO
            );
        }
        for (i, id) in ids.iter().enumerate() {
            let entry = db.get_global_entry(id).unwrap().expect("persisted MFT row");
            if route == SourceOperationRoute::Service {
                assert_eq!(entry.size, i as i64);
                assert_eq!(entry.modified_at_fs, Some(20 + i as i64));
            } else {
                assert_eq!(entry.size, b"replacement data".len() as i64);
            }
            assert_eq!(entry.created_at_fs, Some(10 + i as i64));
        }
        sink.finish_source_operation(
            &volume.id,
            INDEX_STATUS_READY,
            None,
            Some(40),
            Some(40),
            fallback,
        )
        .unwrap();
        assert_eq!(
            db.get_global_volume(&volume.id)
                .unwrap()
                .unwrap()
                .journal_cursor
                .as_deref(),
            Some("101")
        );
    }
}

#[test]
fn filename_first_initial_mft_is_searchable_before_sqlite_and_finishes_with_fts() {
    let path = TestDatabasePath::new();
    let db = Database::open(&path.0).expect("open filename-first qualification database");
    db.filename_search.set_enabled_for_test(true);
    let source_root = path.0.with_extension("source");
    std::fs::create_dir_all(&source_root).expect("create task-owned source directory");
    let fixture_path = source_root.join("filename-first-persistedmarker.txt");
    std::fs::write(&fixture_path, b"filename first catalog fixture")
        .expect("create source-owned filename fixture");

    let mut volume = crate::global_index::tests::test_volume();
    volume.platform = "linux".into();
    volume.mount_path = source_root.to_string_lossy().into_owned();
    db.upsert_global_volume(&volume)
        .expect("seed explicitly authorized test source");
    let mut sink = DatabaseIndexSink::new(db.clone(), None);
    sink.admit_source_operation(
        &volume,
        "filename-first-initial",
        SourceOperationKind::Initial,
        SourceOperationRoute::Direct,
    )
    .expect("claim initial source operation");
    sink.mark_volume_entries_stale(&volume.id)
        .expect("begin the initial filename catalog");
    // This test exercises the first-pass catalogue directly. The production
    // environment switch is deliberately default-off, so explicitly seed the
    // same transient state the opt-in branch installs instead of relying on a
    // process-global environment variable in parallel unit tests.
    let owner = sink
        .owners
        .get(&volume.id)
        .expect("admitted source owner")
        .clone();
    db.filename_search
        .begin_transient_catalog(&volume.id, &owner.operation_id);
    sink.deferred_initial_sources.insert(volume.id.clone());

    let mut entry = GlobalEntryInput {
        volume_id: volume.id.clone(),
        platform_file_id: "0000000000000011".into(),
        parent_platform_file_id: "0000000000000005".into(),
        name: "filename-first-persistedmarker.txt".into(),
        path: fixture_path.to_string_lossy().into_owned(),
        extension: "txt".into(),
        is_directory: false,
        size: 0,
        created_at_fs: Some(10),
        modified_at_fs: Some(20),
        file_attributes: 0,
        is_hidden: false,
        is_system: false,
        source_provider: PROVIDER_WINDOWS_MFT_USN.into(),
        last_seen_at: 30,
    };
    crate::global_index::coverage::enrich_fixture_identity(&mut entry);
    assert_eq!(
        sink.write_batch(std::slice::from_ref(&entry))
            .expect("stage native filename entry"),
        1
    );
    assert_eq!(
        db.conn()
            .expect("open read connection")
            .query_row("SELECT COUNT(*) FROM global_entries", [], |row| row
                .get::<_, i64>(0))
            .expect("count rows before persistence"),
        0,
        "the first-pass name must not wait for a committed SQLite rowid"
    );
    let early_search = db
        .search_global_entries("persistedmarker", 10, 0)
        .expect("search the transient filename catalog");
    assert_eq!(early_search.len(), 1);
    assert_eq!(early_search[0].path, fixture_path.to_string_lossy());
    let early_snapshot = db
        .search_global_entries_snapshot("persistedmarker", 10, 0)
        .expect("search a transient catalog snapshot");
    assert_eq!(early_snapshot.results.len(), 1);
    assert_eq!(early_snapshot.results[0].path, fixture_path.to_string_lossy());
    assert!(!early_snapshot.index_status.collection_complete);
    assert!(
        !db.global_index_status()
            .expect("read incomplete indexing status")
            .collection_complete
    );

    sink.checkpoint(&volume.id, Some("qa-journal"), Some("101"))
        .expect("persist the catalog and checkpoint after MFT enumeration");
    let persisted_size: i64 = db
        .conn()
        .expect("open database after persistence")
        .query_row(
            "SELECT size FROM global_entries WHERE id=?1 AND is_stale=0",
            [entry.entry_id()],
            |row| row.get(0),
        )
        .expect("read metadata-enriched persisted entry");
    assert_eq!(
        persisted_size,
        b"filename first catalog fixture".len() as i64
    );
    let fts_rows: i64 = db
        .conn()
        .expect("open FTS check connection")
        .query_row(
            "SELECT COUNT(*) FROM global_entries_fts WHERE global_entries_fts MATCH 'persistedmarker'",
            [],
            |row| row.get(0),
        )
        .expect("check FTS trigger output");
    assert_eq!(fts_rows, 1, "the regular FTS triggers remain active");

    sink.finish_source_operation(
        &volume.id,
        INDEX_STATUS_READY,
        None,
        Some(40),
        Some(40),
        true,
    )
    .expect("complete the initial index operation");
    let durable_search = db
        .search_global_entries("persistedmarker", 10, 0)
        .expect("search the durable FTS index after dropping the overlay");
    assert_eq!(durable_search.len(), 1);
    assert_eq!(durable_search[0].path, fixture_path.to_string_lossy());
    assert!(
        db.global_index_status()
            .expect("read complete indexing status")
            .collection_complete
    );

    std::fs::remove_dir_all(&source_root).expect("remove task-owned source fixtures");
}
