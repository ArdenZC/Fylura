use super::*;
#[test]
#[ignore = "Windows streaming Transfer pacing and journal timing"]
fn s08_measure_streaming_copy() {
    use crate::file_ops::transfer_control::{control, Admission, ControlRequest};
    use std::time::Instant;
    for (scenario, count, bytes, limit) in [
        ("unlimited", 1, 8388608, 0),
        ("limited", 1, 8388608, 4),
        ("small", 16, 65536, 1),
        ("adjusted", 1, 8388608, 1),
        ("slower", 1, 8388608, 8),
        ("multiple_chunks", 1, 25165824, 12),
    ] {
        let f = Fixture::new();
        let runtime = runtime(&f);
        let source = f.root.join("source-fixture");
        let target = f.root.join("scheduled");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&target).unwrap();
        let paths = (0..count)
            .map(|i| {
                let path = source.join(format!("task-{i}.bin"));
                fs::write(&path, vec![i as u8 + 1; bytes]).unwrap();
                normalize_path(&path)
            })
            .collect();
        let tickets = runtime
            .capture_transfer(CaptureRequest {
                refs: vec![],
                selection: None,
                release_ids: vec![],
                external_paths: paths,
            })
            .unwrap();
        let plan = preview(
            &runtime,
            tickets.iter().map(|t| t.id.clone()).collect(),
            &target,
            TransferAction::Copy,
            vec![],
            vec![],
        );
        let id = plan.id.clone();
        let admission =
            Admission::register(&id, false, "test".into(), "test".into(), count).unwrap();
        let token = OperationCancellationToken::default();
        admission.acquire(&token).unwrap();
        let request = runtime
            .take_transfer(TransferExecuteRequest {
                preview_id: plan.id,
                confirmed: true,
            })
            .unwrap();
        let set = |mib| {
            control(ControlRequest {
                preview_id: id.clone(),
                limit_mib: Some(mib),
                pause: None,
                priority: None,
                cancel: None,
            })
            .unwrap()
        };
        set(limit);
        let started = Instant::now();
        let result = std::thread::scope(|scope| {
            if matches!(scenario, "adjusted" | "slower") {
                scope.spawn(|| {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    set(if scenario == "slower" { 2 } else { 8 });
                });
            }
            execute_moves_with_persistence_with_progress(
                &f.db,
                request,
                admission.cancel.clone(),
                &NoopOperationProgressEmitter,
            )
            .unwrap()
        });
        let elapsed = started.elapsed().as_secs_f64();
        assert_eq!(result.logs.len(), count);
        assert!(result
            .logs
            .iter()
            .all(|l| l.status == "success" && l.can_restore));
        println!(
            "s08-metric,{scenario},{count},{bytes},{limit},{elapsed:.4},{:.4}",
            (bytes * count) as f64 / 1048576. / elapsed
        );
        match scenario {
            "limited" | "multiple_chunks" => assert!(elapsed >= 1.99),
            "adjusted" => assert!(elapsed >= 1.40),
            "slower" => assert!(elapsed >= 2.20),
            "small" => assert!(elapsed >= 0.99),
            _ => {}
        }
        runtime.dispose();
        drop(runtime);
        f.finish();
    }
}

#[cfg(windows)]
#[test]
fn s08_copy_boundary_survives_process_exit() {
    const ENV: &str = "FYLURA_COPY_EXIT_FIXTURE";
    if let Ok(nonce) = std::env::var(ENV) {
        let nonce = uuid::Uuid::parse_str(&nonce).unwrap();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(".tmp-tests")
            .join(format!("m1-r4-{nonce}"));
        let f = Fixture {
            db: Database::open(root.join("fixture.sqlite3")).unwrap(),
            id: String::new(),
            source: root.join("folder.txt/original.txt"),
            root,
        };
        let rt = runtime(&f);
        let tickets = rt
            .capture_transfer(CaptureRequest {
                refs: vec![],
                selection: None,
                release_ids: vec![],
                external_paths: vec![
                    normalize_path(&f.source),
                    normalize_path(&f.root.join("second.txt")),
                ],
            })
            .unwrap();
        let plan = preview(
            &rt,
            tickets.iter().map(|t| t.id.clone()).collect(),
            &f.root.join("target"),
            TransferAction::Copy,
            vec![],
            vec![],
        );
        let request = rt
            .take_transfer(TransferExecuteRequest {
                preview_id: plan.id,
                confirmed: true,
            })
            .unwrap();
        struct Stop(bool);
        impl OperationProgressEmitter for Stop {
            fn emit_progress(&self, event: OperationProgressPayload) {
                if self.0
                    && event.phase.as_deref() == Some("copying")
                    && event.processed_bytes.is_some_and(|n| n > 0)
                {
                    std::process::exit(73);
                }
                if event.phase.as_deref() == Some("completed") {
                    std::process::exit(73);
                }
            }
        }
        execute_moves_with_persistence_with_progress(
            &f.db,
            request,
            Arc::new(AtomicBool::new(false)),
            &Stop(std::env::var_os("FYLURA_TEST_EXIT_MID_COPY").is_some()),
        )
        .unwrap();
        panic!("child never reached completed boundary");
    }
    for variant in [
        "intact",
        "replace",
        "modify",
        "remove_source",
        "disconnect",
        "tamper_staging",
    ] {
        let f = Fixture::unindexed();
        fs::create_dir(f.root.join("target")).unwrap();
        fs::write(f.root.join("second.txt"), b"second fixture").unwrap();
        let nonce = f
            .root
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .strip_prefix("m1-r4-")
            .unwrap();
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        let mid_copy = variant == "tamper_staging";
        if mid_copy {
            fs::write(&f.source, vec![3u8; 16 * 1024 * 1024]).unwrap();
            command.env("FYLURA_TEST_EXIT_MID_COPY", "1");
        }
        let child = command
            .arg("s08_copy_boundary_survives_process_exit")
            .env(ENV, nonce)
            .status()
            .unwrap();
        assert_eq!(child.code(), Some(73));
        let db = Database::open(f.root.join("fixture.sqlite3")).unwrap();
        let pending = db.get_pending_operation_logs().unwrap();
        assert_eq!(pending.len(), 2);
        let first = pending
            .iter()
            .find(|l| l.operation_phase == if mid_copy { "copying" } else { "completed" })
            .unwrap();
        let second = pending
            .iter()
            .find(|l| l.operation_phase == "prepared")
            .unwrap();
        let target = Path::new(&first.path_after);
        assert!(!Path::new(&second.path_after).exists());
        let mut partial = None;
        match variant {
            "tamper_staging" => {
                assert!(!target.exists());
                let staged = fs::read_dir(f.root.join("target"))
                    .unwrap()
                    .next()
                    .unwrap()
                    .unwrap()
                    .path();
                let size = fs::metadata(&staged).unwrap().len();
                assert!(size > 0 && size < fs::metadata(&first.path_before).unwrap().len());
                fs::write(&staged, b"tampered").unwrap();
                partial = Some(staged);
            }
            "replace" => {
                let tmp = f.root.join("keep");
                fs::rename(target, &tmp).unwrap();
                fs::copy(tmp, target).unwrap();
            }
            "modify" => fs::write(&first.path_before, b"changed").unwrap(),
            "remove_source" => fs::remove_file(&first.path_before).unwrap(),
            "disconnect" => fs::rename(f.root.join("target"), f.root.join("absent")).unwrap(),
            _ => {}
        }
        assert_eq!(reconcile_pending_operation_journal(&db).unwrap(), 2);
        assert_eq!(reconcile_pending_operation_journal(&db).unwrap(), 0);
        if let Some(staged) = partial {
            assert_eq!(fs::read(staged).unwrap(), b"tampered");
            assert!(!target.exists());
        }
        let logs = db.get_operation_logs(None).unwrap();
        let completed = logs.iter().find(|l| l.id == first.id).unwrap();
        let untouched = logs.iter().find(|l| l.id == second.id).unwrap();
        assert_eq!(untouched.status, "failed");
        assert!(!Path::new(&untouched.path_after).exists());
        println!(
            "s08-recovery,{variant},{},{},{}",
            completed.status, completed.can_restore, untouched.status
        );
        if variant == "intact" {
            assert_eq!(completed.status, "success", "{completed:?}");
            assert!(completed.can_restore);
            let data = f.root.join("app-data");
            fs::create_dir(&data).unwrap();
            let restored = restore_moves_with_persistence_with_app_data(
                &db,
                RestoreMovesRequest {
                    logs: vec![completed.clone()],
                },
                Arc::new(AtomicBool::new(false)),
                &NoopOperationProgressEmitter,
                Some(data),
            )
            .unwrap();
            assert_eq!(restored.restored, 1, "{:?}", restored.logs);
            assert!(Path::new(&first.path_before).exists());
            assert!(!target.exists());
        } else {
            assert_eq!(completed.status, "manual_review");
            assert!(!completed.can_restore);
        }
        drop(db);
        f.finish();
    }
}

#[cfg(windows)]
#[test]
fn s08_never_grants_undo_to_a_replacement_between_items() {
    struct Swap(PathBuf);
    impl OperationProgressEmitter for Swap {
        fn emit_progress(&self, event: OperationProgressPayload) {
            if event.processed == event.total && event.phase.is_none() {
                let original = self.0.with_extension("saved");
                fs::rename(&self.0, &original).unwrap();
                fs::copy(original, &self.0).unwrap();
            }
        }
    }
    let f = Fixture::new();
    let rt = runtime(&f);
    let tickets = capture(&rt, &f);
    let dest = f.root.join("destination");
    fs::create_dir(&dest).unwrap();
    let plan = preview(
        &rt,
        vec![tickets[0].id.clone()],
        &dest,
        TransferAction::Copy,
        vec![],
        vec![],
    );
    let request = rt
        .take_transfer(TransferExecuteRequest {
            preview_id: plan.id,
            confirmed: true,
        })
        .unwrap();
    let target = dest.join("original.txt");
    let result = execute_moves_with_persistence_with_progress(
        &f.db,
        request,
        Arc::new(AtomicBool::new(false)),
        &Swap(target.clone()),
    )
    .unwrap();
    assert_eq!(result.logs[0].status, "manual_review");
    assert!(!result.logs[0].can_restore);
    assert_eq!(fs::read(target).unwrap(), b"owned fixture");
    rt.dispose();
    drop(rt);
    f.finish();
}

#[test]
#[ignore = "Real elapsed 125 second admission boundary; run alone"]
fn s08_wait_past_120_seconds_and_revalidate_before_execution() {
    use crate::file_ops::transfer_control::{list, Admission};
    use std::time::{Duration, Instant};
    let f = Fixture::new();
    let runtime = runtime(&f);
    let target = f.root.join("after-wait");
    fs::create_dir(&target).unwrap();
    let changed = f.root.join("changed.txt");
    fs::write(&changed, b"before").unwrap();
    let captured = runtime
        .capture_transfer(CaptureRequest {
            refs: vec![],
            selection: None,
            release_ids: vec![],
            external_paths: vec![normalize_path(&f.source), normalize_path(&changed)],
        })
        .unwrap();
    let token = OperationCancellationToken::default();
    let blocker = Admission::register("blocker", false, String::new(), String::new(), 1).unwrap();
    blocker.acquire(&token).unwrap();
    let mut jobs = vec![];
    for ticket in captured {
        let plan = preview(
            &runtime,
            vec![ticket.id],
            &target,
            TransferAction::Copy,
            vec![],
            vec![],
        );
        let admission =
            Admission::register(&plan.id, false, ticket.path, normalize_path(&target), 1).unwrap();
        jobs.push((
            admission,
            TransferExecuteRequest {
                preview_id: plan.id,
                confirmed: true,
            },
            ticket.name,
        ));
    }
    assert_eq!(list().len(), 3);
    fs::rename(&changed, f.root.join("previous.txt")).unwrap();
    fs::write(&changed, b"before").unwrap();
    let start = Instant::now();
    let holder = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(125));
        drop(blocker);
    });
    for (admission, request, name) in jobs {
        admission.acquire(&token).unwrap();
        let waited = start.elapsed().as_millis();
        assert!(waited > 120_000);
        let result = runtime.take_transfer(request);
        if name == "changed.txt" {
            assert!(result.is_err());
            assert!(!target.join(&name).exists());
            println!("s08-wait,changed,{waited},blocked");
        } else {
            let result = execute_moves_with_persistence(&f.db, result.unwrap()).unwrap();
            assert_eq!(result.logs[0].status, "success");
            assert_eq!(fs::read(target.join(&name)).unwrap(), b"owned fixture");
            println!("s08-wait,unchanged,{waited},success");
        }
    }
    holder.join().unwrap();
    assert!(list().is_empty());
    runtime.dispose();
}
