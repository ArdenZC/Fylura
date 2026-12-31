//! Host-independent fault decisions are injected at existing operation
//! boundaries. These fixtures exercise real Darwin descriptors on macOS.
use super::*;
use crate::fs_safety::{claim_source, FileOperationEvent};
use std::os::unix::fs::MetadataExt;

struct Fixture {
    root: PathBuf,
    parent: VerifiedDirectory,
}

impl Fixture {
    fn new() -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(".tmp-tests")
            .join(format!("mac-copy-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let parent = VerifiedDirectory::open_existing(&root).unwrap();
        Self { root, parent }
    }

    fn no_stage(&self) -> bool {
        fs::read_dir(&self.root).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .as_bytes()
                .starts_with(STAGING_PREFIX.as_bytes())
        })
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

fn change_bytes_only(path: &Path) {
    let metadata = path.metadata().unwrap();
    fs::write(path, b"changed").unwrap();
    let file = File::options().write(true).open(path).unwrap();
    file.set_modified(metadata.modified().unwrap()).unwrap();
    assert_eq!(file.metadata().unwrap().len(), metadata.len());
    assert_eq!(
        file.metadata().unwrap().modified().unwrap(),
        metadata.modified().unwrap()
    );
}

fn mutate_before_retirement(mutate: impl Fn(&Path, &Path), verify: impl Fn(&Path, &Path)) {
    let fixture = Fixture::new();
    let source = fixture.root.join("source");
    let target = fixture.root.join("target");
    fs::create_dir_all(source.join("nested")).unwrap();
    fs::write(source.join("nested/one"), b"initial").unwrap();
    let expected = identity::capture_identity(&source, None).unwrap();
    let mut claim = claim_source(&source, &expected, "retirement-test", None).unwrap();
    let claimed = claim.current_path().to_owned();
    let mut injected = false;
    let mut observer = |event| {
        if matches!(event, FileOperationEvent::Phase(ref phase) if phase == "source_cleanup_pending")
        {
            mutate(&claimed, &target);
            injected = true;
        }
        Ok(())
    };
    let result = copy_commit_claim(
        &mut claim,
        VerifiedDirectory::open_existing(&fixture.root).unwrap(),
        OsStr::new("target"),
        None,
        Some(&mut observer),
    );
    assert!(injected);
    assert!(
        matches!(
            result,
            Err(AtomicMoveError::TargetCommittedSourceDeleteFailed(_))
        ),
        "{result:?}"
    );
    assert!(!claim.is_deleted());
    assert!(!source.exists());
    verify(&claimed, &target);
}

#[test]
fn new_claim_child_is_never_retired() {
    mutate_before_retirement(
        |claim, _| fs::write(claim.join("new"), b"new").unwrap(),
        |claim, target| {
            assert_eq!(fs::read(claim.join("new")).unwrap(), b"new");
            assert!(!target.join("new").exists());
            assert_eq!(fs::read(claim.join("nested/one")).unwrap(), b"initial");
        },
    );
}

#[test]
fn same_size_same_time_changes_on_either_side_veto_retirement() {
    for change_source in [true, false] {
        mutate_before_retirement(
            |claim, target| {
                change_bytes_only(&if change_source { claim } else { target }.join("nested/one"))
            },
            |claim, target| {
                assert_eq!(
                    fs::read(claim.join("nested/one")).unwrap(),
                    if change_source {
                        b"changed"
                    } else {
                        b"initial"
                    }
                );
                assert_eq!(
                    fs::read(target.join("nested/one")).unwrap(),
                    if change_source {
                        b"initial"
                    } else {
                        b"changed"
                    }
                );
            },
        );
    }
}

#[test]
fn same_bytes_rebound_claim_child_is_not_authorized_by_the_hash() {
    mutate_before_retirement(
        |claim, _| {
            let directory = claim.join("nested");
            let before = directory.metadata().unwrap().modified().unwrap();
            let original = directory.join("one");
            let moved = claim.parent().unwrap().join("original");
            fs::rename(&original, &moved).unwrap();
            fs::copy(&moved, &original).unwrap();
            let modified = moved.metadata().unwrap().modified().unwrap();
            File::open(&original)
                .unwrap()
                .set_modified(modified)
                .unwrap();
            File::open(directory).unwrap().set_modified(before).unwrap();
        },
        |claim, _| {
            assert_eq!(fs::read(claim.join("nested/one")).unwrap(), b"initial");
            assert_eq!(
                fs::read(claim.parent().unwrap().join("original")).unwrap(),
                b"initial"
            );
        },
    );
}

#[test]
fn stable_move_retires_verified_nested_files_empty_directories_and_hardlinks() {
    let fixture = Fixture::new();
    let source = fixture.root.join("source");
    let target = fixture.root.join("target");
    fs::create_dir_all(source.join("nested/empty")).unwrap();
    fs::write(source.join("first"), b"payload").unwrap();
    fs::hard_link(source.join("first"), source.join("nested/second")).unwrap();
    copy_commit_source_stable(&source, &target, None, None, None, None, true, None, None).unwrap();
    assert!(!source.exists());
    assert_eq!(fs::read(target.join("first")).unwrap(), b"payload");
    assert!(target.join("nested/empty").is_dir());
    assert_eq!(
        target.join("first").metadata().unwrap().ino(),
        target.join("nested/second").metadata().unwrap().ino()
    );
    assert!(fixture.no_stage());
}

#[test]
fn recreated_file_uses_new_descriptor_and_rejects_same_metadata_tampering() {
    let fixture = Fixture::new();
    let fd = fixture.parent.raw_fd();
    let stage = fixture.root.join("stage");
    let target = fixture.root.join("target");
    fs::write(&stage, b"initial").unwrap();
    let before = MacPhysicalIdentity::from_at(fd, OsStr::new("stage")).unwrap();
    let proof = CopyProof::NativeClone {
        staging_physical: before,
    };
    let source = identity::capture_namespace_identity_only(&stage, None).unwrap();
    let published =
        recreate_file_exclusive(fd, OsStr::new("stage"), OsStr::new("target"), before, None)
            .unwrap();
    assert!(!before.matches(published.physical()));
    assert!(!stage.exists());
    let verify = || {
        verify_committed_copy(
            &proof,
            &published,
            ClaimedEntryKind::File,
            &target,
            fd,
            OsStr::new("target"),
            &source,
            None,
            None,
        )
    };
    verify().unwrap();
    change_bytes_only(&target);
    assert!(matches!(
        verify(),
        Err(AtomicMoveError::TargetCommittedIdentityMismatch)
    ));
}

#[test]
fn recreated_directory_uses_new_proof_and_rejects_rebinding() {
    let fixture = Fixture::new();
    let fd = fixture.parent.raw_fd();
    let stage = fixture.root.join("stage");
    let target = fixture.root.join("target");
    fs::create_dir(&stage).unwrap();
    fs::write(stage.join("payload"), b"initial").unwrap();
    let before = MacPhysicalIdentity::from_at(fd, OsStr::new("stage")).unwrap();
    let proof = CopyProof::Structural {
        staging_physical: before,
        retirement: None,
    };
    let source = identity::capture_identity(&stage, None).unwrap();
    let published =
        publish_directory_exclusive(fd, OsStr::new("stage"), OsStr::new("target"), before, None)
            .unwrap();
    assert!(!before.matches(published.physical()));
    assert!(!stage.exists());
    let verify = || {
        verify_committed_copy(
            &proof,
            &published,
            ClaimedEntryKind::Directory,
            &target,
            fd,
            OsStr::new("target"),
            &source,
            None,
            None,
        )
    };
    verify().unwrap();
    fs::rename(&target, fixture.root.join("moved")).unwrap();
    fs::create_dir(&target).unwrap();
    fs::write(target.join("payload"), b"initial").unwrap();
    assert!(matches!(
        verify(),
        Err(AtomicMoveError::TargetCommittedIdentityMismatch)
    ));
    assert_eq!(fs::read(target.join("payload")).unwrap(), b"initial");
}

#[test]
fn recreated_directory_binds_new_children_to_the_move_manifest() {
    let fixture = Fixture::new();
    let fd = fixture.parent.raw_fd();
    let source = fixture.root.join("source");
    let stage = fixture.root.join("stage");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("payload"), b"initial").unwrap();
    let expected = identity::capture_identity(&source, None).unwrap();
    let mut claim = claim_source(&source, &expected, "retire-recreated", None).unwrap();
    let mut observer = None;
    let mut progress = crate::fs_safety::DirectoryTransferProgress::new("copying");
    let mut proof = copy_object(
        &claim,
        fd,
        OsStr::new("stage"),
        false,
        None,
        Some(&expected),
        &mut DirectoryCopyProgress {
            progress: Some(&mut progress),
            observer: &mut observer,
            root_path: &source,
        },
    )
    .unwrap();
    let target = OsStr::new("target");
    let published = publish_directory_exclusive(
        fd,
        OsStr::new("stage"),
        target,
        proof.staging_physical(),
        None,
    )
    .unwrap();
    assert!(!stage.exists());
    retirement::bind_recreated_targets(&mut proof, &published, &fixture.parent, target, None)
        .unwrap();
    verify_committed_copy(
        &proof,
        &published,
        ClaimedEntryKind::Directory,
        &fixture.root.join(target),
        fd,
        target,
        &expected,
        Some(&expected),
        None,
    )
    .unwrap();
    retire_verified_directory(
        &mut claim,
        &fixture.parent,
        target,
        &published,
        &proof,
        None,
        &mut progress,
        &mut observer,
    )
    .unwrap();
    assert!(claim.is_deleted());
    assert_eq!(
        fs::read(fixture.root.join("target/payload")).unwrap(),
        b"initial"
    );
}

#[test]
fn after_publication_observer_error_cannot_report_rollback() {
    let fixture = Fixture::new();
    let source = fixture.root.join("source");
    let target = fixture.root.join("target");
    fs::write(&source, b"initial").unwrap();
    let expected = identity::capture_identity(&source, None).unwrap();
    let mut observer = |event| {
        if matches!(event, FileOperationEvent::Phase(ref phase) if phase == "target_committed") {
            return Err(AtomicMoveError::Io(io::Error::other("observer failed")));
        }
        Ok(())
    };
    let error = copy_commit_source_stable(
        &source,
        &target,
        Some(&expected),
        None,
        None,
        Some(&mut observer),
        true,
        None,
        None,
    )
    .unwrap_err();
    assert!(error.is_post_commit());
    assert_eq!(fs::read(source).unwrap(), b"initial");
    assert_eq!(fs::read(target).unwrap(), b"initial");
    assert!(fixture.no_stage());
}

#[test]
fn changed_target_after_verification_keeps_the_claimed_original_file() {
    let fixture = Fixture::new();
    let source = fixture.root.join("source");
    let target = fixture.root.join("target");
    fs::write(&source, b"initial").unwrap();
    let expected = identity::capture_identity(&source, None).unwrap();
    let mut claim = claim_source(&source, &expected, "file-test", None).unwrap();
    let mut observer = |event| {
        if matches!(event, FileOperationEvent::Phase(ref phase) if phase == "source_cleanup_pending")
        {
            change_bytes_only(&target);
        }
        Ok(())
    };
    let result = copy_commit_claim(
        &mut claim,
        VerifiedDirectory::open_existing(&fixture.root).unwrap(),
        OsStr::new("target"),
        None,
        Some(&mut observer),
    );
    assert!(matches!(
        result,
        Err(AtomicMoveError::TargetCommittedSourceCleanupPending)
    ));
    assert_eq!(fs::read(claim.current_path()).unwrap(), b"initial");
    assert_eq!(fs::read(target).unwrap(), b"changed");
}

#[test]
fn cancelled_copy_cleans_the_exclusive_stage_and_preserves_source() {
    let fixture = Fixture::new();
    let source = fixture.root.join("source");
    let target = fixture.root.join("target");
    fs::write(&source, b"initial").unwrap();
    let identity = identity::capture_identity(&source, None).unwrap();
    let cancel = AtomicBool::new(false);
    let mut observer = |event| {
        if matches!(event, FileOperationEvent::Progress(ref progress) if progress.stage == "copying")
        {
            assert!(!fixture.no_stage());
            cancel.store(true, Ordering::Relaxed);
        }
        Ok(())
    };
    let result = copy_commit_source_stable(
        &source,
        &target,
        Some(&identity),
        None,
        Some(&cancel),
        Some(&mut observer),
        false,
        None,
        None,
    );
    assert!(matches!(result, Err(AtomicMoveError::Cancelled)));
    assert!(fixture.no_stage());
    assert!(!target.exists());
    assert_eq!(fs::read(&source).unwrap(), b"initial");
}

#[test]
fn claimed_copy_rolls_back_when_observer_fails_after_writing() {
    let fixture = Fixture::new();
    let source = fixture.root.join("source");
    fs::write(&source, b"initial").unwrap();
    let identity = identity::capture_identity(&source, None).unwrap();
    let mut claim = claim_source(&source, &identity, "observer-test", None).unwrap();
    let mut observer = |event| {
        if matches!(event, FileOperationEvent::Progress(ref p) if p.processed_items == 1) {
            return Err(AtomicMoveError::Io(io::Error::other("observer failed")));
        }
        Ok(())
    };
    let result = copy_commit_claim(
        &mut claim,
        VerifiedDirectory::open_existing(&fixture.root).unwrap(),
        OsStr::new("target"),
        None,
        Some(&mut observer),
    );
    assert!(matches!(result, Err(AtomicMoveError::Io(_))));
    assert!(fixture.no_stage());
    assert!(!fixture.root.join("target").exists());
    assert_eq!(fs::read(&source).unwrap(), b"initial");
}
