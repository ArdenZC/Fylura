//! The parent owns the fixture. Each child exits without dropping runtime,
//! preview, SQLite or filesystem handles. No child is allowed an arbitrary path.
use super::*;
use crate::file_ops::manual_rename_tests::Fixture;
use crate::file_workspace::{integration::types::BrowseOpenRequest, WorkspacePlatform};
use crate::platform::macos::quick_look::MacThumbnailService;

fn session(root: &Path, database: &Database) -> (FileWorkspaceRuntime, [Root; 2]) {
    let runtime = FileWorkspaceRuntime::new(
        database.clone(),
        MacThumbnailService::new(root.join("old-cache")),
        root.join("cache"),
    )
    .unwrap();
    let roots = ["left", "right"].map(|name| {
        let session = runtime
            .open_browse(BrowseOpenRequest {
                platform: if cfg!(windows) {
                    WorkspacePlatform::Windows
                } else {
                    WorkspacePlatform::Macos
                },
                routing_hint: normalize_path(&root.join(name)),
                display_hint: None,
                global_entry_id: None,
            })
            .unwrap();
        Root {
            session_id: session.session_id,
            path_ref: session.root_path_ref,
        }
    });
    (runtime, roots)
}
fn open(runtime: &FileWorkspaceRuntime, roots: &[Root; 2]) -> Arc<Plan> {
    Arc::new(scan(runtime, roots.clone(), Arc::new(AtomicBool::new(false))).unwrap())
}

struct StopAtCopy(bool);
impl OperationProgressEmitter for StopAtCopy {
    fn emit_progress(&self, event: OperationProgressPayload) {
        if self.0 && event.phase.as_deref() == Some("copying") && event.processed_bytes.is_none() {
            std::process::exit(87)
        }
    }
}
fn child(id: &str, phase: &str) -> ! {
    let uuid = uuid::Uuid::parse_str(id).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(".tmp-tests")
        .join(format!("m1-r4-{uuid}"));
    let db = Database::open(root.join("fixture.sqlite3")).unwrap();
    let (runtime, roots) = session(&root, &db);
    let plan = open(&runtime, &roots);
    let index = plan
        .items
        .iter()
        .position(|item| {
            item.path
                == match phase {
                    "plan" | "dir" => "folder",
                    "copy" | "trash" => "folder/file",
                    "modified" => "other",
                    "recorded" => "again",
                    "during" => "in-flight",
                    _ => panic!("unexpected fault point"),
                }
        })
        .unwrap();
    let step = Step {
        plan,
        index,
        source: 0,
        mirror: phase == "trash",
    };
    let preview = step.clone().prepare(&runtime).unwrap();
    if phase == "plan" {
        std::process::exit(86)
    }
    let request = runtime
        .take_transfer(TransferExecuteRequest {
            preview_id: preview.id,
            confirmed: true,
        })
        .unwrap();
    let result = execute_moves_with_precondition(
        &db,
        request,
        Arc::new(AtomicBool::new(false)),
        &StopAtCopy(phase == "during"),
        None,
        None,
        Some(OperationPrecondition::TreeSync(&step)),
    )
    .unwrap();
    assert_eq!(result.logs[0].status, "success");
    if phase == "recorded" {
        step.record(&runtime, &result).unwrap();
    }
    // Other faults simulate process loss before Step::record.
    std::process::exit(86)
}

#[test]
#[ignore = "Windows subprocess qualification: abrupt exit before baseline writes and during staged copy"]
fn tree_sync_process_loss() {
    if let Ok(id) = std::env::var("FYLURA_SYNC_TEST_FIXTURE_UUID") {
        child(&id, &std::env::var("FYLURA_SYNC_TEST_PHASE").unwrap());
    }
    let f = Fixture::new();
    // No pool or workspace survives in the parent while a child runs.
    drop(f.db);
    let reopen = || {
        session(
            &f.root,
            &Database::open(f.root.join("fixture.sqlite3")).unwrap(),
        )
    };
    let id = f
        .root
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .strip_prefix("m1-r4-")
        .unwrap();
    let run = |phase: &str| {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .env("FYLURA_SYNC_TEST_FIXTURE_UUID", id)
            .env("FYLURA_SYNC_TEST_PHASE", phase)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(if phase == "during" { 87 } else { 86 }));
        println!("S06EXIT,{phase},{}", status.code().unwrap());
    };
    let left = f.root.join("left");
    let right = f.root.join("right");
    fs::create_dir_all(left.join("folder")).unwrap();
    fs::create_dir(&right).unwrap();
    fs::write(left.join("folder/file"), "abc").unwrap();
    run("plan");
    assert!(!right.join("folder").exists());
    run("dir");
    assert!(right.join("folder").is_dir());
    run("copy");
    let (rt, roots) = reopen();
    assert!(open(&rt, &roots).items.is_empty());
    assert_eq!(fs::read(right.join("folder/file")).unwrap(), b"abc");
    fs::remove_file(left.join("folder/file")).unwrap();
    assert_eq!(open(&rt, &roots).items[0].state, "deletedLeft");
    rt.dispose();
    drop(rt);
    run("trash");
    let (rt, roots) = reopen();
    assert!(open(&rt, &roots).items.is_empty());
    assert!(!right.join("folder/file").exists());
    rt.dispose();
    drop(rt);
    fs::write(left.join("again"), "committed").unwrap();
    run("recorded");
    let (rt, roots) = reopen();
    assert!(open(&rt, &roots).items.is_empty());
    assert_eq!(fs::read(right.join("again")).unwrap(), b"committed");
    fs::write(left.join("other"), "old").unwrap();
    rt.dispose();
    drop(rt);
    run("modified");
    let (rt, roots) = reopen();
    fs::write(right.join("other"), "new").unwrap();
    let review = open(&rt, &roots);
    assert_eq!(review.items[0].state, "unknown");
    assert!(!review.mirror_allowed);
    assert!(Step {
        plan: review,
        index: 0,
        source: 0,
        mirror: false
    }
    .prepare(&rt)
    .is_err());
    fs::write(left.join("in-flight"), [1u8; 65536]).unwrap();
    rt.dispose();
    drop(rt);
    run("during");
    let (rt, roots) = reopen();
    let review = open(&rt, &roots);
    assert!(review
        .items
        .iter()
        .any(|item| item.path == "in-flight" && item.state == "unknown"));
    assert!(!right.join("in-flight").exists());
    assert_eq!(fs::read(right.join("other")).unwrap(), b"new");
    rt.dispose();
    drop(rt);
    Fixture {
        db: Database::open(f.root.join("fixture.sqlite3")).unwrap(),
        ..f
    }
    .finish();
}

#[test]
fn tree_sync_changed_authority_and_incomplete_coverage() {
    let f = Fixture::new();
    let left = f.root.join("left");
    let right = f.root.join("right");
    fs::create_dir(&left).unwrap();
    fs::create_dir(&right).unwrap();
    fs::write(left.join(".hidden"), "secret").unwrap();
    fs::write(left.join("visible"), "v").unwrap();
    let (rt, roots) = session(&f.root, &f.db);
    let acl = |args: &[&str]| {
        std::process::Command::new("icacls.exe")
            .arg(left.join("visible"))
            .args(args)
            .output()
            .unwrap()
            .status
            .success()
    };
    assert!(acl(&["/deny", "*S-1-1-0:(RD)"]));
    let denied = scan(&rt, roots.clone(), Arc::new(AtomicBool::new(false)));
    assert!(acl(&["/remove:d", "*S-1-1-0"]));
    assert!(denied.is_err());
    let plan = open(&rt, &roots);
    assert_eq!(plan.hidden, [1, 0]);
    assert_eq!(plan.visible, [1, 0]);
    let step = Step {
        plan,
        index: 0,
        source: 0,
        mirror: false,
    };
    let preview = step.clone().prepare(&rt).unwrap();
    step.plan.cancel.store(true, Ordering::Release);
    assert!(rt
        .take_transfer(TransferExecuteRequest {
            preview_id: preview.id,
            confirmed: true
        })
        .is_err());
    let fresh = open(&rt, &roots);
    assert_eq!(fresh.items.len(), 1);
    let cancelled = Step {
        plan: fresh,
        index: 0,
        source: 0,
        mirror: false,
    };
    let preview = cancelled.clone().prepare(&rt).unwrap();
    let request = rt
        .take_transfer(TransferExecuteRequest {
            preview_id: preview.id,
            confirmed: true,
        })
        .unwrap();
    let result = execute_moves_with_precondition(
        &f.db,
        request,
        Arc::new(AtomicBool::new(true)),
        &NoopOperationProgressEmitter,
        None,
        None,
        Some(OperationPrecondition::TreeSync(&cancelled)),
    )
    .unwrap();
    assert_eq!(result.logs[0].status, "skipped");
    let fresh = open(&rt, &roots);
    assert_eq!(fresh.items[0].state, "first");
    {
        use std::os::windows::fs::OpenOptionsExt;
        let _exclusive = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(left.join("visible"))
            .unwrap();
        assert!(scan(&rt, roots.clone(), Arc::new(AtomicBool::new(false))).is_err());
    }
    let moved = f.root.join("moved");
    fs::rename(&right, &moved).unwrap();
    fs::create_dir(&right).unwrap();
    assert!(Step {
        plan: fresh,
        index: 0,
        source: 0,
        mirror: false
    }
    .prepare(&rt)
    .is_err());
    assert!(!right.join("visible").exists());
    fs::remove_dir(&right).unwrap();
    fs::rename(&moved, &right).unwrap();
    assert_eq!(open(&rt, &roots).items.len(), 1);
    fs::hard_link(left.join("visible"), left.join("alias")).unwrap();
    assert!(scan(&rt, roots.clone(), Arc::new(AtomicBool::new(false))).is_err());
    fs::remove_file(left.join("alias")).unwrap();
    fs::write(right.join("VISIBLE"), "case").unwrap();
    assert!(scan(&rt, roots.clone(), Arc::new(AtomicBool::new(false))).is_err());
    assert!(scan(
        &rt,
        [roots[0].clone(), roots[0].clone()],
        Arc::new(AtomicBool::new(false))
    )
    .is_err());
    rt.dispose();
    drop(rt);
    f.finish();
}
#[test]
fn tree_sync_shared_budget_resumes_once_and_never_authorizes_partial_results() {
    let f = Fixture::unindexed();
    for side in ["left", "right"] {
        fs::create_dir(f.root.join(side)).unwrap();
        fs::write(f.root.join(side).join("same"), b"same").unwrap();
        fs::write(
            f.root.join(side).join("different"),
            if side == "left" { b"left" } else { b"rght" },
        )
        .unwrap();
    }
    let (rt, roots) = session(&f.root, &f.db);
    let id = "budget".to_string();
    let start = |budget: PageBudget| {
        let cancel = Arc::new(AtomicBool::new(false));
        rt.inner.transfers.lock().unwrap().tree.current = Some((id.clone(), cancel.clone()));
        let scan = Scan::new(&rt, roots.clone(), cancel.clone());
        run_page(&rt, cancel, scan, budget)
    };
    let pause = || {
        let page = start(PageBudget {
            remaining: 8,
            ..PageBudget::new()
        })
        .unwrap();
        assert_eq!(page["verified"], 2);
        assert_eq!(page["verifiedBytes"], 8);
        assert!(page.get("items").is_none() && page.get("mirrorAllowed").is_none());
        for mirror in [true, false] {
            assert!(handle(
                &rt,
                Request::Preview {
                    id: id.clone(),
                    index: 0,
                    source: 0,
                    mirror
                }
            )
            .is_err());
        }
        page["cursor"].as_str().unwrap().to_owned()
    };
    let resume = |cursor| {
        handle(
            &rt,
            Request::Resume {
                id: id.clone(),
                cursor,
            },
        )
    };
    let dispose = || handle(&rt, Request::Dispose { id: id.clone() }).unwrap();

    // The old observed-minus-remaining counter fell from 3 to 1 here
    // even though the continuation discovered a name and hashed a file.
    let partial = start(PageBudget {
        max_observations: 3,
        ..PageBudget::new()
    })
    .unwrap();
    assert_eq!(partial["phase"], "enumerating");
    assert_eq!(partial["observed"], 3);
    assert_eq!(partial["verified"], 0);
    let (_, scan) = rt
        .inner
        .transfers
        .lock()
        .unwrap()
        .tree
        .pending
        .take()
        .unwrap();
    let page = run_page(
        &rt,
        scan.cancel.clone(),
        Ok(*scan),
        PageBudget {
            remaining: 4,
            ..PageBudget::new()
        },
    )
    .unwrap();
    assert_eq!(page["phase"], "hashing");
    assert_eq!(page["observed"], 4);
    assert_eq!(page["verified"], 1);
    assert_eq!(page["verifiedBytes"], 4);
    assert!(page.get("items").is_none());
    assert!(resume(partial["cursor"].as_str().unwrap().to_owned()).is_err());
    assert_eq!(
        resume(page["cursor"].as_str().unwrap().to_owned()).unwrap()["visible"],
        serde_json::json!([2, 2])
    );
    dispose();

    let cursor = pause();
    assert!(resume("wrong".into()).is_err());
    let complete = resume(cursor.clone()).unwrap();
    assert_eq!(complete["visible"], serde_json::json!([2, 2]));
    assert_eq!(complete["items"].as_array().unwrap().len(), 1);
    assert_eq!(complete["items"][0]["path"], "different");
    assert!(resume(cursor).is_err());
    dispose();

    let cursor = pause();
    dispose();
    assert!(resume(cursor).is_err());
    let cursor = pause();
    fs::write(f.root.join("left/same"), b"changed").unwrap();
    assert!(resume(cursor).is_err());
    assert!(rt.inner.transfers.lock().unwrap().tree.current.is_none());

    let timeout = PageBudget {
        deadline: std::time::Instant::now(),
        ..PageBudget::new()
    };
    assert_eq!(start(timeout).unwrap_err(), TIME_LIMIT);
    assert!(rt.inner.transfers.lock().unwrap().tree.current.is_none());
    rt.dispose();
    drop(rt);
    f.finish();
}

#[test]
fn first_contact_defers_bytes_and_unsupported_links_block_only_their_own_row() {
    let f = Fixture::unindexed();
    let left = f.root.join("left");
    let right = f.root.join("right");
    fs::create_dir(&left).unwrap();
    fs::create_dir(&right).unwrap();
    fs::write(left.join("only"), "unique").unwrap();
    fs::write(left.join("different"), "long").unwrap();
    fs::write(right.join("different"), "x").unwrap();
    fs::write(left.join("shared"), "shared").unwrap();
    fs::hard_link(left.join("shared"), f.root.join("outside")).unwrap();
    fs::write(left.join("Alias"), "different objects").unwrap();
    fs::write(right.join("alias"), "case").unwrap();
    let (rt, roots) = session(&f.root, &f.db);
    let cancel = Arc::new(AtomicBool::new(false));
    let mut scan = Scan::new(&rt, roots, cancel).unwrap();
    let mut page = PageBudget {
        remaining: 0,
        ..PageBudget::new()
    };
    scan.advance(&rt, &mut page).unwrap();
    assert_eq!(scan.verified_bytes, 0);
    let plan = Arc::new(build_plan(&rt, scan, &page).unwrap());
    assert!(!plan.mirror_allowed);
    for (index, item) in plan.items.iter().enumerate() {
        let step = Step {
            plan: plan.clone(),
            index,
            source: 0,
            mirror: false,
        };
        if matches!(item.path.as_str(), "only" | "different") {
            assert_eq!(item.state, "first");
            assert!(item.observed[0].as_ref().unwrap().hash.is_none());
            step.prepare(&rt).unwrap();
            assert!(item.proof().iter().flatten().all(|s| s.hash.is_some()));
        } else {
            assert_eq!(item.state, "unknown");
            assert!(step.prepare(&rt).is_err());
        }
    }
    assert_eq!(plan.items.len(), 5);
    rt.dispose();
    drop(rt);
    f.finish();
}
