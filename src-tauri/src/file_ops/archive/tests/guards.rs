use super::*;
use crate::file_ops::manual_transfer::zip_tree_snapshot;

// Keep the simulated limits local to this test, including on assertion failure.
struct ResetLimits;

impl Drop for ResetLimits {
    fn drop(&mut self) {
        access::OFFLINE.set(None);
        access::FREE_BYTES.set(None);
    }
}

#[test]
fn tree_snapshot_and_archive_walk_both_reject_offline_descendants() {
    let _limits = ResetLimits;
    let temp = TestDir::new("offline-tree");
    let root = temp.path().join("source");
    let folder = root.join("nested");
    let file = folder.join("remote.bin");
    fs::create_dir_all(&folder).unwrap();
    fs::write(&file, b"placeholder fixture").unwrap();
    let output = temp.path().join("blocked.zip");
    let mut source = zip_source(&root);
    // Exercise the ZIP walk independently of ticket snapshot validation.
    source.directory_tree_fingerprint = None;
    for offline in [&root, &folder, &file] {
        access::OFFLINE.set(Some(offline.to_path_buf()));
        assert_eq!(
            zip_tree_snapshot(&root).unwrap_err(),
            "cloud_file_requires_download"
        );
        let error = create_zip(
            std::slice::from_ref(&source),
            &output,
            6,
            &AtomicBool::new(false),
            |_| panic!("unexpected write"),
        )
        .unwrap_err();
        assert_eq!(error, "cloud_file_requires_download");
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    }
}

#[test]
fn creation_rechecks_availability_and_identity_before_each_file_open() {
    let _limits = ResetLimits;
    let temp = TestDir::new("changed-source");
    let root = temp.path().join("source");
    fs::create_dir(&root).unwrap();
    let file = root.join("next.bin");
    fs::write(&file, b"content").unwrap();
    let output = temp.path().join("blocked.zip");
    for (attempt, change) in ["offline", "replace"].into_iter().enumerate() {
        access::OFFLINE.set(None);
        let mut live_stage = None;
        let error = create_zip(
            &[zip_source(&root)],
            &output,
            6,
            &AtomicBool::new(false),
            |progress| {
                if progress.processed_items == 1 && progress.processed_bytes == 0 {
                    let stages: Vec<_> = fs::read_dir(temp.path())
                        .unwrap()
                        .map(|entry| entry.unwrap().path())
                        .filter(|path| path.extension().is_some_and(|ext| ext == "zip-tmp"))
                        .collect();
                    assert_eq!(stages.len(), 1, "{stages:?}");
                    live_stage = Some(stages[0].clone());
                    if change == "offline" {
                        access::OFFLINE.set(Some(file.clone()));
                    } else {
                        fs::rename(&file, root.join("old.bin")).unwrap();
                        fs::write(&file, b"changed").unwrap();
                    }
                }
            },
        )
        .unwrap_err();
        let expected = if change == "offline" {
            "cloud_file_requires_download"
        } else {
            "transfer_source_changed"
        };
        assert_eq!(error, expected);
        let stage = live_stage.expect("must fail after the stage has been created");
        assert!(!path_exists(&stage).unwrap());
        assert!(!path_exists(&output).unwrap());
        assert_failed_creation_cleanup(temp.path(), &root, attempt + 1);
        if change == "offline" {
            assert_eq!(fs::read(&file).unwrap(), b"content");
        } else {
            assert_eq!(fs::read(root.join("old.bin")).unwrap(), b"content");
            assert_eq!(fs::read(&file).unwrap(), b"changed");
        }
    }
}

fn assert_failed_creation_cleanup(parent: &Path, source: &Path, attempts: usize) {
    let children = |dir: &Path| {
        fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect::<std::collections::BTreeSet<_>>()
    };
    let mut expected = std::collections::BTreeSet::from([source.to_owned()]);
    // ZipStage::drop deletes the verified claim, not its private parent.
    // Check every session so a retained payload cannot hide under that root.
    if cfg!(target_os = "macos") {
        let retirement = parent.join(".fylura-retirement");
        let assert_private = |path: &Path| {
            let metadata = fs::symlink_metadata(path).unwrap();
            assert!(metadata.is_dir(), "{path:?}");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(metadata.permissions().mode() & 0o777, 0o700, "{path:?}");
            }
        };
        assert_private(&retirement);
        let sessions = children(&retirement);
        assert_eq!(sessions.len(), attempts, "{sessions:?}");
        for session in sessions {
            assert_private(&session);
            let name = session.file_name().unwrap().to_str().unwrap();
            assert_eq!(uuid::Uuid::parse_str(name).unwrap().get_version_num(), 4);
            let leftovers = children(&session);
            assert!(leftovers.is_empty(), "{leftovers:?}");
        }
        expected.insert(retirement);
    }
    assert_eq!(children(parent), expected);
}

#[test]
fn creation_accounts_for_archive_overhead_before_writing() {
    let _limits = ResetLimits;
    let temp = TestDir::new("create-space");
    let file = temp.path().join("source.txt");
    let output = temp.path().join("output.zip");
    fs::write(&file, b"hello").unwrap();
    access::FREE_BYTES.set(Some(5));
    assert_eq!(
        create_zip(
            &[zip_source(&file)],
            &output,
            0,
            &AtomicBool::new(false),
            |_| panic!("unexpected write"),
        )
        .unwrap_err(),
        "storage_insufficient_space"
    );
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
}

#[test]
fn offline_or_invalid_archive_leaves_no_same_name_directory() {
    let _limits = ResetLimits;
    let temp = TestDir::new("blocked-extract");
    let archive = temp.path().join("source.zip");
    fs::write(&archive, b"invalid archive").unwrap();
    let destination = same_name_extract_path(&archive).unwrap();
    let source = zip_source(&archive);
    let extract = || {
        extract_zip(
            &archive,
            &source.identity,
            &destination,
            true,
            ZipConflictPolicy::Skip,
            &AtomicBool::new(false),
            |_| panic!("unexpected write"),
        )
    };
    access::OFFLINE.set(Some(archive.clone()));
    assert_eq!(extract().unwrap_err(), "cloud_file_requires_download");
    assert!(!destination.exists());
    access::OFFLINE.set(None);
    assert!(extract().unwrap_err().starts_with("zip_archive_invalid:"));
    assert!(!destination.exists());
}

#[test]
fn extraction_budgets_expanded_bytes_after_resolving_conflicts() {
    let _limits = ResetLimits;
    let temp = TestDir::new("extract-space");
    let archive = temp.path().join("source.zip");
    let payload = vec![b'x'; 16 * 1024];
    write_zip(&archive, &[("report.txt", &payload)]);
    let source = zip_source(&archive);
    let destination = same_name_extract_path(&archive).unwrap();
    let extract = |policy| {
        extract_zip(
            &archive,
            &source.identity,
            &destination,
            true,
            policy,
            &AtomicBool::new(false),
            |_| {},
        )
    };
    assert!(source.identity.size < payload.len() as u64);
    access::FREE_BYTES.set(Some(source.identity.size));
    assert_eq!(
        extract(ZipConflictPolicy::Skip).unwrap_err(),
        "storage_insufficient_space"
    );
    assert!(!destination.exists());

    access::FREE_BYTES.set(Some(payload.len() as u64));
    assert_eq!(extract(ZipConflictPolicy::Skip).unwrap().len(), 1);
    // Publishing the first file may create a private retirement directory
    // on macOS. Neither conflict path may add an output or a staging file.
    let inventory = || {
        fs::read_dir(&destination)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<std::collections::BTreeSet<_>>()
    };
    let published = inventory();
    let mut expected = std::collections::BTreeSet::from([std::ffi::OsString::from("report.txt")]);
    if cfg!(target_os = "macos") && destination.join(".fylura-retirement").is_dir() {
        expected.insert(".fylura-retirement".into());
    }
    assert_eq!(published, expected);
    access::FREE_BYTES.set(Some(0));
    assert!(extract(ZipConflictPolicy::Skip).unwrap().is_empty());
    assert_eq!(
        extract(ZipConflictPolicy::KeepBoth).unwrap_err(),
        "storage_insufficient_space"
    );
    assert_eq!(inventory(), published);
    assert_eq!(fs::read(destination.join("report.txt")).unwrap(), payload);
}
