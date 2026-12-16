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
            if scenario == "adjusted" {
                scope.spawn(|| {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    set(8);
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
        runtime.dispose();
    }
}
