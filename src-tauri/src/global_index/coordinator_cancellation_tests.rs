// Exercise cancellation without an installed service or native enumeration.
struct InterruptibleProvider {
    source: GlobalSourceDescriptor,
    started: SyncSender<String>,
    released: Mutex<std::sync::mpsc::Receiver<()>>,
    targeted_pauses: Mutex<Vec<String>>,
    calls: AtomicUsize,
    shutdown_calls:AtomicUsize,
}

impl GlobalIndexProvider for InterruptibleProvider {
    fn discover_sources(&self) -> Result<Vec<GlobalSourceDescriptor>, GlobalIndexError> {
        Ok(vec![self.source.clone()])
    }

    fn has_external_source_operation_admission(&self) -> bool {
        true
    }

    fn start_initial_index(
        &self,
        source: &GlobalSourceDescriptor,
        sink: &mut dyn GlobalIndexSink,
        cancel: &AtomicBool,
    ) -> Result<(), GlobalIndexError> {
        let id = uuid::Uuid::new_v4().to_string();
        sink.admit_source_operation(
            &source.volume,
            &id,
            SourceOperationKind::Rebuild,
            SourceOperationRoute::Service,
        )?;
        if self.calls.fetch_add(1, Ordering::AcqRel) == 0 {
            self.started.send(id).unwrap();
            self.released
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            assert!(cancel.load(Ordering::Acquire));
            assert!(matches!(
                sink.checkpoint(&source.volume.id, Some("new"), Some("88")),
                Err(GlobalIndexError::Paused)
            ));
            return Err(GlobalIndexError::Paused);
        }
        assert!(!cancel.load(Ordering::Acquire));
        sink.checkpoint(&source.volume.id, Some("new"), Some("99"))
    }

    fn resume_incremental_sync(
        &self,
        _: &GlobalSourceDescriptor,
        _: &mut dyn GlobalIndexSink,
        _: &AtomicBool,
    ) -> Result<(), GlobalIndexError> {
        panic!("an interrupted rebuild must not use incremental sync");
    }

    fn pause(&self) -> Result<(), GlobalIndexError> {
        Ok(())
    }

    fn cancel_service_operation(&self, operation_id: &str) -> Result<(), GlobalIndexError> {
        self.targeted_pauses
            .lock()
            .unwrap()
            .push(operation_id.to_owned());
        Ok(())
    }

    fn status(&self) -> Result<String, GlobalIndexError> {
        Ok("test".into())
    }

    fn shutdown(&self) -> Result<(), GlobalIndexError> {
        self.shutdown_calls.fetch_add(1,Ordering::AcqRel);
        Ok(())
    }
}

struct InterruptedRebuild {
    coordinator: GlobalIndexCoordinator,
    provider: Arc<InterruptibleProvider>,
    operation_id: String,
    release: SyncSender<()>,
    _path: TestDatabasePath,
}

impl InterruptedRebuild {
    fn begin() -> Self {
        let path = TestDatabasePath::new();
        let db = Database::open(&path.0).unwrap();
        let mut source = diagnostic_source("interruptible", INDEX_STATUS_READY, Some(10));
        source.volume.journal_id = Some("old".into());
        source.volume.journal_cursor = Some("32".into());
        db.upsert_global_volume(&source.volume).unwrap();
        let (started, request) = sync_channel(1);
        let (release, released) = sync_channel(1);
        let provider = Arc::new(InterruptibleProvider {
            source,
            started,
            released: Mutex::new(released),
            targeted_pauses: Mutex::default(),
            calls: AtomicUsize::new(0),
            shutdown_calls:AtomicUsize::new(0),
        });
        let coordinator = GlobalIndexCoordinator::with_provider(
            db,
            provider.clone(),
            Arc::new(GlobalIndexWakeSlot::default()),
        );
        coordinator
            .rebuild(Some("interruptible".to_owned()))
            .unwrap();
        let operation_id = request.recv_timeout(Duration::from_secs(5)).unwrap();
        Self {
            coordinator,
            provider,
            operation_id,
            release,
            _path: path,
        }
    }

    fn assert_pending(&self) {
        let db = &self.coordinator.db;
        assert!(db
            .global_index_operation_state("interruptible")
            .unwrap()
            .unwrap()
            .rebuild_pending());
        let volume = db.get_global_volume("interruptible").unwrap().unwrap();
        assert_eq!(volume.journal_cursor.as_deref(), Some("32"));
        assert_eq!(volume.last_full_index_at, Some(10));
    }
}

#[test]
fn source_disable_targets_only_the_current_volume_and_reenable_gets_fresh_cancellation() {
    let fixture = InterruptedRebuild::begin();
    let coordinator = &fixture.coordinator;
    let other = diagnostic_source("other", INDEX_STATUS_READY, Some(1));
    coordinator.db.upsert_global_volume(&other.volume).unwrap();
    coordinator.set_source_enabled("other", false).unwrap();
    assert!(fixture.provider.targeted_pauses.lock().unwrap().is_empty());
    assert!(!coordinator
        .state
        .lock()
        .unwrap()
        .active_source
        .as_ref()
        .unwrap()
        .1
        .is_cancelled());
    coordinator
        .set_source_enabled("interruptible", false)
        .unwrap();
    assert_eq!(
        fixture.provider.targeted_pauses.lock().unwrap().as_slice(),
        std::slice::from_ref(&fixture.operation_id)
    );
    assert!(!coordinator.cancel.load(Ordering::Acquire));
    fixture.release.send(()).unwrap();
    wait_for_idle_wait(&coordinator.wake, 0);
    fixture.assert_pending();
    let waits = coordinator.wake.snapshot().blocked_waits;
    coordinator
        .set_source_enabled("interruptible", true)
        .unwrap();
    wait_for_idle_wait(&coordinator.wake, waits);
    let volume = coordinator
        .db
        .get_global_volume("interruptible")
        .unwrap()
        .unwrap();
    assert_eq!(volume.index_status, INDEX_STATUS_READY);
    assert_eq!(volume.journal_cursor.as_deref(), Some("99"));
    assert_eq!(fixture.provider.calls.load(Ordering::Acquire), 2);
    coordinator.shutdown().unwrap();
}

#[test]
fn shutdown_timeout_never_releases_a_live_owner_or_loses_rebuild_intent() {
    let fixture = InterruptedRebuild::begin();
    let coordinator = &fixture.coordinator;
    let start = Instant::now();
    let result = coordinator.shutdown_with_timeout(Duration::from_millis(30));
    assert!(matches!(result, Err(GlobalIndexError::Provider(_))));
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!(matches!(
        coordinator.resume(),
        Err(GlobalIndexError::Paused)
    ));
    fixture.assert_pending();
    let state = coordinator
        .db
        .global_index_operation_state("interruptible")
        .unwrap()
        .unwrap();
    assert_eq!(state.owner_id.as_ref(), Some(&fixture.operation_id));
    assert!(coordinator
        .db
        .claim_global_index_operation(
            &fixture.provider.source.volume,
            "racing-owner",
            SourceOperationKind::Rebuild,
            SourceOperationRoute::Service,
        )
        .unwrap()
        .is_none());
    for _ in 0..3{assert!(coordinator.shutdown_with_timeout(Duration::ZERO).is_err());}
    fixture.release.send(()).unwrap();
    coordinator
        .shutdown_with_timeout(Duration::from_secs(5))
        .unwrap();
    coordinator.shutdown().unwrap();
    assert_eq!(fixture.provider.shutdown_calls.load(Ordering::Acquire),1);
    fixture.assert_pending();
    assert!(matches!(
        coordinator.resume(),
        Err(GlobalIndexError::Paused)
    ));
    assert!(coordinator
        .db
        .global_index_operation_state("interruptible")
        .unwrap()
        .unwrap()
        .owner_id
        .is_none());
}

#[test]
fn cancellation_stops_deferred_stat_and_wakes_the_writer_handoff() {
    let cancellation = Arc::new(SourceCancellation::default());
    let (entered, ready) = sync_channel(1);
    let (finished, completed) = sync_channel(1);
    let other = cancellation.clone();
    let waiter = thread::spawn(move || {
        entered.send(()).unwrap();
        other.wait_for_handoff(Duration::from_secs(10));
        finished.send(()).unwrap();
    });
    ready.recv_timeout(Duration::from_secs(2)).unwrap();
    cancellation.cancel();
    completed.recv_timeout(Duration::from_secs(2)).unwrap();
    waiter.join().unwrap();
    let mut entry = GlobalEntryInput::from_path(
        "cancelled",
        Path::new(env!("CARGO_MANIFEST_DIR")),
        PROVIDER_WINDOWS_MFT_USN,
    );
    entry.size = -1;
    entry.is_directory = false;
    assert!(matches!(
        enrich_initial_mft_metadata(std::slice::from_mut(&mut entry), &cancellation),
        Err(GlobalIndexError::Paused)
    ));
    assert_eq!(entry.size, -1);
}

#[cfg(windows)]
#[test]
fn offline_service_recovery_requires_an_inactive_owner_and_a_fresh_matching_snapshot() {
    let path = TestDatabasePath::new();
    let db = Database::open(&path.0).unwrap();
    let source = diagnostic_source("offline", INDEX_STATUS_READY, Some(10)).volume;
    db.upsert_global_volume(&source).unwrap();
    let original = uuid::Uuid::new_v4().to_string();
    let replacement = uuid::Uuid::new_v4().to_string();
    let owner = db
        .claim_global_index_operation(
            &source,
            &original,
            SourceOperationKind::Rebuild,
            SourceOperationRoute::Service,
        )
        .unwrap()
        .unwrap();
    let claim = |probe: &dyn Fn(i64) -> bool| {
        db.claim_global_index_direct_after_not_sent(
            &source,
            &replacement,
            SourceOperationKind::Rebuild,
            probe,
        )
        .unwrap()
    };
    assert!(claim(&|_| panic!("a live owner must block before SCM lookup")).is_none());
    db.forget_local_global_index_operation(&owner);
    assert!(claim(&|_| false).is_none());
    assert!(db
        .claim_global_index_direct_after_not_sent(
            &source,
            &original,
            SourceOperationKind::Rebuild,
            |_| true,
        )
        .unwrap()
        .is_none());
    assert!(claim(&|pid| {
        assert_eq!(pid, i64::from(std::process::id()));
        // The probe runs outside the writer lock. A concurrent transition
        // invalidates the original snapshot even when SCM reports stopped.
        assert!(db.mark_global_index_operation_unknown(&owner).unwrap());
        true
    })
    .is_none());
    assert!(claim(&|_| false).is_none());
    let successor =
        claim(&|_| true).expect("a later unsent request may reconcile a stopped service");
    assert!(successor.revision > owner.revision);
    assert!(db
        .global_index_operation_state(&source.id)
        .unwrap()
        .unwrap()
        .rebuild_pending());
    assert!(!db
        .update_global_volume_checkpoint_owned(&owner, Some("obsolete"), Some("999"))
        .unwrap());
    assert!(db
        .finish_global_index_operation(&successor, INDEX_STATUS_PAUSED, None, None, None, false)
        .unwrap());
    assert!(db
        .global_index_operation_state(&source.id)
        .unwrap()
        .unwrap()
        .rebuild_pending());
}

#[test]
fn cancelled_catalog_commit_keeps_the_durable_prefix_and_recovery_cursor() {
    let path = TestDatabasePath::new();
    let db = Database::open(&path.0).unwrap();
    let root = TestDirectoryPath::new(path.0.with_extension("source"));
    let mut volume = crate::global_index::tests::test_volume();
    volume.mount_path = root.0.to_string_lossy().into_owned();
    db.upsert_global_volume(&volume).unwrap();
    let mut sink = DatabaseIndexSink::new(db.clone(), None);
    let operation_id = uuid::Uuid::new_v4().to_string();
    sink.admit_source_operation(
        &volume,
        &operation_id,
        SourceOperationKind::Rebuild,
        SourceOperationRoute::Service,
    )
    .unwrap();
    sink.mark_volume_entries_stale(&volume.id).unwrap();
    if !sink.defer_initial_mft_metadata(&volume.id) {
        db.filename_search
            .begin_transient_catalog(&volume.id, &operation_id);
        sink.deferred_initial_sources.insert(volume.id.clone());
    }
    for n in 0..3 {
        let file = root.0.join(format!("marker-{n}.txt"));
        fs::write(&file, b"cancel at first commit").unwrap();
        let mut entry = GlobalEntryInput::from_path(&volume.id, &file, PROVIDER_WINDOWS_MFT_USN);
        crate::global_index::coverage::enrich_fixture_identity(&mut entry);
        sink.write_batch(&[entry]).unwrap();
    }
    let (entry_count, revision) = db
        .filename_search
        .complete_transient_catalog(&volume.id, &operation_id)
        .unwrap();
    let result = db
        .upsert_transient_mft_catalog_bulk_owned_with_commit_observer(
            TransientMftCatalogWriteRequest {
                volume_id: &volume.id,
                operation_id: &operation_id,
                entry_count,
                batch_size: 1,
                staged_policy_revision: revision.unwrap(),
                owner: sink.owner(&volume.id).unwrap(),
                cancellation: &sink.cancellation,
            },
            &mut |batch, count| {
                assert_eq!((batch, count), (1, 1));
                sink.cancellation.cancel();
                Ok(())
            },
        )
        .map_err(DatabaseIndexSink::map_owned_write_error);
    assert!(matches!(result, Err(GlobalIndexError::Paused)));
    sink.finish_source_operation(&volume.id, INDEX_STATUS_PAUSED, None, None, None, false)
        .unwrap();
    let status = db.get_global_volume(&volume.id).unwrap().unwrap();
    assert_eq!(status.index_status, INDEX_STATUS_PAUSED);
    assert!(status.last_full_index_at.is_none());
    assert!(status.journal_cursor.is_none());
    assert!(db
        .global_index_operation_state(&volume.id)
        .unwrap()
        .unwrap()
        .rebuild_pending());
    let persisted: (i64, bool, i64) = db.conn().unwrap().query_row(
        "SELECT (SELECT count(*) FROM global_entries WHERE volume_id=?1), fts_bulk_build, fts_bulk_cursor FROM global_volumes WHERE id=?1",
        [&volume.id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    ).unwrap();
    assert_eq!(persisted.0, 1);
    assert!(persisted.1 && persisted.2 > 0);
}
