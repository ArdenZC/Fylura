use super::manual_rename_tests::Fixture;
use super::*;
use crate::db::{
    scan::{ManagedScanRequest, ScanAdmissionOptions, ScanFinalizeInput},
    CreateUserTagRequest, LibrarySelectionV1, MutateFileUserTagsRequest, UserTagMutationOperation,
};
use rusqlite::{params, Connection};

pub(super) fn managed_fixture() -> (Fixture, String, String) {
    let mut f = Fixture::with_legacy_id(true);
    let library = normalize_path(f.source.parent().unwrap());
    let mut settings = crate::settings::get_app_settings(&f.db).unwrap();
    settings.default_scan_folders = vec![crate::settings::ScanRootSetting {
        id: "h1-library".into(),
        path: library.clone(),
        label: "H1 disposable library".into(),
        enabled: true,
        created_at: "2026-10-25T00:00:00.000Z".into(),
    }];
    crate::settings::save_app_settings(&f.db, &settings).unwrap();
    f.db.sync_file_library_watcher_roots(&settings.default_scan_folders)
        .unwrap();
    let root_id =
        f.db.list_watcher_root_configs()
            .unwrap()
            .into_iter()
            .find(|root| root.path == library)
            .unwrap()
            .id;
    let revision = f.db.begin_watcher_revision(&root_id).unwrap().unwrap();
    f.db.apply_watcher_exact_mutations(
        &root_id,
        revision.watcher_revision,
        &[normalize_path(&f.source)],
        &std::collections::HashSet::new(),
    )
    .unwrap();
    let conn = Connection::open(f.db.path()).unwrap();
    let uid = conn
        .query_row(
            "SELECT source_uid FROM library_source_root_claims WHERE root_id = ?1 AND claim_state = 'present'",
            params![root_id],
            |row| row.get::<_, String>(0),
        )
        .unwrap();
    f.id = conn
        .query_row(
            "SELECT id FROM files WHERE path = ?1 AND is_stale = 0",
            params![normalize_path(&f.source)],
            |row| row.get(0),
        )
        .unwrap();
    drop(conn);
    (f, library, uid)
}

fn scan_empty_library(db: &Database, library: &str) {
    let admission = db
        .admit_managed_scan(&ScanAdmissionOptions {
            request: ManagedScanRequest {
                roots: vec![library.into()],
                request_key: None,
                dedupe: false,
            },
            run_id_override: None,
        })
        .unwrap();
    let run = db.claim_queued_scan_run(&admission.runs[0].id).unwrap();
    let run = db
        .reconcile_missing(
            &run.dto.id,
            run.dto.revision,
            run.root_revision,
            run.session_revision,
        )
        .unwrap();
    db.finalize_scan_run(
        &run.dto.id,
        run.dto.revision,
        run.root_revision,
        run.session_revision,
        &ScanFinalizeInput {
            terminal_status: "completed".into(),
            error_code: None,
            error_message: None,
            allow_stale_reconciliation: true,
            rule_recovery_succeeded: false,
        },
    )
    .unwrap();
}

#[test]
fn m1_h1_outside_root_move_restore_reobserves_retired_uid_and_fails_closed() {
    for retire in [false, true] {
        for fault in ["none", "journal", "source_digest", "fingerprint"] {
            let (f, library, uid) = managed_fixture();
            let original = file_identity_fingerprint(&f.source).unwrap();
            let tag =
                f.db.create_user_tag(CreateUserTagRequest {
                    display_name: "H1 retained fact".into(),
                    color_token: "blue".into(),
                })
                .unwrap();
            f.db.mutate_file_user_tags(MutateFileUserTagsRequest {
                selection: LibrarySelectionV1::Explicit {
                    file_ids: vec![f.id.clone()],
                },
                tag_ids: vec![tag.id.clone()],
                operation: UserTagMutationOperation::Add,
                expected_count: Some(1),
            })
            .unwrap();
            f.db.file_library_personal_metadata(crate::db::PersonalMetadataRequest::Update {
                file_id: f.id.clone(),
                note: "U4 survives Move and Restore".into(),
                favorite: true,
                expected_revision: 0,
            })
            .unwrap();
            let destination = f.root.join("Destination");
            fs::create_dir(&destination).unwrap();
            assert!(!destination.starts_with(Path::new(&library)));
            let preview =
                f.db.get_manual_move_operation_preview(&f.id, &normalize_path(&destination), None)
                    .unwrap();
            let mut selected = f.selection(&preview);
            selected.operations[0].destination_directory = Some(normalize_path(&destination));
            let request = resolve_execute_selections(&f.db, selected).unwrap();
            let moved = execute_moves_with_persistence(&f.db, request).unwrap();
            assert_eq!(moved.logs[0].status, "success");
            assert!(moved.logs[0].error_message.is_none());
            assert!(!f.source.exists());
            assert_eq!(
                file_identity_fingerprint(Path::new(&preview.target_path))
                    .unwrap()
                    .platform_volume_id,
                original.platform_volume_id
            );
            if retire {
                scan_empty_library(&f.db, &library);
            }
            let conn = Connection::open(f.db.path()).unwrap();
            let state: String = conn
                .query_row(
                    "SELECT verification_state FROM library_source_incarnations WHERE source_uid = ?1",
                    params![uid],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(state, if retire { "retired" } else { "verified" });
            if fault == "journal" {
                conn.execute_batch(
                    "CREATE TRIGGER reject_h1_final_journal BEFORE UPDATE OF restore_status ON operation_logs
                     WHEN NEW.restore_status = 'restored' BEGIN
                     SELECT RAISE(ABORT, 'injected H1 final journal failure'); END;",
                )
                .unwrap();
            } else if fault == "source_digest" {
                conn.execute(
                    "UPDATE library_source_incarnations SET verification_digest = 'injected-mismatch' WHERE source_uid = ?1",
                    params![uid],
                )
                .unwrap();
            }
            let mut logs =
                f.db.get_restorable_operation_logs_by_ids(&[moved.logs[0].id.clone()])
                    .unwrap();
            if fault == "fingerprint" {
                logs[0].target_full_hash = Some("injected-mismatch".into());
            }
            let result =
                restore_moves_with_persistence(&f.db, RestoreMovesRequest { logs }).unwrap();
            // This is the fresh backend History read, not the command's cached projection.
            let history = f.db.get_operation_logs(Some(10)).unwrap();
            assert_eq!(history[0].restore_status, result.logs[0].restore_status);
            assert_eq!(history[0].restore_phase, result.logs[0].restore_phase);
            assert_eq!(history[0].restore_error, result.logs[0].restore_error);
            assert!(!history[0].can_restore);
            if fault == "none" {
                assert_eq!(result.restored, 1, "retire={retire}: {:?}", result.logs);
                assert_eq!(history[0].restore_status, "restored");
                assert_eq!(history[0].restore_phase, "completed");
                assert!(history[0].restored_at.is_some());
                assert!(history[0].restore_claim_path.is_none());
                let restored = file_identity_fingerprint(&f.source).unwrap();
                assert_eq!(restored.platform_file_id, original.platform_file_id);
                assert_eq!(restored.platform_volume_id, original.platform_volume_id);
                assert_eq!(restored.full_hash, original.full_hash);
                assert_eq!(fs::read(&f.source).unwrap(), b"owned fixture");
                assert!(!Path::new(&preview.target_path).exists());
                assert_eq!(
                    f.db.get_file_library_detail(&f.id).unwrap().tags[0].id,
                    tag.id
                );
                let personal =
                    f.db.file_library_personal_metadata(crate::db::PersonalMetadataRequest::Get {
                        file_id: f.id.clone(),
                    })
                    .unwrap()
                    .metadata
                    .unwrap();
                assert_eq!(personal.note, "U4 survives Move and Restore");
                assert!(personal.favorite);
                assert!(personal.editable);
                let restored_uid: String = conn
                    .query_row(
                        "SELECT source_uid FROM library_source_incarnations WHERE source_uid = ?1 AND verification_state = 'verified'",
                        params![uid],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert_eq!(restored_uid, uid);
            } else {
                assert_eq!(result.restored, 0);
                assert_eq!(result.failed, 1);
                assert_eq!(history[0].restore_status, "manual_review");
                assert!(history[0].restored_at.is_none());
                if fault != "fingerprint" {
                    assert!(history[0].restore_claim_path.is_some());
                    assert_eq!(history[0].restore_phase, "target_committed");
                    assert!(restore_requires_reconciliation(&history[0]));
                    assert_eq!(fs::read(&f.source).unwrap(), b"owned fixture");
                    assert!(!Path::new(&preview.target_path).exists());
                    assert!(restore_moves_with_persistence(
                        &f.db,
                        RestoreMovesRequest { logs: history }
                    )
                    .is_err());
                } else {
                    // A mismatch before claiming leaves the object at Destination.
                    assert_eq!(history[0].restore_phase, "manual_review");
                    assert!(!f.source.exists());
                    assert_eq!(fs::read(&preview.target_path).unwrap(), b"owned fixture");
                }
            }
            drop(conn);
            f.finish();
        }
    }
}

fn ordinary_restore_move(f: &Fixture) -> OperationLogDto {
    let result = execute_moves_with_persistence(
        &f.db,
        ExecuteMovesRequest {
            operations: vec![OperationPreviewRequest {
                id: "portable-restore".into(),
                file_id: f.id.clone(),
                operation_type: "move".into(),
                source_path: normalize_path(&f.source),
                target_path: normalize_path(&f.root.join("moved.txt")),
                old_name: "original.txt".into(),
                new_name: "moved.txt".into(),
                is_executable: Some(true),
            }],
        },
    )
    .unwrap();
    let log = result.logs.into_iter().next().unwrap();
    assert_eq!(log.status, "success", "{log:?}");
    assert!(log.can_restore);
    log
}

fn reopen_restore_fixture(mut f: Fixture) -> (Fixture, OperationLogDto) {
    drop(f.db);
    f.db = Database::open(f.root.join("fixture.sqlite3")).unwrap();
    assert_eq!(reconcile_pending_operation_journal(&f.db).unwrap(), 1);
    assert_eq!(reconcile_pending_operation_journal(&f.db).unwrap(), 0);
    let history = f.db.get_operation_logs(None).unwrap().remove(0);
    (f, history)
}

#[test]
fn restore_publication_copy_commit_on_one_volume_needs_the_live_receipt() {
    use crate::fs_safety::{AtomicMoveMethod, FileOperationEvent};

    for interrupt in ["none", "completed", "published"] {
        let mut f = Fixture::unindexed();
        let mut log = ordinary_restore_move(&f);
        let from = PathBuf::from(&log.path_after);
        let expected = expected_restore_identity_from_log(&log).unwrap();
        let claim_path = plan_restore_claim_path(&from, &log.id).unwrap();
        log.restore_claim_path = Some(normalize_path(&claim_path));
        log.restore_claim_platform_volume_id = expected.platform_volume_id.clone();
        log.restore_claim_platform_file_id = expected.platform_file_id.clone();
        log.restore_claim_full_hash = expected.full_hash.clone();
        log.restore_claim_created_at = Some(current_timestamp_ms().to_string());
        log.restore_status = "pending".into();
        log.restore_phase = "prepared".into();
        f.db.prepare_operation_restores(std::slice::from_ref(&log))
            .unwrap();
        let mut changed = log.clone();
        changed.restore_claim_platform_file_id = Some("different".into());
        assert!(f.db.update_operation_restore_phase(&changed).is_err());

        // Call the same copy primitive selected for LocalPortable, bypassing
        // only volume selection. The observer receives a real staged receipt.
        let mut publications = Vec::new();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut observer = |event| {
                match event {
                    FileOperationEvent::Published(receipt) => {
                        publications.push(*receipt);
                        if interrupt == "published" {
                            panic!("interrupt after publication");
                        }
                    }
                    FileOperationEvent::Phase(phase) => {
                        log.restore_phase = phase;
                        f.db.update_operation_restore_phase(&log).unwrap();
                        if interrupt == "completed" && log.restore_phase == "completed" {
                            panic!("interrupt before restore finalization");
                        }
                    }
                    _ => {}
                }
                Ok(())
            };
            #[cfg(windows)]
            {
                use crate::fs_safety::{claim_source_at, copy_commit, VerifiedDirectory};
                let mut claim =
                    claim_source_at(&from, &expected, &claim_path, "restore", None).unwrap();
                let parent = VerifiedDirectory::open_existing(f.source.parent().unwrap()).unwrap();
                copy_commit::copy_commit_claim(
                    &mut claim,
                    parent,
                    f.source.file_name().unwrap(),
                    None,
                    Some(&mut observer),
                )
                .unwrap();
            }
            #[cfg(target_os = "macos")]
            crate::platform::macos::copy::copy_commit_source_stable(
                &from,
                &f.source,
                Some(&expected),
                Some(&claim_path),
                None,
                Some(&mut observer),
                true,
                None,
                None,
            )
            .unwrap();
        }));
        assert_eq!(result.is_err(), interrupt != "none");
        assert_eq!(publications.len(), 1);
        let receipt = &publications[0];
        assert_eq!(receipt.method, AtomicMoveMethod::CrossVolumeCopyCommit);
        assert_eq!(
            receipt.identity.platform_volume_id,
            expected.platform_volume_id
        );
        assert_ne!(receipt.identity.platform_file_id, expected.platform_file_id);
        assert_eq!(fs::read(&f.source).unwrap(), b"owned fixture");
        if interrupt == "none" {
            log.restore_status = "restored".into();
            log.restored_at = Some(current_timestamp_ms().to_string());
            log.can_restore = false;
            log.can_undo = false;
            assert!(operation_restore_final_identity_check(&log).is_err());
            f.db.finalize_restore_with_publications(&log, Some(&publications))
                .unwrap();
            let history = f.db.get_operation_logs(None).unwrap().remove(0);
            assert_eq!(history.restore_status, "restored");
            assert!(history.restore_claim_path.is_none());
            assert!(!from.exists() && !claim_path.exists());
        } else {
            if interrupt == "published" {
                #[cfg(windows)]
                {
                    assert_eq!(fs::read(&claim_path).unwrap(), b"owned fixture");
                    fs::write(&from, b"independent occupant").unwrap();
                }
                #[cfg(target_os = "macos")]
                assert_eq!(fs::read(&from).unwrap(), b"owned fixture");
            } else {
                assert_eq!(log.restore_phase, "completed");
                assert!(!from.exists() && !claim_path.exists());
            }
            drop(publications);
            let history;
            (f, history) = reopen_restore_fixture(f);
            assert_eq!(history.restore_status, "manual_review", "{history:?}");
            assert!(history.restored_at.is_none() && !history.can_restore);
            assert_eq!(history.restore_claim_path, log.restore_claim_path);
            assert_eq!(
                history.restore_claim_platform_file_id,
                expected.platform_file_id
            );
            assert_eq!(fs::read(&f.source).unwrap(), b"owned fixture");
            if interrupt == "published" {
                #[cfg(windows)]
                {
                    assert_eq!(fs::read(&claim_path).unwrap(), b"owned fixture");
                    assert_eq!(fs::read(&from).unwrap(), b"independent occupant");
                }
                #[cfg(target_os = "macos")]
                assert_eq!(fs::read(&from).unwrap(), b"owned fixture");
            }
        }
        f.finish();
    }
}

#[test]
fn restore_publication_restart_binds_forward_copy_and_refuses_legacy_guesses() {
    for variant in [
        "continuity",
        "stale_original",
        "missing_target_id",
        "missing_volume",
    ] {
        let f = Fixture::unindexed();
        let mut log = ordinary_restore_move(&f);
        let from = Path::new(&log.path_after);
        let saved = f.root.join("saved-original");
        let stage = f.root.join("stage");
        // A forward copy on one volume publishes an independent object.
        // Capture its proof before publication and retain the old inode.
        fs::rename(from, &saved).unwrap();
        fs::copy(&saved, &stage).unwrap();
        let published = crate::fs_safety::capture_identity(&stage, None).unwrap();
        assert_eq!(published.platform_volume_id, log.source_platform_volume_id);
        assert_ne!(published.platform_file_id, log.source_platform_file_id);
        log.target_platform_file_id = published.platform_file_id;
        log.target_platform_volume_id = published.platform_volume_id;
        log.target_full_hash = published.full_hash;
        fs::rename(&stage, from).unwrap();
        match variant {
            "missing_target_id" => log.target_platform_file_id = None,
            "missing_volume" => log.target_platform_volume_id = None,
            _ => {}
        }
        f.db.save_operation_logs(&log.batch_id, std::slice::from_ref(&log))
            .unwrap();
        f.db.mark_operation_restores_pending(std::slice::from_ref(&log.id))
            .unwrap();
        if matches!(variant, "stale_original" | "missing_target_id") {
            fs::rename(from, &stage).unwrap();
            fs::rename(&saved, &f.source).unwrap();
        } else {
            fs::rename(from, &f.source).unwrap();
        }
        let (f, history) = reopen_restore_fixture(f);
        assert_eq!(fs::read(&f.source).unwrap(), b"owned fixture");
        if variant == "continuity" {
            assert_eq!(history.restore_status, "restored", "{history:?}");
            assert!(history.restored_at.is_some());
        } else {
            assert_eq!(
                history.restore_status, "manual_review",
                "{variant}: {history:?}"
            );
            assert!(history.restored_at.is_none() && !history.can_restore);
        }
        assert_eq!(
            fs::read(if stage.exists() { stage } else { saved }).unwrap(),
            b"owned fixture"
        );
        f.finish();
    }
}

#[cfg(windows)]
#[test]
fn restore_publication_error_keeps_the_active_journal_claim() {
    use crate::fs_safety::atomic_move::test_faults::{self, AtomicFaultPoint};

    let _serial = test_faults::lock();
    for (fault, phase) in [
        (AtomicFaultPoint::TargetDurability, "target_committed"),
        (AtomicFaultPoint::SourceCleanup, "source_cleanup_pending"),
    ] {
        let f = Fixture::unindexed();
        let log = ordinary_restore_move(&f);
        test_faults::set_fault(Some(fault));
        let result = restore_moves_with_persistence(
            &f.db,
            RestoreMovesRequest {
                logs: vec![log.clone()],
            },
        );
        test_faults::set_fault(None);
        let result = result.unwrap();
        assert_eq!((result.restored, result.failed), (0, 1));
        let history = f.db.get_operation_logs(None).unwrap().remove(0);
        assert_eq!(history.restore_status, "manual_review", "{history:?}");
        assert_eq!(history.restore_phase, phase);
        assert!(history.restore_claim_path.is_some());
        assert_eq!(
            history.restore_claim_path,
            result.logs[0].restore_claim_path
        );
        assert_eq!(
            history.restore_claim_platform_file_id,
            log.target_platform_file_id
        );
        assert_eq!(
            history.restore_claim_platform_volume_id,
            log.target_platform_volume_id
        );
        assert_eq!(history.restore_claim_full_hash, log.target_full_hash);
        assert!(!history.can_restore && history.restored_at.is_none());
        assert_eq!(reconcile_pending_operation_journal(&f.db).unwrap(), 0);
        assert_eq!(fs::read(&f.source).unwrap(), b"owned fixture");
        assert!(!Path::new(&log.path_after).exists());
        f.finish();
    }
}
