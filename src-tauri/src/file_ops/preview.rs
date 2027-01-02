use super::*;

#[cfg(all(test, windows))]
pub(crate) fn execute_preview_operation(
    batch_id: &str,
    created_at: &str,
    index: usize,
    operation: &OperationPreviewRequest,
    cancel_flag: Option<&AtomicBool>,
) -> OperationLogDto {
    execute_preview_operation_with_app_data(
        batch_id,
        created_at,
        index,
        operation,
        OperationExecutionContext {
            duplicate_review: None,
            image_copy: None,
            cancel_flag,
            app_data_dir: None,
            expected_identity: None,
            planned_claim_path: None,
            phase_observer: None,
            actual_path_observer: None,
        },
    )
}

pub(crate) struct OperationExecutionContext<'a> {
    pub(crate) image_copy: Option<manual_transfer::image_copy::Binding<'a>>,
    pub(crate) duplicate_review: Option<(&'a Database, &'a crate::dedupe::review::DuplicateReview)>,
    pub(crate) cancel_flag: Option<&'a AtomicBool>,
    pub(crate) app_data_dir: Option<&'a Path>,
    pub(crate) expected_identity: Option<&'a crate::fs_safety::ExpectedFileIdentity>,
    pub(crate) planned_claim_path: Option<&'a Path>,
    pub(crate) phase_observer: Option<&'a mut crate::fs_safety::PhaseObserver<'a>>,
    pub(crate) actual_path_observer: Option<&'a mut crate::fs_safety::ActualPathObserver<'a>>,
}

pub(crate) fn execute_preview_operation_with_app_data(
    batch_id: &str,
    created_at: &str,
    index: usize,
    operation: &OperationPreviewRequest,
    context: OperationExecutionContext<'_>,
) -> OperationLogDto {
    let source_fingerprint = context
        .expected_identity
        .cloned()
        .map(|identity| FileIdentityFingerprint {
            size: identity.size,
            modified_ns: identity.modified_ns,
            platform_volume_id: identity.platform_volume_id,
            platform_file_id: identity.platform_file_id,
            quick_hash: identity.sample_hash,
            full_hash: identity.full_hash,
        })
        .or_else(|| {
            file_operation_fingerprint(Path::new(&operation.source_path), &operation.operation_type)
                .ok()
        });
    let mut receipt = None;
    let mut forward = context.phase_observer;
    let has_journal = forward.is_some();
    let mut observe = |event: crate::fs_safety::FileOperationEvent| {
        if let crate::fs_safety::FileOperationEvent::Published(proof) = &event {
            receipt = Some(proof.clone());
        }
        if let Some(sink) = forward.as_deref_mut() {
            sink(event)?;
        }
        Ok(())
    };
    let mut paths = context.actual_path_observer;
    let mut relay = |source: &Path, target: &Path, claim: Option<&Path>| {
        if let Some(sink) = paths.as_deref_mut() {
            sink(source, target, claim)?;
        }
        Ok(())
    };
    let context = OperationExecutionContext {
        phase_observer: Some(&mut observe),
        actual_path_observer: Some(&mut relay),
        ..context
    };
    let status = if operation.is_executable == Some(false) {
        Err(FileMutationError::Validation(
            "Operation is not executable.".to_string(),
        ))
    } else {
        match operation.operation_type.as_str() {
            "copy"
            | "move"
            | "replace"
            | "copy_replace"
            | "duplicate_replace"
            | "move_empty_directory_to_trash"
            | "no_op"
            | "rename"
            | "move_to_trash"
            | "move_to_system_trash"
            | "create_directory"
            | "create_file"
                if operation.id.starts_with("op-transfer-") =>
            {
                manual_transfer::execute(operation, context)
            }
            "move" | "move_rename" if operation.id.starts_with("op-manual-move-") => {
                manual_move::execute(operation, context)
            }
            "rename" => rename_file_with_identity(
                operation.source_path.clone(),
                operation.new_name.clone(),
                context.expected_identity,
                context.cancel_flag,
                context.planned_claim_path,
                context.phase_observer,
                context.actual_path_observer,
            ),
            "move" | "move_rename" => move_file_with_parent_policy_with_cancel_and_identity(
                operation.source_path.clone(),
                operation.target_path.clone(),
                true,
                context.cancel_flag,
                context.expected_identity,
                context.planned_claim_path,
                context.phase_observer,
                context.actual_path_observer,
            ),
            "copy" | "duplicate" => copy_file_with_identity(
                operation.source_path.clone(),
                operation.target_path.clone(),
                operation.operation_type.clone(),
                context.expected_identity,
                context.cancel_flag,
                context.planned_claim_path,
                context.phase_observer,
                context.actual_path_observer,
            ),
            "replace" => replace_file_with_identity(
                operation.source_path.clone(),
                operation.target_path.clone(),
                context.expected_identity,
                manual_transfer::overwrite_target_identity_from_id(&operation.id).as_ref(),
                context.cancel_flag,
                context.planned_claim_path,
                &operation.id,
                context.phase_observer,
                context.actual_path_observer,
            ),
            "permanent_delete" => permanently_delete_with_identity(
                operation.source_path.clone(),
                context.expected_identity,
                context.cancel_flag,
                context.planned_claim_path,
                context.phase_observer,
                context.actual_path_observer,
            ),
            "move_to_trash" => move_to_trash_with_safety(
                operation.source_path.clone(),
                context.app_data_dir,
                context.expected_identity,
                context.planned_claim_path,
                &operation.id,
                context.phase_observer,
                context.actual_path_observer,
            ),
            "move_to_system_trash" => move_to_system_trash_with_safety(
                operation.source_path.clone(),
                context.app_data_dir,
                context.expected_identity,
                context.cancel_flag,
                context.phase_observer,
            ),
            other => Err(FileMutationError::Validation(format!(
                "Unsupported operation type: {other}"
            ))),
        }
    };
    let mut log = match status {
        Ok(result) => make_operation_log(
            batch_id,
            created_at,
            index,
            operation,
            "success",
            None,
            result.target_path,
        ),
        Err(error) if error.is_cancelled() => make_operation_log(
            batch_id,
            created_at,
            index,
            operation,
            "skipped",
            None,
            operation.target_path.clone(),
        ),
        Err(error) => {
            let requires_recovery = error.requires_recovery();
            let status = if operation.is_executable == Some(false) {
                "skipped"
            } else if requires_recovery {
                "manual_review"
            } else {
                "failed"
            };
            let mut log = make_operation_log(
                batch_id,
                created_at,
                index,
                operation,
                status,
                Some(error.to_string()),
                operation.target_path.clone(),
            );
            if requires_recovery {
                log.operation_phase = error.journal_phase().to_string();
                log.can_undo = false;
                log.can_restore = false;
            }
            log
        }
    };
    if let Some(fingerprint) = source_fingerprint.as_ref() {
        apply_source_fingerprint(&mut log, fingerprint);
    }
    if is_replacement_log(&log) && log.status == "success" {
        if let Some(receipt) = receipt {
            super::journal::bind_replacement_receipt(&mut log, &receipt);
        } else {
            super::journal::reject_publication(&mut log);
        }
    } else if super::journal::requires_publication(&log) {
        if let Some(receipt) = receipt {
            let id = &receipt.identity;
            log.target_platform_volume_id
                .clone_from(&id.platform_volume_id);
            log.target_platform_file_id.clone_from(&id.platform_file_id);
            if !receipt.is_directory {
                log.target_full_hash = id
                    .full_hash
                    .clone()
                    .or_else(|| log.source_full_hash.clone());
            }
            if matches!(log.operation_type.as_str(), "copy" | "duplicate") {
                // Completed Copy rows historically store the Undo object's
                // metadata in source_* as well. Pending rows keep the original.
                log.source_size = Some(id.size);
                log.source_modified_ns = id.modified_ns.map(|v| v.to_string());
                log.source_platform_volume_id
                    .clone_from(&id.platform_volume_id);
                log.source_platform_file_id.clone_from(&id.platform_file_id);
            }
            if log.status == "success" {
                let path = PathBuf::from(&log.path_after);
                if !has_journal
                    && receipt.is_directory
                    && super::journal::bind_publication(&mut log, &receipt).is_err()
                {
                    super::journal::reject_publication(&mut log);
                }
                super::journal::bind_moved_file(&mut log, &path);
            }
        } else if log.status == "success" {
            super::journal::reject_publication(&mut log);
        }
    } else if log.status == "success" && !is_replacement_log(&log) {
        if let Ok(identity) =
            file_operation_fingerprint(Path::new(&log.path_after), &operation.operation_type)
        {
            apply_target_fingerprint(&mut log, &identity);
        }
    }
    log
}
