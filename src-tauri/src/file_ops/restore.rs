use super::manual_transfer::{make_operation, TransferAction};
use super::*;

#[cfg(any(test, feature = "native-qa", target_os = "macos"))]
pub fn restore_moves_with_persistence(
    db: &Database,
    request: RestoreMovesRequest,
) -> Result<RestoreMovesResult, String> {
    restore_moves_with_persistence_with_progress(
        db,
        request,
        Arc::new(AtomicBool::new(false)),
        &NoopOperationProgressEmitter,
    )
}

#[cfg(any(test, feature = "native-qa", target_os = "macos"))]
pub(crate) fn restore_moves_with_persistence_with_progress(
    db: &Database,
    request: RestoreMovesRequest,
    cancel_flag: Arc<AtomicBool>,
    emitter: &impl OperationProgressEmitter,
) -> Result<RestoreMovesResult, String> {
    restore_moves_with_persistence_with_app_data(db, request, cancel_flag, emitter, None)
}

pub(crate) fn restore_moves_with_persistence_with_app_data(
    db: &Database,
    request: RestoreMovesRequest,
    cancel_flag: Arc<AtomicBool>,
    emitter: &impl OperationProgressEmitter,
    app_data_dir: Option<PathBuf>,
) -> Result<RestoreMovesResult, String> {
    crate::fs_safety::platform_support::ensure_supported_file_mutation()
        .map_err(|error| error.to_string())?;
    if request.logs.iter().any(restore_requires_reconciliation) {
        return Err(
            "restore_pending_reconciliation: an active restore journal requires startup reconciliation before retrying."
                .to_string(),
        );
    }
    let mut prepared_logs = Vec::with_capacity(request.logs.len());
    let restore_claim_created_at = current_timestamp_ms().to_string();
    for log in &request.logs {
        let source = Path::new(&log.path_after);
        let claim_path = plan_restore_claim_path(source, &log.id)
            .map_err(|error| format!("cannot plan restore claim for {}: {error}", log.id))?;
        let expected_identity = expected_restore_identity_from_log(log).ok_or_else(|| {
            format!(
                "cannot prepare restore claim for {}: restore identity is incomplete",
                log.id
            )
        })?;
        let mut prepared = log.clone();
        prepared.restore_status = "pending".to_string();
        prepared.restore_phase = "prepared".to_string();
        prepared.restore_error = None;
        prepared.restore_claim_path = Some(normalize_path(&claim_path));
        prepared.restore_claim_created_at = Some(restore_claim_created_at.clone());
        prepared.restore_claim_platform_file_id = expected_identity.platform_file_id.clone();
        prepared.restore_claim_platform_volume_id = expected_identity.platform_volume_id.clone();
        prepared.restore_claim_full_hash = expected_identity.full_hash.clone();
        prepared_logs.push(prepared);
    }
    db.prepare_operation_restores(&prepared_logs)
        .map_err(|error| format!("failed to persist restore journal before execution: {error}"))?;
    #[cfg(any(test, feature = "native-qa"))]
    if take_operation_test_fault(OperationTestFaultPoint::AfterRestoreJournalPreparedBeforeClaim) {
        panic!("AfterRestoreJournalPreparedBeforeClaim");
    }
    let mut restored = 0_usize;
    let mut failed = 0_usize;
    let batch_id = restore_progress_batch_id(&request.logs);
    let total = request.logs.len() as u64;
    let mut progress = OperationProgressBuffer::new("restore", batch_id.clone(), total);
    let mut logs = Vec::with_capacity(request.logs.len());
    for (index, log) in prepared_logs.iter().enumerate() {
        #[cfg(test)]
        let _sample = super::rename_probe::item(index);
        let mut phase_log = log.clone();
        let mut publications = Vec::with_capacity(2);
        let mut phase_observer =
            |event: crate::fs_safety::FileOperationEvent| {
                let phase = match event {
                    crate::fs_safety::FileOperationEvent::ReplacementPrepared { .. } => {
                        return Err(crate::fs_safety::AtomicMoveError::UnsafePath)
                    }
                    #[cfg(windows)]
                    crate::fs_safety::FileOperationEvent::CopySession(_) => return Ok(()),
                    #[cfg(windows)]
                    crate::fs_safety::FileOperationEvent::DurableRange(_) => {
                        return Err(crate::fs_safety::AtomicMoveError::UnsafePath)
                    }
                    crate::fs_safety::FileOperationEvent::Published(receipt) => {
                        if publications.len() == 2 {
                            return Err(
                                crate::fs_safety::AtomicMoveError::TargetCommittedIdentityMismatch,
                            );
                        }
                        publications.push(*receipt);
                        return Ok(());
                    }
                    crate::fs_safety::FileOperationEvent::Phase(phase) => phase,
                    crate::fs_safety::FileOperationEvent::Progress(progress) => {
                        emitter.emit_progress(OperationProgressPayload {
                            kind: "restore".to_string(),
                            batch_id: batch_id.clone(),
                            processed: index as u64,
                            total,
                            current_path: progress.current_path,
                            phase: Some(progress.stage),
                            processed_items: Some(progress.processed_items),
                            total_items: progress.total_items,
                            processed_bytes: Some(progress.processed_bytes),
                            total_bytes: progress.total_bytes,
                        });
                        return Ok(());
                    }
                };
                phase_log.restore_phase = phase.to_string();
                phase_log.restore_status = "pending".to_string();
                phase_log.restore_error = None;
                // A phase may precede publication verification. Keep the forward
                // tree and the planned claim intact for restart reconciliation.
                db.update_operation_restore_phase(&phase_log)
                    .map_err(|error| {
                        if matches!(
                            phase.as_str(),
                            "target_committed" | "source_cleanup_pending" | "completed"
                        ) {
                            crate::fs_safety::AtomicMoveError::TargetCommittedDurabilityUnknown
                        } else {
                            crate::fs_safety::AtomicMoveError::SourceClaimRecoveryRequired(format!(
                                "restore journal phase persistence failed: {error}"
                            ))
                        }
                    })?;
                #[cfg(any(test, feature = "native-qa"))]
            match phase.as_str() {
                "source_claimed"
                    if take_operation_test_fault(
                        OperationTestFaultPoint::AfterRestoreSourceClaimedBeforeTargetCommit,
                    ) => panic!("AfterRestoreSourceClaimedBeforeTargetCommit"),
                "target_committed"
                    if take_operation_test_fault(
                        OperationTestFaultPoint::AfterRestoreTargetCommittedBeforeFinalPersist,
                    ) => panic!("AfterRestoreTargetCommittedBeforeFinalPersist"),
                "completed"
                    if take_operation_test_fault(
                        OperationTestFaultPoint::AfterRestoreCompletedPhaseBeforeFinalTransaction,
                    ) => panic!("AfterRestoreCompletedPhaseBeforeFinalTransaction"),
                _ => {}
            }
                emitter.emit_progress(OperationProgressPayload {
                    kind: "restore".to_string(),
                    batch_id: batch_id.clone(),
                    processed: index as u64,
                    total,
                    current_path: log.path_after.clone(),
                    phase: Some(phase),
                    processed_items: None,
                    total_items: None,
                    processed_bytes: None,
                    total_bytes: None,
                });
                Ok(())
            };
        #[cfg(test)]
        let _probe_filesystem =
            crate::file_ops::rename_probe::span(crate::file_ops::rename_probe::Phase::Filesystem);
        let mut result = if is_operation_cancelled(&cancel_flag) {
            mark_restore_canceled(log)
        } else if is_copy_operation_log(log) {
            restore_copy_operation_with_persistence(
                db,
                log,
                app_data_dir.as_deref(),
                &cancel_flag,
                Some(&mut phase_observer),
            )
        } else {
            restore_operation_log_with_observer(
                log,
                Some(cancel_flag.as_ref()),
                Some(&mut phase_observer),
            )
        };
        #[cfg(test)]
        drop(_probe_filesystem);
        // A helper error is based on the prepared row. Preserve the observed
        // phase and claim, which may hold the only surviving object.
        if result.restore_status == "manual_review"
            && result.restore_claim_path.is_none()
            && restore_phase_requires_recovery(&phase_log.restore_phase)
        {
            // An individual leg can complete before a replacement fails.
            if phase_log.restore_phase == "completed" {
                phase_log.restore_phase = "target_committed".into();
            }
            result = mark_restore_manual_review(
                &phase_log,
                result.restore_error.unwrap_or_else(|| {
                    "restore_pending_reconciliation: preserve the active restore claim".into()
                }),
            );
        }
        let result = if result.restore_status == "restored" {
            if let Err(failure) = verify_restore_publications(&result, Some(&publications)) {
                let mut review = result;
                review.restored_at = None;
                set_restore_manual_review(
                    &mut review,
                    "target_committed",
                    failure.code,
                    failure.detail,
                );
                db.finalize_operation_restore_outcome(std::slice::from_ref(&review))
                    .map_err(|persist_error| {
                        format!("restore finalization requires reconciliation: {persist_error}")
                    })?;
                failed += 1;
                review
            } else {
                match db.finalize_restore_with_publications(&result, Some(&publications)) {
                    Ok(()) => {
                        restored += 1;
                        let mut finalized = result;
                        finalized.restore_claim_path = None;
                        finalized.restore_claim_created_at = None;
                        finalized.restore_claim_platform_file_id = None;
                        finalized.restore_claim_platform_volume_id = None;
                        finalized.restore_claim_full_hash = None;
                        finalized
                    }
                    Err(error) => {
                        let mut review = result;
                        review.restored_at = None;
                        set_restore_manual_review(
                            &mut review,
                            "target_committed",
                            crate::recovery::RecoveryErrorCode::TargetCommittedDurabilityUnknown,
                            format!(
                                "restore filesystem commit succeeded but final journal transaction failed: {error}; do not auto retry"
                            ),
                        );
                        db.finalize_operation_restore_outcome(std::slice::from_ref(&review))
                            .map_err(|persist_error| {
                                format!(
                                    "restore finalization requires reconciliation: {persist_error}"
                                )
                            })?;
                        failed += 1;
                        review
                    }
                }
            }
        } else {
            if matches!(result.restore_status.as_str(), "failed" | "manual_review") {
                failed += 1;
            }
            db.finalize_operation_restore_outcome(std::slice::from_ref(&result))
                .map_err(|error| {
                    format!("restore outcome transaction failed; reconciliation required: {error}")
                })?;
            result
        };
        progress.record(emitter, (index + 1) as u64, log.path_after.clone());
        logs.push(result);
    }
    Ok(RestoreMovesResult {
        logs,
        restored,
        failed,
    })
}

pub(crate) fn restore_requires_reconciliation(log: &OperationLogDto) -> bool {
    (log.restore_status == "pending" && log.restore_phase != "prepared")
        || (log.restore_status == "manual_review"
            && restore_phase_requires_recovery(&log.restore_phase))
}

#[cfg(all(test, windows))]
pub fn restore_moves_core(request: RestoreMovesRequest) -> RestoreMovesResult {
    restore_moves_core_with_progress(
        request,
        Arc::new(AtomicBool::new(false)),
        &NoopOperationProgressEmitter,
    )
}

#[cfg(all(test, windows))]
pub fn restore_moves_core_with_progress(
    request: RestoreMovesRequest,
    cancel_flag: Arc<AtomicBool>,
    emitter: &impl OperationProgressEmitter,
) -> RestoreMovesResult {
    let mut restored = 0_usize;
    let mut failed = 0_usize;
    let batch_id = restore_progress_batch_id(&request.logs);
    let total = request.logs.len() as u64;
    let mut progress = OperationProgressBuffer::new("restore", batch_id, total);
    let mut logs = Vec::with_capacity(request.logs.len());

    for (index, log) in request.logs.iter().enumerate() {
        let result = if is_operation_cancelled(&cancel_flag) {
            mark_restore_canceled(log)
        } else {
            restore_operation_log(log, Some(cancel_flag.as_ref()))
        };
        if result.restore_status == "restored" {
            restored += 1;
        } else if matches!(result.restore_status.as_str(), "failed" | "manual_review") {
            failed += 1;
        }
        let current_path = log.path_after.clone();
        logs.push(result);
        progress.record(emitter, (index + 1) as u64, current_path);
    }

    RestoreMovesResult {
        logs,
        restored,
        failed,
    }
}

#[cfg(all(test, windows))]
pub(crate) fn restore_operation_log(
    log: &OperationLogDto,
    cancel_flag: Option<&AtomicBool>,
) -> OperationLogDto {
    restore_operation_log_with_observer(log, cancel_flag, None)
}

pub(crate) fn restore_operation_log_with_observer(
    log: &OperationLogDto,
    cancel_flag: Option<&AtomicBool>,
    phase_observer: Option<&mut crate::fs_safety::PhaseObserver<'_>>,
) -> OperationLogDto {
    if log.operation_type == "move_to_system_trash"
        || log.operation_type == "move_to_trash" && log.path_after == "Recycle Bin"
    {
        return mark_restore_unavailable(log, "Restore from system trash.");
    }
    if log.status != "success" {
        return mark_restore_unavailable(log, "Only successful operations can be restored.");
    }
    if is_copy_operation_log(log) {
        return mark_restore_unavailable(
            log,
            "Copy Undo requires the persisted Safe Trash restore path.",
        );
    }
    if !log.can_restore || log.restore_status == "restored" {
        return mark_restore_unavailable(log, "This operation is no longer restorable.");
    }
    if restore_requires_reconciliation(log) {
        return mark_restore_manual_review(
            log,
            "restore_pending_reconciliation: this restore has an active claim or committed-target phase; do not auto retry.",
        );
    }
    if log.path_before.trim().is_empty() || log.path_after.trim().is_empty() {
        return mark_restore_failed(log, "Restore metadata is incomplete.");
    }
    if restore_source_binding(log).is_none() {
        return mark_restore_manual_review(
            log,
            "restore_source_identity_unreadable: the journal cannot bind the restore source to a physical object.",
        );
    }
    if let Err(error) = verify_directory_restore_tree(log, Path::new(&log.path_after)) {
        return mark_restore_manual_review(log, error);
    }
    if let Err(failure) = operation_restore_identity_result(log, Path::new(&log.path_after)) {
        return mark_restore_manual_review(log, failure.message());
    }
    if log.operation_type == "replace" {
        return restore_replacement_operation_log_with_observer(log, cancel_flag, phase_observer);
    }

    let restore_directory_move = log.operation_type == "move"
        && std::fs::symlink_metadata(&log.path_after).is_ok_and(|metadata| metadata.is_dir());
    let source_result = if matches!(log.operation_type.as_str(), "rename" | "move_to_trash")
        || restore_directory_move
    {
        validate_namespace_entry_path(&PathBuf::from(&log.path_after))
    } else {
        validate_source_path(&PathBuf::from(&log.path_after))
    };
    let source = match source_result {
        Ok(path) => path,
        Err(error) => return mark_restore_failed(log, error),
    };
    let restore_claim_path = match log.restore_claim_path.as_deref() {
        Some(path) => PathBuf::from(path),
        None => match plan_restore_claim_path(&source, &log.id) {
            Ok(path) => path,
            Err(error) => return mark_restore_failed(log, error),
        },
    };
    if let Err(error) = validate_restore_claim_path(&source, &restore_claim_path) {
        return mark_restore_manual_review(log, format!("claim_identity_mismatch: {error}"));
    }
    let target = match super::validation::validate_operation_target(
        Path::new(&log.path_before),
        false,
        (log.operation_type == "rename").then_some(source.as_path()),
    ) {
        Ok(path) => path,
        Err(error) => return mark_restore_failed(log, error),
    };

    if let Err(error) = ensure_general_file_operation_allowed(&source) {
        return mark_restore_failed(log, error);
    }
    if let Err(error) = ensure_general_file_operation_allowed(&target) {
        return mark_restore_failed(log, error);
    }
    let expected_identity = expected_restore_identity_from_log(log);
    let restore_result = if restore_directory_move {
        restore_directory_move_with_identity(
            &source,
            &target,
            expected_identity.as_ref(),
            Some(&restore_claim_path),
            cancel_flag,
            phase_observer,
        )
    } else {
        move_file_no_overwrite_with_identity_for_operation(
            &source,
            &target,
            expected_identity.as_ref(),
            Some(&restore_claim_path),
            cancel_flag,
            phase_observer,
            crate::fs_safety::atomic_move::AtomicMoveOperation::Restore,
        )
    };
    if let Err(error) = restore_result {
        if error.is_cancelled() {
            return mark_restore_canceled(log);
        }
        return if error.requires_recovery() {
            mark_restore_manual_review(log, error.to_string())
        } else {
            mark_restore_failed(log, error.to_string())
        };
    }

    let mut restored = log.clone();
    if restore_directory_move {
        // An observation for the live result only. This never replaces the
        // journal's forward proof and cannot authorize a recovered restore.
        let tree = match crate::file_ops::manual_transfer::directory_tree_snapshot(&target)
            .and_then(|tree| {
                crate::file_ops::manual_transfer::encode_directory_tree_journal_fingerprint(
                    &tree,
                )
                .ok_or_else(|| "directory tree fingerprint encoding failed".into())
            })
        {
            Ok(tree) => tree,
            Err(error) => {
                return mark_restore_manual_review(
                    log,
                    format!(
                        "restore committed but restored directory tree proof could not be captured: {error}"
                    ),
                )
            }
        };
        restored.target_full_hash = Some(tree);
    }
    restored.can_undo = false;
    restored.can_restore = false;
    restored.restored_at = Some(current_timestamp_ms().to_string());
    restored.restore_status = "restored".to_string();
    restored.restore_error = None;
    restored.restore_phase = "completed".to_string();
    restored
}

// Each attempt has a unique prepared claim path, persisted before touching the
// copied object. Derive the linkage without using a path as object identity.
pub(crate) fn copy_undo_batch_id(log: &OperationLogDto) -> Result<String, String> {
    let claim = log
        .restore_claim_path
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or("Copy Undo has no durable attempt")?;
    let mut key = blake3::Hasher::new();
    key.update(log.id.as_bytes());
    key.update(&[0]);
    key.update(claim.as_bytes());
    Ok(format!("copy-undo-{}", key.finalize().to_hex()))
}

pub(crate) fn verify_copy_undo_child(
    log: &OperationLogDto,
    batch: &OperationLogBatchDto,
) -> Result<(), String> {
    let [child] = batch.logs.as_slice() else {
        return Err("Copy Undo requires one Safe Trash operation".into());
    };
    if !batch.is_complete
        || batch.batch_id != copy_undo_batch_id(log)?
        || child.operation_type != "move_to_trash"
        || child.status != "success"
        || child.operation_phase != "completed"
        || child.restore_status != "not_restored"
        || child.path_before != log.path_after
        || child.source_platform_volume_id.is_none()
        || child.source_platform_file_id.is_none()
        || child.source_platform_volume_id != log.source_platform_volume_id
        || child.source_platform_file_id != log.source_platform_file_id
        || child.target_platform_volume_id.is_none()
        || child.target_platform_file_id.is_none()
        || journal_target_identity_matches(child, Path::new(&child.path_after)) != Ok(true)
    {
        return Err(
            "Copy Undo could not verify its committed Safe Trash journal and object".into(),
        );
    }
    Ok(())
}

fn restore_copy_operation_with_persistence(
    db: &Database,
    log: &OperationLogDto,
    app_data_dir: Option<&Path>,
    cancel_flag: &Arc<AtomicBool>,
    mut phase_observer: Option<&mut crate::fs_safety::PhaseObserver<'_>>,
) -> OperationLogDto {
    if log.status != "success" || !log.can_restore || log.restore_status == "restored" {
        return mark_restore_unavailable(log, "This Copy operation is no longer undoable.");
    }
    if restore_requires_reconciliation(log) {
        return mark_restore_manual_review(
            log,
            "restore_pending_reconciliation: Copy Undo has an active Safe Trash transaction; inspect both operation records before retrying.",
        );
    }
    if let Err(error) = verify_directory_restore_tree(log, Path::new(&log.path_after)) {
        return mark_restore_manual_review(log, error);
    }
    if let Err(failure) = operation_restore_identity_result(log, Path::new(&log.path_after)) {
        return mark_restore_manual_review(log, failure.message());
    }
    let Some(expected_copy_identity) = expected_restore_identity_from_log(log) else {
        return mark_restore_manual_review(
            log,
            "Copy Undo identity is incomplete; the destination was preserved.",
        );
    };
    if is_operation_cancelled(cancel_flag) {
        return mark_restore_canceled(log);
    }

    let source = Path::new(&log.path_after);
    let parent = match source.parent() {
        Some(parent) => parent,
        None => return mark_restore_failed(log, "Copied target has no parent directory."),
    };
    let trash_operation = match make_operation(
        super::RECOVERY_ACTION_FILE_ID,
        source,
        parent,
        source,
        TransferAction::Trash,
    ) {
        Ok(operation) => operation,
        Err(error) => return mark_restore_failed(log, error),
    };
    if let Some(observer) = phase_observer.as_deref_mut() {
        if observer(crate::fs_safety::FileOperationEvent::Phase(
            "copying".into(),
        ))
        .is_err()
        {
            return mark_restore_manual_review(
                log,
                "Copy Undo could not persist its active phase.",
            );
        }
    }
    let child_batch = match copy_undo_batch_id(log) {
        Ok(id) => id,
        Err(error) => return mark_restore_manual_review(log, error),
    };
    let trash_result = execute_moves_with_precondition(
        db,
        ExecuteMovesRequest {
            operations: vec![trash_operation],
        },
        Arc::clone(cancel_flag),
        &NoopOperationProgressEmitter,
        app_data_dir.map(Path::to_path_buf),
        Some(child_batch.clone()),
        Some(OperationPrecondition::ExpectedIdentity(
            expected_copy_identity,
        )),
    );
    let trash_log = match trash_result {
        Ok(result) => match result.logs.into_iter().next() {
            Some(trash_log) if trash_log.status == "success" => trash_log,
            Some(trash_log) if trash_log.status == "manual_review" => {
                return mark_restore_manual_review(
                    log,
                    trash_log
                        .error_message
                        .unwrap_or_else(|| "Safe Trash needs manual review.".into()),
                )
            }
            Some(trash_log)
                if trash_log.status == "skipped" && is_operation_cancelled(cancel_flag) =>
            {
                if operation_restore_identity_matches(log, Path::new(&log.path_after)) == Ok(true) {
                    let mut canceled = log.clone();
                    canceled.restore_phase = "prepared".into();
                    return mark_restore_canceled(&canceled);
                }
                return mark_restore_manual_review(
                    log,
                    "Copy Undo was canceled, but the copied target identity could not be confirmed in place.",
                );
            }
            Some(trash_log) => {
                let mut failed = log.clone();
                if operation_restore_identity_matches(log, Path::new(&log.path_after)) == Ok(true) {
                    failed.restore_phase = "prepared".into();
                } else {
                    return mark_restore_manual_review(
                        log,
                        "Copy Undo failed and the copied target identity could not be confirmed in place.",
                    );
                }
                return mark_restore_failed(
                    &failed,
                    trash_log.error_message.unwrap_or_else(|| {
                        "Could not move the copied target to Safe Trash.".into()
                    }),
                );
            }
            None => {
                return mark_restore_manual_review(log, "Safe Trash returned no operation record.")
            }
        },
        Err(error) => {
            return mark_restore_manual_review(
                log,
                format!("Copy Undo Safe Trash outcome is uncertain: {error}"),
            )
        }
    };
    if !db.get_operation_batch(&child_batch).is_ok_and(|batch| {
        batch.is_some_and(|batch| {
            batch.logs.first().is_some_and(|row| row.id == trash_log.id)
                && verify_copy_undo_child(log, &batch).is_ok()
        })
    }) {
        return mark_restore_manual_review(
            log,
            "Copy Undo could not confirm the linked Safe Trash commit.",
        );
    }
    if let Some(observer) = phase_observer.as_deref_mut() {
        if observer(crate::fs_safety::FileOperationEvent::Phase(
            "target_committed".into(),
        ))
        .is_err()
        {
            return mark_restore_manual_review(
                log,
                "Copied target reached Safe Trash but the Copy Undo journal could not be updated.",
            );
        }
    }

    if is_copy_replacement_log(log) {
        let backup = replacement_backup_path_for_log(log);
        let backup_identity = match verified_replacement_backup_identity(log, &backup) {
            Ok(identity) => identity,
            Err(failure) => return mark_restore_manual_review(log, failure.message()),
        };
        if std::fs::symlink_metadata(&log.path_after).is_ok() {
            return mark_restore_manual_review(
                log,
                "The old destination cannot be restored because a new item now occupies its path.",
            );
        }
        let backup_claim = match plan_restore_claim_path(&backup, &format!("{}-backup", log.id)) {
            Ok(path) => path,
            Err(error) => return mark_restore_manual_review(log, error),
        };
        if let Err(error) = validate_restore_claim_path(&backup, &backup_claim) {
            return mark_restore_manual_review(log, format!("claim_identity_mismatch: {error}"));
        }
        if let Err(error) = move_file_no_overwrite_with_identity_for_operation(
            &backup,
            Path::new(&log.path_after),
            Some(&backup_identity),
            Some(&backup_claim),
            Some(cancel_flag.as_ref()),
            phase_observer,
            crate::fs_safety::atomic_move::AtomicMoveOperation::Restore,
        ) {
            return mark_restore_manual_review(
                log,
                format!("The copied item is in Safe Trash; restoring the replaced destination needs review: {error}"),
            );
        }
    }

    let mut restored = log.clone();
    restored.can_undo = false;
    restored.can_restore = false;
    restored.restored_at = Some(current_timestamp_ms().to_string());
    restored.restore_status = "restored".to_string();
    restored.restore_error = None;
    restored.restore_phase = "completed".to_string();
    restored
}

fn verify_directory_restore_tree(log: &OperationLogDto, path: &Path) -> Result<(), String> {
    if !(super::is_directory_move_log(log) || super::is_directory_copy_log(log))
        || !std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
    {
        return Ok(());
    }
    // The target-side journal proof is authoritative for both same-volume
    // renames and cross-volume copy/verify moves. Legacy same-volume transfer
    // rows may fall back to the source snapshot embedded in their ID.
    let expected = if super::is_directory_move_log(log) {
        super::directory_move_tree_fingerprint(log)
    } else {
        crate::file_ops::manual_transfer::directory_tree_journal_fingerprint(
            log.target_full_hash.as_deref(),
        )
    };
    let Some(expected) = expected else {
        return Err("restore_directory_tree_proof_missing: the journal has no target tree proof; review it before restoring".into());
    };
    let actual = crate::file_ops::manual_transfer::directory_tree_snapshot(path)?;
    if actual == expected {
        Ok(())
    } else {
        Err("restore_directory_tree_changed: the moved directory tree no longer matches its operation snapshot; review it before restoring".into())
    }
}

fn restore_replacement_operation_log_with_observer(
    log: &OperationLogDto,
    cancel_flag: Option<&AtomicBool>,
    mut phase_observer: Option<&mut crate::fs_safety::PhaseObserver<'_>>,
) -> OperationLogDto {
    let source = match validate_source_path(&PathBuf::from(&log.path_after)) {
        Ok(path) => path,
        Err(error) => return mark_restore_failed(log, error),
    };
    let restore_claim_path = match log.restore_claim_path.as_deref() {
        Some(path) => PathBuf::from(path),
        None => match plan_restore_claim_path(&source, &log.id) {
            Ok(path) => path,
            Err(error) => return mark_restore_failed(log, error),
        },
    };
    if let Err(error) = validate_restore_claim_path(&source, &restore_claim_path) {
        return mark_restore_manual_review(log, format!("claim_identity_mismatch: {error}"));
    }
    let target = match validate_target_path(&PathBuf::from(&log.path_before)) {
        Ok(path) => path,
        Err(error) => return mark_restore_failed(log, error),
    };
    let backup = replacement_backup_path_for_log(log);
    if let Err(error) = ensure_general_file_operation_allowed(&source) {
        return mark_restore_failed(log, error);
    }
    if let Err(error) = ensure_general_file_operation_allowed(&target) {
        return mark_restore_failed(log, error);
    }
    if let Err(error) = ensure_general_file_operation_allowed(&backup) {
        return mark_restore_failed(log, error);
    }
    let backup_identity = match verified_replacement_backup_identity(log, &backup) {
        Ok(identity) => identity,
        Err(failure) => return mark_restore_manual_review(log, failure.message()),
    };
    let backup_claim_path = match plan_restore_claim_path(&backup, &format!("{}-backup", log.id)) {
        Ok(path) => path,
        Err(error) => return mark_restore_failed(log, error),
    };
    if let Err(error) = validate_restore_claim_path(&backup, &backup_claim_path) {
        return mark_restore_manual_review(log, format!("claim_identity_mismatch: {error}"));
    }

    let expected_source = expected_restore_identity_from_log(log);
    if let Err(error) = move_file_no_overwrite_with_identity_for_operation(
        &source,
        &target,
        expected_source.as_ref(),
        Some(&restore_claim_path),
        cancel_flag,
        phase_observer.as_deref_mut(),
        crate::fs_safety::atomic_move::AtomicMoveOperation::Restore,
    ) {
        if error.is_cancelled() {
            return mark_restore_canceled(log);
        }
        return if error.requires_recovery() {
            mark_restore_manual_review(log, error.to_string())
        } else {
            mark_restore_failed(log, error.to_string())
        };
    }

    // The first leg returns the new source object to its original path. The
    // retained old destination is then published back with its own fresh
    // identity claim. A failure on this second leg is deliberately manual
    // review: both the original source and the private backup remain
    // recoverable and must not be auto-retried.
    if let Err(error) = move_file_no_overwrite_with_identity_for_operation(
        &backup,
        Path::new(&log.path_after),
        Some(&backup_identity),
        Some(&backup_claim_path),
        cancel_flag,
        phase_observer,
        crate::fs_safety::atomic_move::AtomicMoveOperation::Restore,
    ) {
        if error.is_cancelled() {
            return mark_restore_manual_review(
                log,
                "restore_pending_reconciliation: replacement restore was canceled after the first filesystem commit; review both paths before retrying.",
            );
        }
        return mark_restore_manual_review(
            log,
            format!(
                "replacement restore requires reconciliation after the first filesystem commit: {error}"
            ),
        );
    }

    let mut restored = log.clone();
    restored.can_undo = false;
    restored.can_restore = false;
    restored.restored_at = Some(current_timestamp_ms().to_string());
    restored.restore_status = "restored".to_string();
    restored.restore_error = None;
    restored.restore_phase = "completed".to_string();
    restored
}

pub(crate) fn validate_restore_claim_path(source: &Path, claim: &Path) -> Result<(), String> {
    if !claim.is_absolute() {
        return Err("restore claim path must be absolute".to_string());
    }
    let claim_name = claim
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| "restore claim path has no valid file name".to_string())?;
    #[cfg(target_os = "macos")]
    if ![
        ".fylura-claim-",
        ".zen-canvas-claim-",
        ".fylura-replace-",
        ".zen-canvas-replace-",
    ]
    .iter()
    .any(|prefix| claim_name.starts_with(prefix))
    {
        return Err("restore claim path is outside the claim namespace".to_string());
    }
    let source_parent = source
        .parent()
        .ok_or_else(|| "restore source has no parent".to_string())?;
    #[cfg(target_os = "macos")]
    {
        use std::path::Component;

        let source_parent = source_parent
            .canonicalize()
            .map_err(|error| format!("restore source parent is unavailable: {error}"))?;
        let relative = claim.strip_prefix(&source_parent).map_err(|_| {
            "restore claim path is not inside the source private namespace".to_string()
        })?;
        let mut components = relative.components();
        let Component::Normal(root) = components
            .next()
            .ok_or_else(|| "restore claim path has no private retirement root".to_string())?
        else {
            return Err("restore claim path has an invalid retirement root".to_string());
        };
        let Component::Normal(session) = components
            .next()
            .ok_or_else(|| "restore claim path has no private retirement session".to_string())?
        else {
            return Err("restore claim path has an invalid retirement session".to_string());
        };
        let Component::Normal(_claim) = components
            .next()
            .ok_or_else(|| "restore claim path has no private claim entry".to_string())?
        else {
            return Err("restore claim path has an invalid claim entry".to_string());
        };
        if components.next().is_some()
            || (root != std::ffi::OsStr::new(".fylura-retirement")
                && root != std::ffi::OsStr::new(".zen-canvas-retirement"))
            || session.is_empty()
        {
            return Err(
                "restore claim path is outside the private retirement namespace".to_string(),
            );
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    if !claim_name.starts_with(".fylura-claim-") && !claim_name.starts_with(".zen-canvas-claim-") {
        return Err("restore claim path is outside the claim namespace".to_string());
    }
    #[cfg(not(target_os = "macos"))]
    {
        let claim_parent = claim
            .parent()
            .ok_or_else(|| "restore claim has no parent".to_string())?
            .canonicalize()
            .map_err(|error| format!("restore claim parent is unavailable: {error}"))?;
        if normalize_path(&claim_parent) != normalize_path(source_parent) {
            return Err("restore claim path is not adjacent to the restore source".to_string());
        }
        Ok(())
    }
}

pub(crate) fn plan_restore_claim_path(
    source: &Path,
    operation_id: &str,
) -> Result<PathBuf, String> {
    if let Ok(path) = crate::fs_safety::source_claim::planned_claim_path(source, operation_id) {
        return Ok(path);
    }
    let parent = source
        .parent()
        .filter(|path| path.is_absolute())
        .ok_or_else(|| "restore source has no absolute parent".to_string())?;
    #[cfg(target_os = "macos")]
    let fallback = {
        // A batch can restore an outer directory before an item whose Safe
        // Trash parent is inside that directory. Plan the inner claim now,
        // while its parent is still absent, in the same private namespace
        // that SourceClaim will create when that item is restored.
        let claim_name = format!(".fylura-claim-{}", uuid::Uuid::new_v4());
        parent
            .join(".fylura-retirement")
            .join(uuid::Uuid::new_v4().to_string())
            .join(claim_name)
    };
    #[cfg(not(target_os = "macos"))]
    let fallback = parent.join(format!(".fylura-claim-{}", uuid::Uuid::new_v4()));
    Ok(fallback)
}

pub(crate) fn mark_restore_failed(
    log: &OperationLogDto,
    error: impl Into<String>,
) -> OperationLogDto {
    let mut failed = log.clone();
    failed.restore_status = "failed".to_string();
    failed.restore_error = Some(error.into());
    if !restore_phase_requires_recovery(&failed.restore_phase) {
        failed.restore_phase = "rolled_back".to_string();
        clear_restore_claim(&mut failed);
    }
    failed
}

pub(crate) fn mark_restore_canceled(log: &OperationLogDto) -> OperationLogDto {
    let mut canceled = log.clone();
    if restore_phase_requires_recovery(&canceled.restore_phase) {
        return mark_restore_manual_review(
            log,
            "restore_pending_reconciliation: restore cancellation occurred after the source claim boundary; do not auto retry.",
        );
    }
    canceled.restore_status = "canceled".to_string();
    canceled.restore_error = None;
    canceled.restore_phase = "rolled_back".to_string();
    clear_restore_claim(&mut canceled);
    canceled
}

pub(crate) fn mark_restore_unavailable(
    log: &OperationLogDto,
    reason: impl Into<String>,
) -> OperationLogDto {
    let mut unavailable = log.clone();
    unavailable.can_undo = false;
    unavailable.can_restore = false;
    unavailable.restore_status = "unavailable".to_string();
    unavailable.restore_error = Some(reason.into());
    unavailable
}

pub(crate) fn restore_progress_batch_id(_logs: &[OperationLogDto]) -> String {
    new_job_id("restore-batch")
}

pub(crate) fn is_operation_cancelled(cancel_flag: &Arc<AtomicBool>) -> bool {
    cancel_flag.load(Ordering::Relaxed)
}

pub(crate) fn mark_restore_manual_review(
    log: &OperationLogDto,
    error: impl Into<String>,
) -> OperationLogDto {
    let mut review = log.clone();
    let active = restore_phase_requires_recovery(&review.restore_phase);
    review.status = "manual_review".to_string();
    review.can_undo = false;
    review.can_restore = false;
    review.restore_status = "manual_review".to_string();
    if !active {
        review.restore_phase = "manual_review".to_string();
        clear_restore_claim(&mut review);
    }
    review.restore_error = Some(error.into());
    review
}

pub(crate) fn set_restore_manual_review(
    log: &mut OperationLogDto,
    phase: &str,
    code: crate::recovery::RecoveryErrorCode,
    detail: impl Into<String>,
) {
    log.status = "manual_review".to_string();
    log.can_undo = false;
    log.can_restore = false;
    log.restore_status = "manual_review".to_string();
    log.restore_phase = phase.to_string();
    log.restore_error = Some(crate::recovery::format_recovery_message(
        code,
        &detail.into(),
    ));
}
pub(crate) fn restore_phase_requires_recovery(phase: &str) -> bool {
    matches!(
        phase,
        "source_claimed" | "copying" | "target_committed" | "source_cleanup_pending" | "completed"
    )
}

pub(crate) fn clear_restore_claim(log: &mut OperationLogDto) {
    log.restore_claim_path = None;
    log.restore_claim_created_at = None;
    log.restore_claim_platform_file_id = None;
    log.restore_claim_platform_volume_id = None;
    log.restore_claim_full_hash = None;
}
