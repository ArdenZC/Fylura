use super::*;
use std::{fs, path::PathBuf, sync::atomic::Ordering};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("claim-tree-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("claim/child")).unwrap();
        fs::write(root.join("claim/child/a"), b"original").unwrap();
        fs::write(root.join("claim/child/b"), b"original").unwrap();
        Self(root)
    }

    fn parent(&self) -> VerifiedDirectory {
        VerifiedDirectory::open_existing(&self.0).unwrap()
    }

    fn capture(&self, parent: &VerifiedDirectory) -> Snapshot {
        let identity = Identity::from_path_no_follow(&self.0.join("claim")).unwrap();
        Snapshot::capture(parent, OsStr::new("claim"), identity, None, |_, _, _, _| {
            Ok(true)
        })
        .unwrap()
    }

    fn rebind(&self, name: &str) {
        let path = self.0.join(name);
        fs::rename(&path, self.0.join("saved")).unwrap();
        fs::create_dir(&path).unwrap();
        fs::write(path.join("foreign"), b"untouched").unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn rebound_between_observation_and_open_is_never_enumerated() {
    for (depth, name) in [(0, "claim"), (1, "claim/child")] {
        let fixture = Fixture::new();
        let parent = fixture.parent();
        let id = Identity::from_path_no_follow(&fixture.0.join("claim")).unwrap();
        let mut reached = 0;
        let result = Snapshot::capture(&parent, OsStr::new("claim"), id, None, |_, _, _, level| {
            reached = level;
            if depth == level {
                fixture.rebind(name);
            }
            Ok(true)
        });
        assert!(matches!(result, Err(Error::MacClaimNamespaceRebound)));
        assert_eq!(reached, depth);
        assert_eq!(
            fs::read(fixture.0.join(name).join("foreign")).unwrap(),
            b"untouched"
        );
    }
}

#[test]
fn detached_ancestor_stops_removal_after_the_first_unlink() {
    for name in ["claim", "claim/child"] {
        let fixture = Fixture::new();
        let parent = fixture.parent();
        let snapshot = fixture.capture(&parent);
        let mut removed = 0;
        let error = snapshot
            .remove(
                &parent,
                &Session::create(&parent).unwrap(),
                None,
                &mut || {
                    removed += 1;
                    if removed == 1 {
                        fixture.rebind(name);
                    }
                },
            )
            .unwrap_err();
        assert!(error.to_string().contains("entries removed=1"));
        assert_eq!(removed, 1);
        assert_eq!(
            fs::read(fixture.0.join(name).join("foreign")).unwrap(),
            b"untouched"
        );
    }
}

#[test]
fn leaf_replacement_and_cancellation_retain_unprocessed_entries() {
    for cancel_instead in [true, false] {
        let fixture = Fixture::new();
        let parent = fixture.parent();
        let snapshot = fixture.capture(&parent);
        let cancel = AtomicBool::new(false);
        let child = fixture.0.join("claim/child");
        let error = snapshot
            .remove(
                &parent,
                &Session::create(&parent).unwrap(),
                Some(&cancel),
                &mut || {
                    if cancel_instead {
                        cancel.store(true, Ordering::Release);
                    } else {
                        let file = fs::read_dir(&child)
                            .unwrap()
                            .next()
                            .unwrap()
                            .unwrap()
                            .path();
                        fs::rename(&file, fixture.0.join("saved")).unwrap();
                        fs::write(file, b"foreign").unwrap();
                    }
                },
            )
            .unwrap_err();
        assert!(error.to_string().contains("entries removed=1"));
        assert_eq!(fs::read_dir(&child).unwrap().count(), 1);
        let file = fs::read_dir(&child)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(
            fs::read(file).unwrap(),
            if cancel_instead {
                &b"original"[..]
            } else {
                &b"foreign"[..]
            }
        );
    }
}

#[test]
fn traversal_error_precedes_any_removal_and_links_are_never_followed() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new();
    let parent = fixture.parent();
    let id = Identity::from_path_no_follow(&fixture.0.join("claim")).unwrap();
    let result = Snapshot::capture(&parent, OsStr::new("claim"), id, None, |_, _, _, level| {
        if level == 2 {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied).into());
        }
        Ok(true)
    });
    assert!(matches!(result, Err(Error::Io(e)) if e.kind() == io::ErrorKind::PermissionDenied));
    let leaf = fixture.0.join("claim/child/a");
    assert_eq!(fs::read(&leaf).unwrap(), b"original");
    let external = fixture.0.join("external");
    fs::hard_link(&leaf, &external).unwrap();
    fs::hard_link(&leaf, fixture.0.join("claim/second")).unwrap();
    symlink(&external, fixture.0.join("claim/link")).unwrap();
    fixture
        .capture(&parent)
        .remove(
            &parent,
            &Session::create(&parent).unwrap(),
            None,
            &mut || {},
        )
        .unwrap();
    assert_eq!(fs::read(&external).unwrap(), b"original");
    assert!(!fixture.0.join("claim").exists());
}

#[test]
fn swap_after_final_source_check_quarantines_without_unlinking_a_substitute() {
    use quarantine::Point;
    for (name, expected_progress) in [("claim", 3), ("claim/child", 2), ("claim/child/a", 0)] {
        let fixture = Fixture::new();
        let parent = fixture.parent();
        let session = Session::create(&parent).unwrap();
        let mut snapshot = fixture.capture(&parent);
        snapshot.children[0]
            .children
            .sort_by(|a, b| a.name.cmp(&b.name));
        let source = fixture.0.join(name);
        let original = Identity::from_path_no_follow(&source).unwrap();
        let mut removed = 0;
        let mut moved_to = None;
        let mut replacement = None;
        let error = snapshot
            .execute(
                &parent,
                &session,
                None,
                &mut || removed += 1,
                &mut |point, id, slot| {
                    if point == Point::BeforeTransfer && original.matches(id) {
                        fs::rename(&source, fixture.0.join("saved")).unwrap();
                        if id.file_type == libc::S_IFDIR as u32 {
                            fs::create_dir(&source).unwrap();
                        } else {
                            fs::write(&source, b"original").unwrap();
                        }
                        replacement = Some(Identity::from_path_no_follow(&source).unwrap());
                        moved_to = Some(session.directory.path().join(slot));
                    }
                },
            )
            .unwrap_err();
        let moved_to = moved_to.unwrap();
        assert_eq!(removed, expected_progress);
        assert!(matches!(error, Error::RecoveryRequired(_)));
        assert!(error
            .to_string()
            .contains(moved_to.file_name().unwrap().to_str().unwrap()));
        assert!(original.matches(Identity::from_path_no_follow(&fixture.0.join("saved")).unwrap()));
        assert!(replacement
            .unwrap()
            .matches(Identity::from_path_no_follow(&moved_to).unwrap()));
        assert!(!source.exists());
    }
}

#[test]
fn private_slot_collision_before_transfer_preserves_both_names() {
    let fixture = Fixture::new();
    let parent = fixture.parent();
    let session = Session::create(&parent).unwrap();
    let mut collision = None;
    fixture
        .capture(&parent)
        .execute(
            &parent,
            &session,
            None,
            &mut || panic!("unexpected deletion"),
            &mut |point, _, slot| {
                if point == quarantine::Point::BeforeTransfer {
                    let path = session.directory.path().join(slot);
                    fs::write(&path, b"foreign").unwrap();
                    collision = Some(path);
                }
            },
        )
        .unwrap_err();
    assert_eq!(fs::read(collision.unwrap()).unwrap(), b"foreign");
    assert_eq!(
        fs::read_dir(fixture.0.join("claim/child")).unwrap().count(),
        2
    );
}

#[test]
fn cancellation_or_replacement_in_quarantine_records_one_completed_leaf() {
    use quarantine::Point;
    for cancel_only in [false, true] {
        let fixture = Fixture::new();
        let parent = fixture.parent();
        let session = Session::create(&parent).unwrap();
        let mut snapshot = fixture.capture(&parent);
        snapshot.children[0]
            .children
            .sort_by(|a, b| a.name.cmp(&b.name));
        let last = snapshot.children[0].children[1].expected;
        let cancel = AtomicBool::new(false);
        let mut removed = 0;
        let mut retained = None;
        let error = snapshot
            .execute(
                &parent,
                &session,
                Some(&cancel),
                &mut || removed += 1,
                &mut |point, id, slot| {
                    if point == Point::BeforeDisposition && id.matches(last) {
                        let path = session.directory.path().join(slot);
                        if cancel_only {
                            cancel.store(true, Ordering::Release);
                        } else {
                            fs::rename(&path, fixture.0.join("saved")).unwrap();
                            fs::write(&path, b"foreign").unwrap();
                        }
                        retained = Some(path);
                    }
                },
            )
            .unwrap_err();
        let retained = retained.unwrap();
        let message = error.to_string();
        assert!(message.contains("entries removed=1, bytes removed=8"));
        assert!(message.contains(retained.file_name().unwrap().to_str().unwrap()));
        assert_eq!(removed, 1);
        if cancel_only {
            assert!(last.matches(Identity::from_path_no_follow(&retained).unwrap()));
            assert!(message.contains("cancelled"));
        } else {
            assert_eq!(fs::read(retained).unwrap(), b"foreign");
            assert!(last.matches(Identity::from_path_no_follow(&fixture.0.join("saved")).unwrap()));
        }
    }
}

#[test]
fn lost_private_mode_fails_closed_before_any_removal() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new();
    let parent = fixture.parent();
    let session = Session::create(&parent).unwrap();
    fs::set_permissions(session.directory.path(), fs::Permissions::from_mode(0o750)).unwrap();
    let error = fixture
        .capture(&parent)
        .remove(&parent, &session, None, &mut || {
            panic!("unexpected deletion")
        })
        .unwrap_err();
    assert!(matches!(
        error,
        Error::MacMutationNotSupported("mac_private_retirement_unverified")
    ));
    assert_eq!(
        fs::read_dir(fixture.0.join("claim/child")).unwrap().count(),
        2
    );
}

#[test]
fn claim_retirement_requires_the_original_private_session() {
    let fixture = Fixture::new();
    let original = fixture.parent();
    let reserved = Session::create(&original).unwrap();
    let name = OsStr::new(".fylura-claim-tree");
    let parent = &reserved.directory;
    let target = parent.path().join(name);
    let from = fixture.0.join("claim");
    let expected = Identity::from_path_no_follow(&from).unwrap();
    fs::rename(&from, &target).unwrap();
    assert!(Session::for_claim(&original, &original, name).is_err());
    let session = Session::for_claim(&original, parent, name).unwrap();
    let mut removed = 0;
    Snapshot::capture(parent, name, expected, None, |_, _, _, _| Ok(true))
        .unwrap()
        .remove(parent, &session, None, &mut || removed += 1)
        .unwrap();
    assert_eq!(removed, 4);
    assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 0);
}

#[test]
fn external_name_reoccupied_after_transfer_keeps_both_objects() {
    let fixture = Fixture::new();
    let parent = fixture.parent();
    let session = Session::create(&parent).unwrap();
    let snapshot = fixture.capture(&parent);
    let first = &snapshot.children[0].children[0];
    let source = fixture.0.join("claim/child").join(&first.name);
    let original = first.expected;
    let mut retained = None;
    let error = snapshot
        .execute(
            &parent,
            &session,
            None,
            &mut || panic!("unexpected deletion"),
            &mut |point, _, slot| {
                if point == quarantine::Point::AfterTransfer {
                    fs::write(&source, b"new occupant").unwrap();
                    retained = Some(session.directory.path().join(slot));
                }
            },
        )
        .unwrap_err();
    assert!(matches!(error, Error::RecoveryRequired(_)));
    assert_eq!(fs::read(&source).unwrap(), b"new occupant");
    assert!(original.matches(Identity::from_path_no_follow(&retained.unwrap()).unwrap()));
}
