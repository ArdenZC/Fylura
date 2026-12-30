use super::access_test_support::{
    assert_no_stage_roots, context, isolated_scheduler, setup, setup_with_config,
    setup_with_scheduler_and_read_gate_config, source_fixture,
};
use super::*;
use crate::file_workspace::preview::{PreviewCancellation, PreviewOperationContext};
use crate::file_workspace::read_gate::ReadGateConfig;
use std::{
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

fn request(
    source: PreviewSourceRef,
    source_version: String,
    request_id: &str,
) -> NativePreviewAccessRequest {
    NativePreviewAccessRequest {
        session_id: "session-1".to_string(),
        request_id: request_id.to_string(),
        source,
        source_version,
        host: PreviewHostKind::ZenFloating,
    }
}

fn context_for(
    source_version: &str,
    request_id: &str,
    cancellation: PreviewCancellation,
    deadline: Instant,
) -> PreviewOperationContext {
    PreviewOperationContext::for_backend_content_read(
        "session-1",
        request_id,
        source_version,
        cancellation,
        deadline,
    )
}

struct CommitPause {
    entered: Mutex<mpsc::Receiver<()>>,
    release: mpsc::Sender<()>,
}

impl CommitPause {
    fn wait_for_entry(&self) {
        self.entered
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .expect("staging worker reached deterministic hook");
    }

    fn release(&self) {
        self.release
            .send(())
            .expect("staging worker release receiver");
    }
}

fn install_commit_pause(registry: &NativePreviewAccessRegistry) -> Arc<CommitPause> {
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    let pause = Arc::new(CommitPause {
        entered: Mutex::new(entered_rx),
        release: release_tx,
    });
    registry.set_before_commit_hook(Some(Arc::new(move || {
        entered_tx.send(()).expect("commit hook entry receiver");
        release_rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .expect("commit hook release");
    })));
    pause
}

fn install_first_chunk_pause(registry: &NativePreviewAccessRegistry) -> Arc<CommitPause> {
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    let pause = Arc::new(CommitPause {
        entered: Mutex::new(entered_rx),
        release: release_tx,
    });
    registry.set_after_first_copy_chunk_hook(Some(Arc::new(move || {
        entered_tx.send(()).expect("copy hook entry receiver");
        release_rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .expect("copy hook release");
    })));
    pause
}

fn install_native_claim_pause(registry: &NativePreviewAccessRegistry) -> Arc<CommitPause> {
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    let pause = Arc::new(CommitPause {
        entered: Mutex::new(entered_rx),
        release: release_tx,
    });
    registry.set_after_native_claim_hook(Some(Arc::new(move || {
        entered_tx
            .send(())
            .expect("native claim hook entry receiver");
        release_rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .expect("native claim hook release");
    })));
    pause
}

#[test]
fn native_acquisition_budget_is_strictly_shorter_than_read_gate_lease() {
    let default = NativePreviewAccessConfig::default();
    assert!(default
        .validate_against_read_gate_lease(Duration::from_secs(30))
        .is_ok());
    assert!(NativePreviewAccessConfig {
        max_acquisition_duration: Duration::from_secs(30),
        ..default
    }
    .validate_against_read_gate_lease(Duration::from_secs(30))
    .is_err());
    assert!(NativePreviewAccessConfig {
        max_acquisition_duration: Duration::from_secs(31),
        ..default
    }
    .validate_against_read_gate_lease(Duration::from_secs(30))
    .is_err());
}

#[test]
fn shorter_read_gate_lease_rejects_native_registry_before_root_creation() {
    let (fixture, gate, _source, _source_version, _resolver) = source_fixture(
        ReadGateConfig {
            lease_ttl: Duration::from_millis(10),
            ..ReadGateConfig::default()
        },
        b"short lease",
    );
    let root = fixture.root.join("staging");
    let result = NativePreviewAccessRegistry::new(
        root.clone(),
        gate,
        isolated_scheduler(),
        NativePreviewAccessConfig {
            max_acquisition_duration: Duration::from_millis(20),
            ..NativePreviewAccessConfig::default()
        },
    );
    assert!(matches!(
        result,
        Err(NativePreviewAccessError::InvalidRequest)
    ));
    assert!(
        !root.exists(),
        "invalid TTL must fail before staging root setup"
    );
}

#[test]
fn valid_native_budget_completes_before_short_read_gate_lease_expires() {
    let scheduler = isolated_scheduler();
    let (_fixture, _gate, registry, source, source_version, _resolver) =
        setup_with_scheduler_and_read_gate_config(
            b"valid lease lifetime",
            NativePreviewAccessConfig {
                max_acquisition_duration: Duration::from_millis(500),
                ..NativePreviewAccessConfig::default()
            },
            ReadGateConfig {
                lease_ttl: Duration::from_secs(1),
                ..ReadGateConfig::default()
            },
            scheduler,
        );
    let handle = registry
        .stage(
            request(source, source_version.clone(), "request-1"),
            &context(&source_version),
        )
        .expect("valid native budget must not be killed by the read lease TTL");
    assert!(!handle.token.is_empty());
    registry.revoke_session("session-1");
}

#[test]
fn staging_root_rejects_existing_file_without_mutating_it() {
    let fixture = super::access_test_support::Fixture::new();
    let root = fixture.root.join("staging-file");
    fs::write(&root, b"marker").unwrap();
    let (_fixture, gate, _source, _source_version, _resolver) =
        source_fixture(ReadGateConfig::default(), b"root safety");
    let result = NativePreviewAccessRegistry::new(
        root.clone(),
        gate,
        isolated_scheduler(),
        NativePreviewAccessConfig::default(),
    );
    assert!(matches!(result, Err(NativePreviewAccessError::Failed)));
    assert_eq!(fs::read(&root).unwrap(), b"marker");
}

#[cfg(unix)]
#[test]
fn staging_root_rejects_symlink_without_chmod_or_cleanup_of_target() {
    use std::os::unix::fs::{symlink, PermissionsExt};

    let fixture = super::access_test_support::Fixture::new();
    let target = fixture.root.join("target");
    let root = fixture.root.join("staging-link");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("marker"), b"must remain").unwrap();
    let mode_before = fs::metadata(&target).unwrap().permissions().mode();
    symlink(&target, &root).unwrap();
    let (_fixture, gate, _source, _source_version, _resolver) =
        source_fixture(ReadGateConfig::default(), b"root symlink safety");
    let result = NativePreviewAccessRegistry::new(
        root,
        gate,
        isolated_scheduler(),
        NativePreviewAccessConfig::default(),
    );
    assert!(matches!(result, Err(NativePreviewAccessError::Failed)));
    assert_eq!(fs::read(target.join("marker")).unwrap(), b"must remain");
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode(),
        mode_before
    );
}

#[cfg(windows)]
#[test]
fn windows_reparse_attribute_seam_is_fail_closed() {
    assert!(is_reparse_point_attributes(0x400));
    assert!(!is_reparse_point_attributes(0));
}

#[test]
fn revoke_session_removes_staged_source_and_token() {
    let (_fixture, _gate, registry, source, source_version, _resolver) = setup(b"bytes");
    let operation = context(&source_version);
    let handle = registry
        .stage(
            request(source, source_version.clone(), "request-1"),
            &operation,
        )
        .unwrap();
    registry.revoke_session("session-1");
    assert_eq!(registry.counts(), (0, 0, 0));
    assert_eq!(
        registry.resolve(&NativePreviewAccessResolveRequest {
            token: handle.token,
            session_id: "session-1".to_string(),
            request_id: "request-1".to_string(),
            source_version,
            host: PreviewHostKind::ZenFloating,
        }),
        Err(NativePreviewAccessError::InvalidOrStale)
    );
}

#[test]
fn native_bind_claim_keeps_staging_until_view_owner_releases_it() {
    let (_fixture, _gate, registry, source, source_version, _resolver) = setup(b"claimed");
    let operation = context(&source_version);
    let handle = registry
        .stage(
            request(source, source_version.clone(), "request-1"),
            &operation,
        )
        .unwrap();
    let resolve = NativePreviewAccessResolveRequest {
        token: handle.token,
        session_id: "session-1".to_string(),
        request_id: "request-1".to_string(),
        source_version,
        host: PreviewHostKind::ZenFloating,
    };
    let claim = registry.claim_for_native_bind(&resolve).unwrap();
    let staged_path = claim.staged_path().to_owned();
    registry.revoke_session("session-1");
    assert_eq!(
        registry.recheck_native_geometry(&resolve),
        Err(NativePreviewAccessError::InvalidOrStale)
    );
    assert!(
        staged_path.exists(),
        "revoke must not delete under a live claim"
    );
    assert_eq!(
        claim.validate(),
        Err(NativePreviewAccessError::InvalidOrStale)
    );
    drop(claim);
    assert!(!staged_path.exists());
    assert_eq!(registry.counts(), (0, 0, 0));
}

#[test]
fn native_geometry_requires_a_live_claim_and_exact_unexpired_publication() {
    let (_fixture, _gate, registry, source, source_version, _resolver) = setup(b"resize");
    let handle = registry
        .stage(
            request(source, source_version.clone(), "request-1"),
            &context(&source_version),
        )
        .unwrap();
    let resolve = NativePreviewAccessResolveRequest {
        token: handle.token,
        session_id: "session-1".to_string(),
        request_id: "request-1".to_string(),
        source_version,
        host: PreviewHostKind::ZenFloating,
    };
    let stale = Err(NativePreviewAccessError::InvalidOrStale);
    assert_eq!(registry.recheck_native_geometry(&resolve), stale);
    let claim = registry.claim_for_native_bind(&resolve).unwrap();
    registry.validate_native_bind(&resolve).unwrap();
    registry.recheck_native_geometry(&resolve).unwrap();

    let other = NativePreviewAccessResolveRequest {
        request_id: "request-2".to_string(),
        ..resolve.clone()
    };
    assert_eq!(registry.recheck_native_geometry(&other), stale);
    registry.force_expire_records_for_test();
    assert_eq!(registry.recheck_native_geometry(&resolve), stale);
    assert!(claim.staged_path().is_file());
    drop(claim);
    assert_eq!(registry.counts(), (0, 0, 0));
}

#[test]
fn exact_native_failure_revoke_does_not_remove_reused_request_record() {
    let (_fixture, _gate, registry, source, source_version, _resolver) = setup(b"reused request");
    let operation = context(&source_version);
    let first = registry
        .stage(
            request(source.clone(), source_version.clone(), "request-1"),
            &operation,
        )
        .unwrap();
    let second = registry
        .stage(
            request(source, source_version.clone(), "request-1"),
            &operation,
        )
        .unwrap();
    let first_resolve = NativePreviewAccessResolveRequest {
        token: first.token,
        session_id: "session-1".to_string(),
        request_id: "request-1".to_string(),
        source_version: source_version.clone(),
        host: PreviewHostKind::ZenFloating,
    };
    let second_resolve = NativePreviewAccessResolveRequest {
        token: second.token,
        ..first_resolve.clone()
    };

    registry.revoke_token_for_native_failure(&first_resolve);
    assert_eq!(
        registry.resolve(&first_resolve),
        Err(NativePreviewAccessError::InvalidOrStale)
    );
    assert!(registry.resolve(&second_resolve).is_ok());
    assert_eq!(registry.counts().0, 1);

    registry.revoke_token_for_native_failure(&second_resolve);
    assert_eq!(registry.counts(), (0, 0, 0));
}

#[test]
fn revoke_after_claim_before_bind_fails_final_validation_without_leaking() {
    let (_fixture, _gate, registry, source, source_version, _resolver) = setup(b"bind race");
    let operation = context(&source_version);
    let handle = registry
        .stage(
            request(source, source_version.clone(), "request-1"),
            &operation,
        )
        .unwrap();
    let resolve = NativePreviewAccessResolveRequest {
        token: handle.token,
        session_id: "session-1".to_string(),
        request_id: "request-1".to_string(),
        source_version,
        host: PreviewHostKind::ZenFloating,
    };
    let pause = install_native_claim_pause(&registry);
    let worker_registry = Arc::clone(&registry);
    let worker_resolve = resolve.clone();
    let worker = thread::spawn(move || worker_registry.claim_for_native_bind(&worker_resolve));
    pause.wait_for_entry();
    registry.revoke_request("session-1", "request-1", Some(&resolve.source_version));
    pause.release();
    let claim = worker.join().unwrap().unwrap();
    let staged_path = claim.staged_path().to_owned();
    assert_eq!(
        claim.validate(),
        Err(NativePreviewAccessError::InvalidOrStale)
    );
    drop(claim);
    assert!(!staged_path.exists());
    assert_eq!(registry.counts(), (0, 0, 0));
}

#[test]
fn cancelled_and_deadline_expired_requests_fail_before_publish() {
    let (_fixture, _gate, registry, source, source_version, _resolver) = setup(b"bytes");
    let cancellation = PreviewCancellation::default();
    cancellation.cancel();
    let cancelled = context_for(
        &source_version,
        "request-1",
        cancellation,
        Instant::now() + Duration::from_secs(2),
    );
    assert_eq!(
        registry.stage(
            request(source.clone(), source_version.clone(), "request-1"),
            &cancelled,
        ),
        Err(NativePreviewAccessError::Cancelled)
    );

    let expired = context_for(
        &source_version,
        "request-1",
        PreviewCancellation::default(),
        Instant::now() - Duration::from_secs(1),
    );
    assert_eq!(
        registry.stage(request(source, source_version, "request-1"), &expired),
        Err(NativePreviewAccessError::TimedOut)
    );
    assert_eq!(registry.counts(), (0, 0, 0));
    assert_no_stage_roots(&registry);
}

#[test]
fn default_acquisition_deadline_is_strictly_shorter_than_abandoned_cleanup_age() {
    let default = NativePreviewAccessConfig::default();
    assert!(default.max_acquisition_duration < ABANDONED_MIN_AGE);
    assert!(default.validate().is_ok());

    for config in [
        NativePreviewAccessConfig {
            max_acquisition_duration: ABANDONED_MIN_AGE,
            ..default
        },
        NativePreviewAccessConfig {
            max_acquisition_duration: Duration::from_secs(9 * 60),
            ttl: Duration::from_secs(60),
            ..default
        },
        NativePreviewAccessConfig {
            max_acquisition_duration: Duration::MAX,
            ttl: Duration::from_secs(1),
            ..default
        },
    ] {
        assert_eq!(
            config.validate(),
            Err(NativePreviewAccessError::InvalidRequest)
        );
    }
}

#[test]
fn acquisition_deadline_during_multi_chunk_copy_deletes_partial_staging() {
    let (_fixture, _gate, registry, source, source_version, _resolver) = setup_with_config(
        &vec![b'x'; 32 * 1024],
        NativePreviewAccessConfig {
            read_chunk_bytes: 1024,
            max_acquisition_duration: Duration::from_secs(20),
            ..NativePreviewAccessConfig::default()
        },
    );
    let pause = install_first_chunk_pause(&registry);
    let operation = context(&source_version);
    let worker_registry = Arc::clone(&registry);
    let worker_source = source.clone();
    let worker_version = source_version.clone();
    let worker = thread::spawn(move || {
        worker_registry.stage(
            request(worker_source, worker_version, "request-1"),
            &operation,
        )
    });
    pause.wait_for_entry();
    registry.force_timeout_for_test();
    pause.release();
    assert_eq!(
        worker.join().unwrap(),
        Err(NativePreviewAccessError::TimedOut)
    );
    assert_eq!(registry.counts(), (0, 0, 0));
    assert_no_stage_roots(&registry);
}

#[test]
fn acquisition_timeout_before_first_copy_hook_is_bounded_and_cleans_staging() {
    let (_fixture, _gate, registry, source, source_version, _resolver) = setup_with_config(
        b"timeout before copy hook",
        NativePreviewAccessConfig {
            max_acquisition_duration: Duration::from_secs(20),
            ..NativePreviewAccessConfig::default()
        },
    );
    registry.force_timeout_for_test();

    assert_eq!(
        registry.stage(
            request(source, source_version.clone(), "request-1"),
            &context(&source_version),
        ),
        Err(NativePreviewAccessError::TimedOut)
    );
    assert_eq!(registry.counts(), (0, 0, 0));
    assert_no_stage_roots(&registry);
}

#[test]
fn final_commit_rechecks_cancel_before_publishing_handle() {
    let (_fixture, _gate, registry, source, source_version, _resolver) = setup(b"commit race");
    let pause = install_commit_pause(&registry);
    let cancellation = PreviewCancellation::default();
    let operation = context_for(
        &source_version,
        "request-1",
        cancellation.clone(),
        Instant::now() + Duration::from_secs(2),
    );
    let worker_registry = Arc::clone(&registry);
    let worker_source = source.clone();
    let worker_version = source_version.clone();
    let worker = thread::spawn(move || {
        worker_registry.stage(
            request(worker_source, worker_version, "request-1"),
            &operation,
        )
    });
    pause.wait_for_entry();
    cancellation.cancel();
    registry.revoke_session("session-1");
    pause.release();
    assert_eq!(
        worker.join().unwrap(),
        Err(NativePreviewAccessError::Cancelled)
    );
    assert_eq!(registry.counts(), (0, 0, 0));
    assert_no_stage_roots(&registry);
}

#[test]
fn source_switch_revoke_wins_over_final_commit_publication() {
    let (_fixture, _gate, registry, source, source_version, _resolver) = setup(b"switch race");
    let pause = install_commit_pause(&registry);
    let operation = context(&source_version);
    let worker_registry = Arc::clone(&registry);
    let worker_source = source.clone();
    let worker_version = source_version.clone();
    let worker = thread::spawn(move || {
        worker_registry.stage(
            request(worker_source, worker_version, "request-1"),
            &operation,
        )
    });
    pause.wait_for_entry();
    registry.revoke_request("session-1", "request-1", Some(&source_version));
    pause.release();
    assert_eq!(
        worker.join().unwrap(),
        Err(NativePreviewAccessError::Cancelled)
    );
    assert_eq!(registry.counts(), (0, 0, 0));
    assert_no_stage_roots(&registry);
}

#[test]
fn dispose_during_final_commit_leaves_no_ready_record_or_file() {
    let (_fixture, _gate, registry, source, source_version, _resolver) = setup(b"dispose race");
    let pause = install_commit_pause(&registry);
    let operation = context(&source_version);
    let worker_registry = Arc::clone(&registry);
    let worker_source = source.clone();
    let worker_version = source_version.clone();
    let worker = thread::spawn(move || {
        worker_registry.stage(
            request(worker_source, worker_version, "request-1"),
            &operation,
        )
    });
    pause.wait_for_entry();
    registry.dispose();
    pause.release();
    assert_eq!(
        worker.join().unwrap(),
        Err(NativePreviewAccessError::Disposed)
    );
    assert_eq!(registry.counts(), (0, 0, 0));
    assert_no_stage_roots(&registry);
}

#[test]
fn ready_record_expiry_removes_staged_file() {
    let (_fixture, _gate, registry, source, source_version, _resolver) = setup_with_config(
        b"expiring",
        NativePreviewAccessConfig {
            max_acquisition_duration: Duration::from_secs(20),
            ..NativePreviewAccessConfig::default()
        },
    );
    let operation = context(&source_version);
    let handle = registry
        .stage(
            request(source, source_version.clone(), "request-1"),
            &operation,
        )
        .unwrap();
    let path = registry
        .resolve(&NativePreviewAccessResolveRequest {
            token: handle.token,
            session_id: "session-1".to_string(),
            request_id: "request-1".to_string(),
            source_version,
            host: PreviewHostKind::ZenFloating,
        })
        .unwrap();
    registry.force_expire_records_for_test();
    assert_eq!(registry.counts(), (0, 0, 0));
    assert!(!path.exists());
}

#[test]
fn per_file_and_total_capacity_limits_are_enforced() {
    let (_fixture, _gate, registry, source, source_version, _resolver) = setup_with_config(
        b"1234",
        NativePreviewAccessConfig {
            max_records: 2,
            max_file_bytes: 4,
            max_total_bytes: 8,
            read_chunk_bytes: 2,
            max_acquisition_duration: Duration::from_secs(20),
            ..NativePreviewAccessConfig::default()
        },
    );
    let operation = context(&source_version);
    let first = registry
        .stage(
            request(source.clone(), source_version.clone(), "request-1"),
            &operation,
        )
        .unwrap();
    let second = registry
        .stage(
            request(source.clone(), source_version.clone(), "request-1"),
            &operation,
        )
        .unwrap();
    assert_eq!(registry.counts(), (2, 0, 8));
    assert_eq!(
        registry.stage(request(source, source_version, "request-1"), &operation,),
        Err(NativePreviewAccessError::CapacityExceeded)
    );
    assert!(!first.token.is_empty());
    assert!(!second.token.is_empty());
    registry.revoke_session("session-1");
    assert_eq!(registry.counts(), (0, 0, 0));
}

#[test]
fn inflight_reservation_capacity_is_enforced_before_commit() {
    let (_fixture, _gate, registry, source, source_version, _resolver) = setup_with_config(
        b"inflight",
        NativePreviewAccessConfig {
            max_records: 1,
            max_acquisition_duration: Duration::from_secs(20),
            ..NativePreviewAccessConfig::default()
        },
    );
    let pause = install_first_chunk_pause(&registry);
    let operation = context(&source_version);
    let worker_registry = Arc::clone(&registry);
    let worker_source = source.clone();
    let worker_version = source_version.clone();
    let worker = thread::spawn(move || {
        worker_registry.stage(
            request(worker_source, worker_version, "request-1"),
            &operation,
        )
    });
    pause.wait_for_entry();
    assert_eq!(
        registry.stage(
            request(source, source_version.clone(), "request-1"),
            &context(&source_version),
        ),
        Err(NativePreviewAccessError::CapacityExceeded)
    );
    pause.release();
    assert!(worker.join().unwrap().is_ok());
    registry.revoke_session("session-1");
    assert_eq!(registry.counts(), (0, 0, 0));
}

#[test]
fn repeated_create_and_revoke_releases_registry_capacity() {
    let (_fixture, _gate, registry, source, source_version, _resolver) = setup(b"steady state");
    for _ in 0..32 {
        let operation = context(&source_version);
        registry
            .stage(
                request(source.clone(), source_version.clone(), "request-1"),
                &operation,
            )
            .unwrap();
        registry.revoke_session("session-1");
        assert_eq!(registry.counts(), (0, 0, 0));
    }
    assert_no_stage_roots(&registry);
}
