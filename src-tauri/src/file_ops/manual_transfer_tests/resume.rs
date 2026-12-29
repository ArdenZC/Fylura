use super::*;
use std::{cell::Cell, io::Write, time::Instant};

const MIB: u64 = 1024 * 1024;
const CHILD: &str = "FYLURA_RANGE_CHILD";

struct Meter {
    written: Cell<u64>,
    exit_after: u64,
}
impl OperationProgressEmitter for Meter {
    fn emit_progress(&self, p: OperationProgressPayload) {
        if p.phase.as_deref() == Some("copying") {
            if let Some(n) = p.processed_bytes {
                self.written.set(n);
                if n >= self.exit_after {
                    println!("copy-exit-at,{n}");
                    std::process::exit(73);
                }
            }
        }
    }
}

fn interrupted(f: &Fixture) {
    let nonce = f
        .root
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .strip_prefix("m1-r4-")
        .unwrap();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["s08_windows_checkpoint_crash", "--nocapture"])
        .env(CHILD, nonce)
        .status()
        .unwrap();
    assert_eq!(child.code(), Some(73));
    assert_eq!(reconcile_pending_operation_journal(&f.db).unwrap(), 1);
}
fn available(f: &Fixture) -> Option<OperationLogDto> {
    f.db.get_operation_logs(None)
        .unwrap()
        .into_iter()
        .find(|l| {
            l.status == "manual_review"
                && l.target_full_hash
                    .as_deref()
                    .is_some_and(|s| s.starts_with("copy-range-v1:"))
        })
}
fn execute(
    f: &Fixture,
    log: Option<&OperationLogDto>,
    meter: &Meter,
) -> Result<ExecuteMovesResult, String> {
    run_copy(f, log, meter, false, Arc::new(AtomicBool::new(false)))
}
fn run_copy(
    f: &Fixture,
    log: Option<&OperationLogDto>,
    meter: &impl OperationProgressEmitter,
    restart: bool,
    token: Arc<AtomicBool>,
) -> Result<ExecuteMovesResult, String> {
    let rt = runtime(f);
    let dest = f.root.join("target");
    let tickets = if let Some(log) = log {
        rt.capture_intent(CaptureIntent::Resume {
            log_id: log.id.clone(),
            destination: normalize_path(Path::new(&log.path_after).parent().unwrap()),
            restart,
        })?
    } else {
        rt.capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&f.source)],
        })?
    };
    let plan = preview(
        &rt,
        vec![tickets[0].id.clone()],
        &dest,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    let (request, sources) = rt.take_transfer_with_sources(TransferExecuteRequest {
        preview_id: plan.id,
        confirmed: true,
    })?;
    assert_eq!(sources.len(), usize::from(log.is_some()));
    let result = execute_moves_with_precondition(
        &f.db,
        request,
        token,
        meter,
        None,
        None,
        Some(log.map_or(OperationPrecondition::StreamCopy, |l| {
            OperationPrecondition::ContinueCopy(l, restart)
        })),
    );
    rt.dispose();
    result
}
fn sample(mib: u64) -> Fixture {
    let f = Fixture::unindexed();
    let mut writer = fs::File::create(&f.source).unwrap();
    let mut block = vec![0x24; MIB as usize];
    for i in 0..mib {
        block[..8].copy_from_slice(&i.to_le_bytes());
        writer.write_all(&block).unwrap();
    }
    writer.sync_all().unwrap();
    fs::create_dir(f.root.join("target")).unwrap();
    f
}
#[test]
fn s08_windows_checkpoint_crash() {
    if let Ok(nonce) = std::env::var(CHILD) {
        let id = uuid::Uuid::parse_str(&nonce).unwrap();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(".tmp-tests")
            .join(format!("m1-r4-{id}"));
        let f = Fixture {
            db: Database::open(root.join("fixture.sqlite3")).unwrap(),
            source: root.join("folder.txt/original.txt"),
            root,
            id: String::new(),
        };
        let log = available(&f);
        let run = execute(
            &f,
            log.as_ref(),
            &Meter {
                written: Cell::new(0),
                exit_after: 72 * MIB,
            },
        )
        .unwrap();
        panic!("did not reach checkpoint {:?}", run.logs);
    }
    qualify(80, 1);
}
fn qualify(mib: u64, stops: usize) {
    let f = sample(mib);
    for _ in 0..stops {
        interrupted(&f);
    }
    let log = available(&f).unwrap();
    let target = Path::new(&log.path_after);
    let proof: serde_json::Value = serde_json::from_str(
        log.target_full_hash
            .as_deref()
            .unwrap()
            .strip_prefix("copy-range-v1:")
            .unwrap(),
    )
    .unwrap();
    let offset = proof["offset"].as_u64().unwrap();
    let stage = target
        .parent()
        .unwrap()
        .join(proof["name"].as_str().unwrap());
    let interrupted_at = fs::metadata(&stage).unwrap().len();
    assert_eq!(offset, 64 * MIB * stops as u64);
    let meter = Meter {
        written: Cell::new(0),
        exit_after: u64::MAX,
    };
    #[cfg(feature = "native-qa")]
    crate::file_ops::reset_native_qa_copy_phase_timings();
    let started = Instant::now();
    let result = execute(&f, Some(&log), &meter).unwrap();
    #[cfg(feature = "native-qa")]
    println!(
        "resume-ns,{mib},{}",
        serde_json::to_string(&crate::file_ops::native_qa_copy_phase_timings()).unwrap()
    );
    let elapsed = started.elapsed().as_secs_f64();
    assert_eq!(result.logs[0].status, "success", "{:?}", result.logs);
    assert_eq!(meter.written.get(), mib * MIB - offset);
    assert!(available(&f).is_none());
    assert!(execute(&f, Some(&log), &meter).is_err());
    let hash = file_identity_fingerprint(target)
        .unwrap()
        .full_hash
        .unwrap();
    assert_eq!(Some(&hash), log.source_full_hash.as_ref());
    assert!(!stage.exists());
    assert_eq!(fs::read_dir(target.parent().unwrap()).unwrap().count(), 1);
    println!(
        "range-result,{mib},{stops},{interrupted_at},{offset},{},{elapsed:.4},{hash},0",
        meter.written.get()
    );
    let app_data = f.root.join("restore");
    fs::create_dir(&app_data).unwrap();
    let restored = restore_moves_with_persistence_with_app_data(
        &f.db,
        RestoreMovesRequest { logs: result.logs },
        Arc::new(AtomicBool::new(false)),
        &NoopOperationProgressEmitter,
        Some(app_data),
    )
    .unwrap();
    assert_eq!(restored.restored, 1);
    assert!(!target.exists() && f.source.is_file());
    f.finish();
}
#[test]
#[ignore = "Windows large-file process interruption and resume"]
fn s08_measure_copy_resume() {
    for size in [256, 1024, 1280, 4096] {
        qualify(size, 2);
    }
}

#[test]
#[ignore = "Windows checkpoint interval comparison"]
fn s08_stride_comparison() {
    use crate::fs_safety::copy_commit::checkpoint::QA_STRIDE;
    for size in [256, 1024, 4096] {
        for (round, strides) in [[0, 16, 64, 128], [128, 64, 16, 0], [64, 0, 128, 16]]
            .into_iter()
            .enumerate()
        {
            for stride in strides {
                let f = sample(size);
                #[cfg(feature = "native-qa")]
                crate::file_ops::reset_native_qa_copy_phase_timings();
                QA_STRIDE.set(if stride == 0 { u64::MAX } else { stride * MIB });
                let start = Instant::now();
                let result = execute(
                    &f,
                    None,
                    &Meter {
                        written: Cell::new(0),
                        exit_after: u64::MAX,
                    },
                )
                .unwrap();
                let elapsed = start.elapsed().as_secs_f64();
                assert_eq!(result.logs[0].status, "success");
                #[cfg(feature = "native-qa")]
                println!(
                    "stride-ns,{round},{size},{stride},{}",
                    serde_json::to_string(&crate::file_ops::native_qa_copy_phase_timings())
                        .unwrap()
                );
                println!("stride-result,{round},{size},{stride},{elapsed:.5}");
                f.finish();
            }
        }
    }
    QA_STRIDE.set(64 * MIB);
}

#[test]
fn s08_resume_rejects_changes_and_never_publishes_unverified_bytes() {
    for reason in [
        "source_replaced",
        "source_changed",
        "source_truncated",
        "stage_replaced",
        "stage_changed",
        "target_present",
        "parent_moved",
        "hardlink",
    ] {
        let f = sample(80);
        interrupted(&f);
        let log = available(&f).unwrap();
        let dest = f.root.join("target");
        let target = dest.join("original.txt");
        let stage = fs::read_dir(&dest).unwrap().next().unwrap().unwrap().path();
        let replace = |path: &Path| {
            let saved = f.root.join("saved");
            fs::rename(path, &saved).unwrap();
            fs::copy(saved, path).unwrap();
        };
        let modify = |path: &Path| {
            fs::OpenOptions::new()
                .write(true)
                .open(path)
                .unwrap()
                .write_all(b"changed")
                .unwrap()
        };
        match reason {
            "source_replaced" => replace(&f.source),
            "source_changed" => modify(&f.source),
            "source_truncated" => fs::write(&f.source, b"short").unwrap(),
            "stage_replaced" => replace(&stage),
            "stage_changed" => modify(&stage),
            "hardlink" => fs::hard_link(&stage, f.root.join("linked")).unwrap(),
            "target_present" => fs::write(&target, b"unrelated").unwrap(),
            "parent_moved" => {
                fs::rename(&dest, f.root.join("disconnected")).unwrap();
                fs::create_dir(&dest).unwrap();
            }
            _ => unreachable!(),
        }
        let meter = Meter {
            written: Cell::new(0),
            exit_after: u64::MAX,
        };
        if let Ok(attempt) = execute(&f, Some(&log), &meter) {
            assert_eq!(attempt.logs[0].status, "manual_review", "{reason}");
        }
        assert_eq!(meter.written.get(), 0);
        if reason == "target_present" {
            assert_eq!(fs::read(&target).unwrap(), b"unrelated");
        } else {
            assert!(!target.exists());
        }
        println!("range-refusal,{reason},0");
        if reason == "stage_changed" {
            let fresh = available(&f).unwrap();
            let result = run_copy(
                &f,
                Some(&fresh),
                &meter,
                true,
                Arc::new(AtomicBool::new(false)),
            )
            .unwrap();
            assert_eq!(result.logs[0].status, "success");
            assert_eq!(meter.written.get(), 80 * MIB);
            assert!(stage.exists());
            assert!(available(&f).is_none());
            assert_retained_after_restart(&f, &fresh);
        }
        f.finish();
    }
}

fn assert_retained_after_restart(f: &Fixture, original: &OperationLogDto) {
    let retained = f.db.get_operation_log_by_id(&original.id).unwrap().unwrap();
    assert_eq!(retained.status, "manual_review");
    assert_eq!(
        retained.error_message.as_deref(),
        Some("copy_checkpoint_retained_after_restart")
    );
    assert_eq!(
        retained
            .target_full_hash
            .as_deref()
            .unwrap()
            .strip_prefix("retained:"),
        original.target_full_hash.as_deref()
    );
}

#[test]
fn s08_restart_failure_preserves_checkpoint_and_rejects_stale_resume() {
    let f = sample(80);
    interrupted(&f);
    let log = available(&f).unwrap();
    let stage = fs::read_dir(f.root.join("target"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let original = file_identity_fingerprint(&stage).unwrap();
    let meter = Meter {
        written: Cell::new(0),
        exit_after: u64::MAX,
    };
    // If the transaction cannot bind the next attempt, the old proof must
    // still be resumable, not archived or consumed by the failed attempt.
    let mut missing_next = log.clone();
    missing_next.id.push_str("-missing");
    assert!(!f.db.claim_copy_range(&log, &missing_next, true).unwrap());
    assert_eq!(
        available(&f).unwrap().target_full_hash,
        log.target_full_hash
    );
    // Cancellation before creation of the new staging file must not lose
    // the old proof or allow another writer to resume it.
    let result = run_copy(
        &f,
        Some(&log),
        &meter,
        true,
        Arc::new(AtomicBool::new(true)),
    )
    .unwrap();
    assert_eq!(result.logs[0].status, "skipped");
    assert_eq!(meter.written.get(), 0);
    assert!(available(&f).is_none());
    assert!(execute(&f, Some(&log), &meter).is_err());
    assert!(!f.db.claim_copy_range(&log, &missing_next, false).unwrap());
    assert_eq!(reconcile_pending_operation_journal(&f.db).unwrap(), 0);
    f.db.prune_operation_logs(0).unwrap();
    assert_retained_after_restart(&f, &log);
    assert_eq!(file_identity_fingerprint(&stage).unwrap(), original);
    assert!(!Path::new(&log.path_after).exists());
    f.finish();
}

#[test]
fn s08_cancel_during_resume_preserves_checkpoint() {
    struct Stop(Arc<AtomicBool>, u64);
    impl OperationProgressEmitter for Stop {
        fn emit_progress(&self, p: OperationProgressPayload) {
            if p.phase.as_deref() == Some("copying")
                && p.processed_bytes.is_some_and(|n| n >= self.1)
            {
                self.0.store(true, std::sync::atomic::Ordering::Release);
            }
        }
    }
    let f = sample(96);
    for after in [72, 8] {
        let token = Arc::new(AtomicBool::new(false));
        let log = available(&f);
        let result = run_copy(
            &f,
            log.as_ref(),
            &Stop(token.clone(), after * MIB),
            false,
            token,
        )
        .unwrap();
        assert_eq!(result.logs[0].status, "manual_review");
        assert!(available(&f).is_some());
        assert!(!f.root.join("target/original.txt").exists());
    }
    let meter = Meter {
        written: Cell::new(0),
        exit_after: u64::MAX,
    };
    assert_eq!(
        execute(&f, available(&f).as_ref(), &meter).unwrap().logs[0].status,
        "success"
    );
    assert_eq!(meter.written.get(), 32 * MIB);
    f.finish();
}
