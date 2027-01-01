use super::*;

use std::cell::RefCell;

#[derive(Debug, Clone)]
struct ActualOperationPaths {
    source: PathBuf,
    target: PathBuf,
    claim: Option<PathBuf>,
}

fn update_operation_log_with_actual_paths(
    log: &mut OperationLogDto,
    operation_type: &str,
    paths: &ActualOperationPaths,
) {
    let source = normalize_path(&paths.source);
    let copy_replacement = matches!(operation_type, "copy_replace" | "duplicate_replace");
    if !copy_replacement {
        log.source_path = source.clone();
    }
    log.path_before = source;
    log.name_before = paths
        .source
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(&log.name_before)
        .to_string();
    log.old_name = log.name_before.clone();

    if operation_type != "permanent_delete" {
        let target = normalize_path(&paths.target);
        log.target_path = target.clone();
        log.path_after = target;
        log.name_after = paths
            .target
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(&log.name_after)
            .to_string();
        log.new_name = log.name_after.clone();
    }
    if let Some(claim) = paths.claim.as_deref() {
        log.source_claim_path = Some(normalize_path(claim));
    }
}

pub(crate) fn execute_moves_with_persistence_with_progress_and_app_data(
    db: &Database,
    request: ExecuteMovesRequest,
    cancel_flag: Arc<AtomicBool>,
    emitter: &impl OperationProgressEmitter,
    app_data_dir: Option<PathBuf>,
    caller_batch_id: Option<String>,
) -> Result<ExecuteMovesResult, String> {
    execute_moves_with_precondition(
        db,
        request,
        cancel_flag,
        emitter,
        app_data_dir,
        caller_batch_id,
        None,
    )
}

pub(crate) enum OperationPrecondition<'a> {
    ImageCopy(
        &'a crate::file_workspace::integration::FileWorkspaceRuntime,
        &'a manual_transfer::image_copy::Plan,
    ),
    #[cfg(windows)]
    ContinueCopy(&'a OperationLogDto, bool),
    #[cfg(windows)]
    StreamCopy,
    ExpectedIdentity(crate::fs_safety::ExpectedFileIdentity),
    TreeSync(&'a manual_transfer::tree_sync::Step),
    Duplicate(&'a crate::dedupe::review::DuplicateReview),
}

pub(crate) fn execute_moves_with_precondition(
    db: &Database,
    request: ExecuteMovesRequest,
    cancel_flag: Arc<AtomicBool>,
    emitter: &impl OperationProgressEmitter,
    app_data_dir: Option<PathBuf>,
    caller_batch_id: Option<String>,
    precondition: Option<OperationPrecondition<'_>>,
) -> Result<ExecuteMovesResult, String> {
    crate::fs_safety::platform_support::ensure_supported_file_mutation()
        .map_err(|error| error.to_string())?;
    let mut tree_step = None;
    #[cfg(windows)]
    let mut continuation = None;
    #[cfg(windows)]
    let enable_range = matches!(
        &precondition,
        Some(OperationPrecondition::ContinueCopy(..) | OperationPrecondition::StreamCopy)
    );
    let mut image_copy = None;
    let (duplicate_review, expected_identity) = match precondition {
        Some(OperationPrecondition::ImageCopy(runtime, plan)) => {
            let [op] = request.operations.as_slice() else {
                return Err("image_copy_invalid".into());
            };
            if op.operation_type != "create_file" || plan.operation_id != op.id {
                return Err("image_copy_invalid".into());
            }
            image_copy = Some((runtime, plan));
            (None, None)
        }
        #[cfg(windows)]
        Some(OperationPrecondition::StreamCopy) => (None, None),
        #[cfg(windows)]
        Some(OperationPrecondition::ContinueCopy(prior, restart)) => {
            let [op] = request.operations.as_slice() else {
                return Err("transfer_reference_expired".into());
            };
            if op.operation_type != "copy"
                || prior.path_after != op.target_path
                || prior.path_before != op.source_path
                || prior.source_full_hash.is_none()
                || !prior
                    .target_full_hash
                    .as_deref()
                    .is_some_and(|h| h.starts_with("copy-range-v1:"))
                || !super::recovery::journal_identity_matches(prior, Path::new(&op.source_path))
                    .unwrap_or(false)
            {
                return Err("transfer_retry_source_changed".into());
            }
            continuation = Some((prior, restart));
            (None, None)
        }
        Some(OperationPrecondition::TreeSync(step)) => {
            tree_step = Some(step);
            (None, None)
        }
        Some(OperationPrecondition::Duplicate(review)) => {
            // Only the single-transfer Safe Trash dispatch performs the late pair check.
            let [op] = request.operations.as_slice() else {
                return Err("duplicate_review_stale".into());
            };
            if !op.id.starts_with("op-transfer-") || op.operation_type != "move_to_trash" {
                return Err("duplicate_review_stale".into());
            }
            (Some((db, review)), None)
        }
        Some(OperationPrecondition::ExpectedIdentity(identity)) => (None, Some(identity)),
        None => (None, None),
    };
    let operations = request.operations.clone();
    let batch_id = caller_batch_id.unwrap_or_else(|| new_job_id("operation-batch"));
    let created_at = current_timestamp_ms().to_string();
    let mut prepared_operations =
        persist_pending_operation_journal(db, &request, &batch_id, &created_at)?;
    if let Some(step) = tree_step {
        step.fence(db, &batch_id)?;
    }
    #[cfg(windows)]
    if let Some((prior, restart)) = continuation {
        let prepared = prepared_operations
            .get_mut(&operations[0].id)
            .ok_or("operation_preview_stale")?;
        let log = &mut prepared.journal_log;
        if log.source_full_hash != prior.source_full_hash
            || log.source_platform_file_id != prior.source_platform_file_id
            || log.source_platform_volume_id != prior.source_platform_volume_id
            || log.source_modified_ns != prior.source_modified_ns
            || !db
                .claim_copy_range(prior, log, restart)
                .map_err(|_| "transfer_reference_expired")?
        {
            log.status = "manual_review".into();
            log.operation_phase = "manual_review".into();
            db.save_operation_logs(&batch_id, std::slice::from_ref(log))
                .map_err(|e| e.to_string())?;
            return Err("transfer_reference_expired".into());
        }
        if !restart {
            log.target_full_hash = prior.target_full_hash.clone();
        }
        log.operation_phase = "copying".into();
    }
    if let Some(expected_identity) = expected_identity {
        if operations.len() != 1 {
            return Err("operation_identity_override_requires_single_operation".into());
        }
        let operation = &operations[0];
        let prepared = prepared_operations
            .get_mut(&operation.id)
            .ok_or("operation_preview_stale")?;
        prepared.fingerprint = super::FileIdentityFingerprint {
            size: expected_identity.size,
            modified_ns: expected_identity.modified_ns,
            platform_volume_id: expected_identity.platform_volume_id,
            platform_file_id: expected_identity.platform_file_id,
            quick_hash: expected_identity.sample_hash,
            full_hash: expected_identity.full_hash,
        };
    }
    let mut result = execute_moves_core_with_identity(
        request,
        cancel_flag,
        emitter,
        app_data_dir,
        batch_id,
        created_at,
        OperationPersistenceContext {
            #[cfg(windows)]
            enable_range,
            prepared_operations: Some(&prepared_operations),
            journal_db: Some(db),
            duplicate_review,
            image_copy,
        },
    );

    for (operation, log) in operations.iter().zip(result.logs.iter_mut()) {
        if let Some(prepared) = prepared_operations.get(&operation.id) {
            apply_source_fingerprint(log, &prepared.fingerprint);
            if let Some(claim_path) = prepared.claim_path.as_deref() {
                log.source_claim_path
                    .get_or_insert_with(|| normalize_path(claim_path));
                log.claim_created_at = prepared.claim_created_at.clone();
            }
        }
        if log.status != "success" {
            if log.status == "manual_review" && is_replacement_log(log) {
                retain_verified_replacement_backup(log);
            }
            continue;
        }
        let identity_path = PathBuf::from(&log.path_after);
        let moved_file = super::journal::bind_moved_file(log, &identity_path);
        if log.status != "success" {
            continue;
        }
        if !(moved_file
            || is_replacement_log(log)
            || cfg!(windows) && matches!(operation.operation_type.as_str(), "copy" | "duplicate"))
        {
            if let Ok(target_fingerprint) =
                file_operation_fingerprint(&identity_path, &operation.operation_type)
            {
                apply_target_fingerprint(log, &target_fingerprint);
                if matches!(
                    operation.operation_type.as_str(),
                    "move_to_trash" | "move_empty_directory_to_trash"
                ) && identity_path
                    .symlink_metadata()
                    .is_ok_and(|metadata| metadata.is_dir())
                {
                    // Directory merges change the source namespace before it
                    // is retired. Store the moved directory's current size
                    // so History can verify the same object when restoring it.
                    log.source_size = Some(target_fingerprint.size);
                }
            }
        }
        if operation.operation_type == "move"
            && identity_path
                .symlink_metadata()
                .is_ok_and(|metadata| metadata.is_dir())
        {
            match crate::file_ops::manual_transfer::directory_tree_snapshot(&identity_path)
                .and_then(|tree| {
                    crate::file_ops::manual_transfer::encode_directory_tree_journal_fingerprint(
                        &tree,
                    )
                    .ok_or_else(|| "directory tree fingerprint encoding failed".into())
                }) {
                Ok(tree) => log.target_full_hash = Some(tree),
                Err(error) => {
                    log.status = "manual_review".to_string();
                    log.can_undo = false;
                    log.can_restore = false;
                    log.operation_phase = "target_committed".to_string();
                    log.error_message = Some(format!(
                        "target_committed_identity_unreadable: directory tree proof could not be captured: {error}"
                    ));
                }
            }
        }
        if matches!(operation.operation_type.as_str(), "copy" | "duplicate") {
            let target = Path::new(&log.path_after);
            match file_namespace_fingerprint(target) {
                Ok(identity) => {
                    // Finalization runs after the entire batch, possibly after
                    // another task ran while paused. A replacement at the same
                    // path must never become the object owned by Copy Undo.
                    if cfg!(windows)
                        && log.source_full_hash.is_some()
                        && (log.target_platform_file_id.is_none()
                            || log.target_platform_volume_id.is_none()
                            || identity.platform_file_id != log.target_platform_file_id
                            || identity.platform_volume_id != log.target_platform_volume_id)
                    {
                        log.status = "manual_review".into();
                        log.can_undo = false;
                        log.can_restore = false;
                        log.operation_phase = "target_committed".into();
                        log.error_message = Some("Copied destination identity changed or could not be verified before batch completion.".into());
                        continue;
                    }
                    log.source_size = Some(identity.size);
                    log.source_modified_ns = identity.modified_ns.map(|value| value.to_string());
                    log.source_platform_file_id = identity.platform_file_id;
                    log.source_platform_volume_id = identity.platform_volume_id;
                    if target.is_dir() {
                        match crate::file_ops::manual_transfer::directory_tree_snapshot(target)
                            .and_then(|tree| {
                                crate::file_ops::manual_transfer::encode_directory_tree_journal_fingerprint(&tree)
                                    .ok_or_else(|| "directory tree fingerprint encoding failed".into())
                            })
                        {
                            Ok(tree) => log.target_full_hash = Some(tree),
                            Err(error) => {
                                log.status = "manual_review".into();
                                log.error_message = Some(format!(
                                    "target_committed_identity_unreadable: copied directory proof could not be captured: {error}"
                                ));
                            }
                        }
                    }
                    log.can_restore = log.source_platform_file_id.is_some()
                        && log.source_platform_volume_id.is_some()
                        && (target.is_file()
                            || crate::file_ops::manual_transfer::directory_tree_journal_fingerprint(
                                log.target_full_hash.as_deref(),
                            )
                            .is_some());
                    log.can_undo = log.can_restore;
                    if !log.can_restore {
                        log.restore_error = Some("Copied target identity is unavailable.".into());
                    }
                }
                Err(error) => {
                    log.status = "manual_review".into();
                    log.can_undo = false;
                    log.can_restore = false;
                    log.error_message = Some(format!(
                        "target_committed_identity_unreadable: copied target identity could not be captured: {error}"
                    ));
                }
            }
        }
        if is_replacement_log(log) {
            if let Err(error) = refresh_replacement_journal_identities(log) {
                log.status = "manual_review".to_string();
                log.can_undo = false;
                log.can_restore = false;
                log.operation_phase = "target_committed".to_string();
                log.error_message = Some(format!(
                    "target_committed_identity_unreadable: replacement identities could not be captured: {error}"
                ));
                retain_verified_replacement_backup(log);
            }
            if matches!(
                operation.operation_type.as_str(),
                "copy_replace" | "duplicate_replace"
            ) && log.status == "success"
            {
                log.can_restore = log.source_size.is_some()
                    && log.source_platform_file_id.is_some()
                    && log.source_platform_volume_id.is_some()
                    && log.target_platform_file_id.is_some()
                    && log.target_platform_volume_id.is_some();
                log.can_undo = log.can_restore;
                if !log.can_restore {
                    log.restore_error = Some(
                        "Copied target or replaced destination identity is unavailable.".into(),
                    );
                }
            }
        }
        if log.status != "success" {
            continue;
        }
        if matches!(
            operation.operation_type.as_str(),
            "move_to_trash"
                | "move_to_system_trash"
                | "copy"
                | "duplicate"
                | "copy_replace"
                | "duplicate_replace"
                | "permanent_delete"
        ) {
            continue;
        }
        if operation.file_id == super::RECOVERY_ACTION_FILE_ID {
            if operation.operation_type == "rename" {
                if let Err(error) = db.reconcile_browse_rename(log) {
                    append_operation_log_error(log, format!("file index sync failed: {error}"));
                }
            }
            continue;
        }

        if let Err(error) = db.update_file_after_successful_operation(
            &operation.file_id,
            &log.path_before,
            &log.path_after,
            &log.name_after,
        ) {
            let warning = format!("file index sync failed: {error}");
            eprintln!("{warning}");
            append_operation_log_error(log, warning);
        }
    }

    for log in &mut result.logs {
        log.operation_phase = operation_phase_for_log(log).to_string();
    }

    #[cfg(any(test, feature = "native-qa"))]
    if take_operation_test_fault(OperationTestFaultPoint::AfterCompletedPhaseBeforeFinalLogPersist)
    {
        return Err("injected after_completed_phase_before_final_log_persist failure".to_string());
    }

    crate::file_ops::measure_native_qa_copy_phase("journal_finalize", || {
        db.save_operation_logs(&result.batch_id, &result.logs)
            .map_err(|error| format!("operation completed but failed to persist logs: {error}"))
    })?;
    Ok(result)
}

pub(crate) fn execute_moves_core_with_progress_and_app_data(
    request: ExecuteMovesRequest,
    cancel_flag: Arc<AtomicBool>,
    emitter: &impl OperationProgressEmitter,
    app_data_dir: Option<PathBuf>,
) -> ExecuteMovesResult {
    let batch_id = new_job_id("operation-batch");
    let created_at = current_timestamp_ms().to_string();
    execute_moves_core_with_identity(
        request,
        cancel_flag,
        emitter,
        app_data_dir,
        batch_id,
        created_at,
        OperationPersistenceContext {
            #[cfg(windows)]
            enable_range: false,
            prepared_operations: None,
            journal_db: None,
            duplicate_review: None,
            image_copy: None,
        },
    )
}

pub(crate) struct OperationPersistenceContext<'a> {
    image_copy: Option<manual_transfer::image_copy::Binding<'a>>,
    #[cfg(windows)]
    enable_range: bool,
    prepared_operations: Option<&'a std::collections::HashMap<String, PreparedOperation>>,
    journal_db: Option<&'a Database>,
    duplicate_review: Option<(&'a Database, &'a crate::dedupe::review::DuplicateReview)>,
}

fn execute_moves_core_with_identity(
    request: ExecuteMovesRequest,
    cancel_flag: Arc<AtomicBool>,
    emitter: &impl OperationProgressEmitter,
    app_data_dir: Option<PathBuf>,
    batch_id: String,
    created_at: String,
    persistence: OperationPersistenceContext<'_>,
) -> ExecuteMovesResult {
    let prepared_operations = persistence.prepared_operations;
    let journal_db = persistence.journal_db;
    let total = request.operations.len() as u64;
    let mut progress = OperationProgressBuffer::new("execute", batch_id.clone(), total);
    let mut logs = Vec::with_capacity(request.operations.len());

    let mut resumed = false;
    for (index, operation) in request.operations.iter().enumerate() {
        #[cfg(test)]
        let _sample = super::rename_probe::item(index);
        resumed |= super::transfer_control::boundary(&cancel_flag, index);
        if resumed
            && !is_operation_cancelled(&cancel_flag)
            && super::manual_transfer::revalidate(operation).is_err()
        {
            cancel_flag.store(true, std::sync::atomic::Ordering::Release);
        }
        let mut log = if is_operation_cancelled(&cancel_flag) {
            make_canceled_operation_log(&batch_id, &created_at, index, operation)
        } else {
            let prepared = prepared_operations.and_then(|items| items.get(&operation.id));
            let expected_identity =
                prepared.map(|item| expected_identity_from_fingerprint(&item.fingerprint));
            let phase_log = RefCell::new(prepared.map(|item| item.journal_log.clone()));
            let actual_paths = RefCell::new(None::<ActualOperationPaths>);
            let mut copied_bytes = 0;
            let mut observed_phase = None;
            let mut phase_observer = |event: crate::fs_safety::FileOperationEvent| {
                match event {
                    crate::fs_safety::FileOperationEvent::ReplacementPrepared {
                        source,
                        backup,
                    } => {
                        if let Some(db) = journal_db {
                            let mut row = phase_log.borrow_mut();
                            let log = row
                                .as_mut()
                                .filter(|log| is_replacement_log(log))
                                .ok_or(crate::fs_safety::AtomicMoveError::UnsafePath)?;
                            if log.source_claim_path.is_none() {
                                return Err(crate::fs_safety::AtomicMoveError::UnsafePath);
                            }
                            log.claim_created_at = Some(created_at.clone());
                            log.claim_platform_file_id = source.platform_file_id;
                            log.claim_platform_volume_id = source.platform_volume_id;
                            log.claim_full_hash = source.full_hash;
                            log.target_platform_file_id = backup.platform_file_id;
                            log.target_platform_volume_id = backup.platform_volume_id;
                            log.target_full_hash = backup.full_hash;
                            db.update_operation_phase(log).map_err(|error| {
                                crate::fs_safety::AtomicMoveError::Io(io::Error::other(format!(
                                    "replacement journal preparation failed: {error}"
                                )))
                            })?;
                        }
                    }
                    #[cfg(windows)]
                    crate::fs_safety::FileOperationEvent::CopySession(response) => {
                        if persistence.enable_range
                            && operation.operation_type == "copy"
                            && operation.old_name == operation.new_name
                            && operation.id.starts_with("op-transfer-")
                            && journal_db.is_some()
                        {
                            if let Some(log) = phase_log.borrow().as_ref() {
                                let _ = response.set(log.target_full_hash.clone());
                            }
                        }
                    }
                    #[cfg(windows)]
                    crate::fs_safety::FileOperationEvent::DurableRange(proof) => {
                        let db = journal_db.ok_or(crate::fs_safety::AtomicMoveError::UnsafePath)?;
                        let mut row = phase_log.borrow_mut();
                        let log = row
                            .as_mut()
                            .ok_or(crate::fs_safety::AtomicMoveError::UnsafePath)?;
                        let mut next = log.clone();
                        next.target_full_hash = Some(proof);
                        db.update_operation_phase(&next).map_err(|_| {
                            crate::fs_safety::AtomicMoveError::Io(std::io::Error::other(
                                "copy_checkpoint_write_failed",
                            ))
                        })?;
                        *log = next;
                    }
                    crate::fs_safety::FileOperationEvent::Phase(phase) => {
                        observed_phase = Some(phase.clone());
                        if let Some(db) = journal_db {
                            let mut phase_log = phase_log.borrow_mut();
                            if let Some(log) = phase_log.as_mut() {
                                log.operation_phase = phase.clone();
                                if matches!(phase.as_str(), "target_committed" | "completed")
                                    && log
                                        .target_full_hash
                                        .as_deref()
                                        .is_some_and(|h| h.starts_with("copy-range-v1:"))
                                {
                                    log.target_full_hash = None;
                                }
                                // Keep the row pending until the final log
                                // transaction succeeds.
                                log.status = "pending".to_string();
                                log.error_message = None;
                                // Keep the original source proof until the batch commits.
                                // A completed file also needs its published object ID so
                                // restart never adopts an equal-content replacement.
                                if phase == "completed"
                                    && matches!(
                                        operation.operation_type.as_str(),
                                        "copy" | "duplicate"
                                    )
                                    && log.source_full_hash.is_some()
                                {
                                    if let Ok(identity) =
                                        file_namespace_fingerprint(Path::new(&log.path_after))
                                    {
                                        apply_target_fingerprint(log, &identity);
                                    }
                                }
                                if operation.operation_type == "move"
                                    && phase == "target_committed"
                                    && Path::new(&log.path_after)
                                        .symlink_metadata()
                                        .is_ok_and(|metadata| metadata.is_dir())
                                {
                                    let target = PathBuf::from(&log.path_after);
                                    let fingerprint =
                                        file_operation_fingerprint(&target, "move").map_err(|_| {
                                            crate::fs_safety::AtomicMoveError::TargetCommittedDurabilityUnknown
                                        })?;
                                    apply_target_fingerprint(log, &fingerprint);
                                    let tree = crate::file_ops::manual_transfer::directory_tree_snapshot(
                                        &target,
                                    )
                                    .and_then(|tree| {
                                        crate::file_ops::manual_transfer::encode_directory_tree_journal_fingerprint(
                                            &tree,
                                        )
                                        .ok_or_else(|| "directory tree fingerprint encoding failed".into())
                                    })
                                    .map_err(|_| {
                                        crate::fs_safety::AtomicMoveError::TargetCommittedDurabilityUnknown
                                    })?;
                                    log.target_full_hash = Some(tree);
                                }
                                crate::file_ops::measure_native_qa_copy_phase(
                                    "journal_phase_write",
                                    || {
                                        db.update_operation_phase(log).map_err(|error| {
                                            let message = format!(
                                                "journal phase persistence failed: {error}"
                                            );
                                            if matches!(
                                                phase.as_str(),
                                                "target_committed"
                                                    | "source_cleanup_pending"
                                                    | "completed"
                                            ) {
                                                crate::fs_safety::AtomicMoveError::TargetCommittedDurabilityUnknown
                                            } else {
                                                crate::fs_safety::AtomicMoveError::SourceClaimRecoveryRequired(message)
                                            }
                                        })
                                    },
                                )?;
                            }
                        }
                        emitter.emit_progress(OperationProgressPayload {
                            kind: "execute".to_string(),
                            batch_id: batch_id.clone(),
                            processed: index as u64,
                            total,
                            current_path: operation.source_path.clone(),
                            phase: Some(phase),
                            processed_items: None,
                            total_items: None,
                            processed_bytes: None,
                            total_bytes: None,
                        });
                    }
                    crate::fs_safety::FileOperationEvent::Progress(progress) => {
                        if progress.stage == "copying" {
                            super::transfer_control::pace(
                                &cancel_flag,
                                progress.processed_bytes.saturating_sub(copied_bytes),
                            );
                            copied_bytes = progress.processed_bytes;
                        }
                        emitter.emit_progress(OperationProgressPayload {
                            kind: "execute".to_string(),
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
                    }
                }
                Ok(())
            };
            let mut actual_path_observer =
                |actual_source: &Path, actual_target: &Path, actual_claim: Option<&Path>| {
                    let paths = ActualOperationPaths {
                        source: actual_source.to_path_buf(),
                        target: actual_target.to_path_buf(),
                        claim: actual_claim.map(Path::to_path_buf),
                    };
                    actual_paths.replace(Some(paths.clone()));
                    if let Some(db) = journal_db {
                        let mut phase_log = phase_log.borrow_mut();
                        let Some(log) = phase_log.as_mut() else {
                            return Ok(());
                        };
                        // Windows keeps its existing handle-bound path
                        // representation in the journal. The actual-URL
                        // callback is a macOS coordination contract; using
                        // the Windows extended path spelling here would
                        // change persisted log text without changing the
                        // mutation authority.
                        if cfg!(target_os = "macos") {
                            update_operation_log_with_actual_paths(
                                log,
                                &operation.operation_type,
                                &paths,
                            );
                        } else if is_copy_replacement_log(log) {
                            // The staging claim is planned by the replacement
                            // adapter, after the initial copy has completed.
                            log.source_claim_path = actual_claim.map(normalize_path);
                        }
                        db.update_operation_actual_paths(log).map_err(|error| {
                            crate::fs_safety::AtomicMoveError::SourceClaimRecoveryRequired(format!(
                                "actual coordinated path persistence failed: {error}"
                            ))
                        })?;
                    }
                    Ok(())
                };
            #[cfg(test)]
            let _probe_filesystem = crate::file_ops::rename_probe::span(
                crate::file_ops::rename_probe::Phase::Filesystem,
            );
            let mut log = execute_preview_operation_with_app_data(
                &batch_id,
                &created_at,
                index,
                operation,
                OperationExecutionContext {
                    duplicate_review: persistence.duplicate_review,
                    image_copy: persistence.image_copy,
                    cancel_flag: Some(cancel_flag.as_ref()),
                    app_data_dir: app_data_dir.as_deref(),
                    expected_identity: expected_identity.as_ref(),
                    planned_claim_path: prepared.and_then(|item| item.claim_path.as_deref()),
                    phase_observer: Some(
                        &mut phase_observer as &mut crate::fs_safety::PhaseObserver<'_>,
                    ),
                    actual_path_observer: Some(
                        &mut actual_path_observer as &mut crate::fs_safety::ActualPathObserver<'_>,
                    ),
                },
            );
            #[cfg(test)]
            drop(_probe_filesystem);
            // A post-commit failure is returned as a fresh operation log by
            // `execute_preview_operation_with_app_data`. Preserve the
            // identity proof written by the phase observer before the final
            // batch save; otherwise that save can erase the target identity
            // needed to distinguish a recoverable source-cleanup interruption
            // from an ambiguous filesystem state after restart.
            let journal_log = phase_log.borrow().clone();
            if let Some(journal_log) = journal_log {
                if is_replacement_log(&journal_log) {
                    // Never adopt a new occupant of the backup name during
                    // finalization. Only the pre-claim proof owns that slot.
                    log.target_platform_file_id = journal_log.target_platform_file_id;
                    log.target_platform_volume_id = journal_log.target_platform_volume_id;
                    log.target_full_hash = journal_log.target_full_hash;
                } else {
                    log.target_platform_file_id = log
                        .target_platform_file_id
                        .or(journal_log.target_platform_file_id);
                    log.target_platform_volume_id = log
                        .target_platform_volume_id
                        .or(journal_log.target_platform_volume_id);
                    log.target_full_hash = log.target_full_hash.or(journal_log.target_full_hash);
                }
                log.source_claim_path = log.source_claim_path.or(journal_log.source_claim_path);
                log.claim_created_at = log.claim_created_at.or(journal_log.claim_created_at);
                log.claim_platform_file_id = log
                    .claim_platform_file_id
                    .or(journal_log.claim_platform_file_id);
                log.claim_platform_volume_id = log
                    .claim_platform_volume_id
                    .or(journal_log.claim_platform_volume_id);
                log.claim_full_hash = log.claim_full_hash.or(journal_log.claim_full_hash);
            }
            if let Some(paths) = actual_paths.into_inner() {
                if cfg!(target_os = "macos") {
                    update_operation_log_with_actual_paths(
                        &mut log,
                        &operation.operation_type,
                        &paths,
                    );
                }
            }
            if let Some(phase) = observed_phase {
                log.operation_phase = phase;
                if log.status != "success"
                    && !matches!(
                        log.operation_phase.as_str(),
                        "prepared" | "source_claimed" | "copying" | "rolled_back"
                    )
                {
                    log.status = "manual_review".to_string();
                    log.can_undo = false;
                    log.can_restore = false;
                }
            }
            log
        };
        if log.status != "success" && operation.operation_type == "copy" {
            if log.target_full_hash.is_none()
                && !matches!(
                    log.operation_phase.as_str(),
                    "target_committed" | "completed"
                )
            {
                log.target_full_hash = prepared_operations
                    .and_then(|ops| ops.get(&operation.id))
                    .and_then(|p| p.journal_log.target_full_hash.clone());
            }
            if log
                .target_full_hash
                .as_deref()
                .is_some_and(|s| s.starts_with("copy-range-v1:"))
            {
                log.status = "manual_review".into();
                log.operation_phase = "manual_review".into();
                log.can_restore = false;
                log.can_undo = false;
            }
        }
        let current_path = operation.source_path.clone();
        logs.push(log);
        progress.record(emitter, (index + 1) as u64, current_path);
    }

    ExecuteMovesResult { logs, batch_id }
}
