use super::*;

mod replacement;
pub(crate) use replacement::{is_replacement_log, retain_verified_replacement_backup};

pub fn reconcile_pending_operation_journal(db: &Database) -> Result<usize, String> {
    let pending = db
        .get_pending_operation_logs()
        .map_err(|error| error.to_string())?;
    let pending_restores = db
        .get_pending_restore_logs()
        .map_err(|error| error.to_string())?;
    let mut by_batch = std::collections::HashMap::<String, Vec<OperationLogDto>>::new();
    for mut log in pending {
        if is_replacement_log(&log) {
            replacement::reconcile(&mut log);
            by_batch.entry(log.batch_id.clone()).or_default().push(log);
            continue;
        }
        let before = Path::new(&log.path_before);
        let after = Path::new(&log.path_after);
        let claim = log.source_claim_path.as_deref().map(Path::new);
        let before_state =
            operation_journal_path_state(before, |path| journal_identity_matches(&log, path));
        if log.operation_type == "move_to_system_trash" {
            // The OS target is a display label, never a path we can verify.
            // A reappearing source cannot disprove an earlier Shell handoff.
            log.can_undo = false;
            log.can_restore = false;
            if log.operation_phase == "target_committed"
                && before_state == OperationJournalPathState::Missing
            {
                log.status = "success".into();
                log.operation_phase = "completed".into();
                log.restore_status = "unavailable".into();
                log.restore_error = Some("Restore from system trash.".into());
                log.error_message = Some(
                    "System trash accepted this item before the app stopped; restore it from the OS trash."
                        .into(),
                );
            } else {
                log.status = "manual_review".into();
                log.operation_phase = "manual_review".into();
                log.restore_status = "manual_review".into();
                log.restore_error =
                    Some("System trash outcome is uncertain; check the OS trash.".into());
                log.error_message = log.restore_error.clone();
            }
            by_batch.entry(log.batch_id.clone()).or_default().push(log);
            continue;
        }
        let after_state =
            operation_journal_path_state(after, |path| pending_target_identity_matches(&log, path));
        let (before_state, after_state) = rename_path_states(&log, before_state, after_state);
        let claim_state = claim.map_or(OperationJournalPathState::Missing, |path| {
            operation_journal_path_state(path, |candidate| {
                journal_identity_matches(&log, candidate)
            })
        });
        // A copy deliberately leaves the source in place. Never apply the
        // move heuristic (missing source + present target) to such rows.
        if matches!(log.operation_type.as_str(), "copy" | "duplicate")
            && (before_state != OperationJournalPathState::Matches
                || after_state != OperationJournalPathState::Missing
                || !matches!(log.operation_phase.as_str(), "prepared" | "rolled_back"))
        {
            let recovered = log.operation_phase == "completed"
                && before_state == OperationJournalPathState::Matches
                && after_state == OperationJournalPathState::Matches
                && claim.is_none()
                && log.source_platform_file_id.is_some()
                && log.source_platform_volume_id.is_some()
                && log.source_full_hash.is_some()
                && log.target_platform_file_id.is_some()
                && log.target_platform_volume_id.is_some()
                && after.symlink_metadata().is_ok_and(|m| m.is_file());
            if recovered {
                // Copy Restore owns the published object, never the source.
                log.source_platform_file_id = log.target_platform_file_id.clone();
                log.source_platform_volume_id = log.target_platform_volume_id.clone();
                log.source_modified_ns = None;
                log.status = "success".into();
                log.error_message = None;
            } else {
                log.status = "manual_review".into();
                log.operation_phase = "manual_review".into();
                log.error_message = Some("Interrupted copy has no verified file boundary. Review source, staging and destination before starting a new transfer.".into());
            }
            log.can_undo = recovered;
            log.can_restore = recovered;
            by_batch.entry(log.batch_id.clone()).or_default().push(log);
            continue;
        }
        match (before_state, after_state, claim_state) {
            (
                OperationJournalPathState::Missing,
                OperationJournalPathState::Matches,
                OperationJournalPathState::Missing,
            ) if matches!(
                log.operation_phase.as_str(),
                "target_committed" | "source_cleanup_pending"
            ) =>
            {
                log.status = "manual_review".to_string();
                log.operation_phase = if log.operation_phase == "source_cleanup_pending" {
                    "source_cleanup_pending"
                } else {
                    "target_committed"
                }
                .to_string();
                log.can_undo = false;
                log.can_restore = false;
                log.error_message = Some(
                    "target_committed_durability_unknown: target may have committed; verify the target before retrying."
                        .to_string(),
                );
            }
            (
                OperationJournalPathState::Missing,
                OperationJournalPathState::Matches,
                OperationJournalPathState::Missing,
            ) if is_forward_namespace_move(&log) => {
                if log.target_platform_file_id.is_none() {
                    // Only a verified continuation of the prepared physical
                    // object gets here without a separate target receipt.
                    // Carry the journaled pair, never a new path observation.
                    log.target_platform_volume_id
                        .clone_from(&log.source_platform_volume_id);
                    log.target_platform_file_id
                        .clone_from(&log.source_platform_file_id);
                }
                log.status = "success".to_string();
                log.operation_phase = "completed".to_string();
                log.can_undo = log.operation_type != "move_to_trash";
                log.can_restore = log.can_undo;
                log.error_message =
                    Some("Recovered an interrupted operation journal after restart.".to_string());
            }
            (
                OperationJournalPathState::Matches,
                OperationJournalPathState::Missing,
                OperationJournalPathState::Missing,
            ) if !matches!(
                log.operation_phase.as_str(),
                "target_committed" | "source_cleanup_pending" | "completed"
            ) =>
            {
                log.status = "failed".to_string();
                log.operation_phase = "rolled_back".to_string();
                log.can_undo = false;
                log.can_restore = false;
                log.error_message = Some(
                    "Operation was interrupted before the filesystem move; the source remains intact."
                        .to_string(),
                );
            }
            (
                OperationJournalPathState::Missing,
                OperationJournalPathState::Missing,
                OperationJournalPathState::Matches,
            ) => {
                log.status = "pending".to_string();
                log.operation_phase = "source_claimed".to_string();
                log.can_undo = false;
                log.can_restore = false;
                log.error_message = Some(
                    "Source claim was recovered without a committed target; manual review is required."
                        .to_string(),
                );
            }
            (
                OperationJournalPathState::Missing,
                OperationJournalPathState::Matches,
                OperationJournalPathState::Matches,
            ) => {
                log.status = "manual_review".to_string();
                log.operation_phase = "source_cleanup_pending".to_string();
                log.can_undo = false;
                log.can_restore = false;
                log.error_message = Some(
                    "Committed target and source claim were recovered together; source cleanup requires manual review."
                        .to_string(),
                );
            }
            (
                OperationJournalPathState::Matches,
                OperationJournalPathState::Matches,
                OperationJournalPathState::Missing,
            ) if log.operation_phase == "source_cleanup_pending" => {
                log.status = "manual_review".to_string();
                log.operation_phase = "source_cleanup_pending".to_string();
                log.can_undo = false;
                log.can_restore = false;
                log.error_message = Some(
                    "portable_source_retirement_pending: verified target and original source are both preserved; retry source retirement only after the volume exposes a safe exclusive claim primitive."
                        .to_string(),
                );
            }
            _ => {
                log.status = "manual_review".to_string();
                log.operation_phase = "manual_review".to_string();
                log.can_undo = false;
                log.can_restore = false;
                log.error_message = Some(
                    "Interrupted operation has ambiguous or replaced identities; manual review is required."
                        .to_string(),
                );
            }
        }
        by_batch.entry(log.batch_id.clone()).or_default().push(log);
    }
    let mut reconciled = by_batch.values().map(Vec::len).sum::<usize>();
    for (batch_id, logs) in by_batch {
        db.save_operation_logs(&batch_id, &logs)
            .map_err(|error| error.to_string())?;
    }
    if !pending_restores.is_empty() {
        for mut log in pending_restores {
            if is_copy_operation_log(&log)
                && (log.restore_phase != "prepared"
                    || operation_restore_identity_matches(&log, Path::new(&log.path_after))
                        != Ok(true))
            {
                let child = copy_undo_batch_id(&log)
                    .ok()
                    .and_then(|id| db.get_operation_batch(&id).ok().flatten());
                let linked = child
                    .as_ref()
                    .is_some_and(|batch| verify_copy_undo_child(&log, batch).is_ok());
                let claim_absent = log.restore_claim_path.as_deref().is_some_and(|path| {
                    fs::symlink_metadata(path)
                        .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
                });
                let outcome = if linked
                    && claim_absent
                    && operation_restore_final_identity_check(&log).is_ok()
                {
                    log.can_undo = false;
                    log.can_restore = false;
                    log.restored_at = Some(current_timestamp_ms().to_string());
                    log.restore_status = "restored".into();
                    log.restore_phase = "completed".into();
                    log.restore_error = None;
                    db.finalize_successful_operation_restore(&log)
                        .map_err(|error| error.to_string())
                } else {
                    Err("Copy Undo is missing a verified Safe Trash commit or final object. Check both operation records.".to_owned())
                };
                if let Err(detail) = outcome {
                    log.restored_at = None;
                    set_restore_manual_review(
                        &mut log,
                        "target_committed",
                        crate::recovery::RecoveryErrorCode::TargetCommittedDurabilityUnknown,
                        detail,
                    );
                    db.finalize_operation_restore_outcome(std::slice::from_ref(&log))
                        .map_err(|error| error.to_string())?;
                }
                reconciled += 1;
                continue;
            }
            if log.operation_type == "replace" {
                let reconciled_log = reconcile_pending_replacement_restore(&log);
                if reconciled_log.restore_status == "restored" {
                    if let Err(failure) = operation_restore_final_identity_check(&reconciled_log) {
                        let mut review = reconciled_log;
                        review.restored_at = None;
                        set_restore_manual_review(
                            &mut review,
                            "target_committed",
                            failure.code,
                            failure.detail,
                        );
                        db.finalize_operation_restore_outcome(std::slice::from_ref(&review))
                            .map_err(|persist_error| persist_error.to_string())?;
                    } else if let Err(error) =
                        db.finalize_successful_operation_restore(&reconciled_log)
                    {
                        let mut review = reconciled_log;
                        review.restored_at = None;
                        set_restore_manual_review(
                            &mut review,
                            "target_committed",
                            crate::recovery::RecoveryErrorCode::TargetCommittedDurabilityUnknown,
                            format!(
                                "replacement restore was committed but final reconciliation transaction failed: {error}; do not auto retry"
                            ),
                        );
                        db.finalize_operation_restore_outcome(std::slice::from_ref(&review))
                            .map_err(|persist_error| persist_error.to_string())?;
                    }
                } else {
                    db.finalize_operation_restore_outcome(std::slice::from_ref(&reconciled_log))
                        .map_err(|error| error.to_string())?;
                }
                reconciled += 1;
                continue;
            }
            let before = Path::new(&log.path_before);
            let after = Path::new(&log.path_after);
            let claim = log.restore_claim_path.as_deref().map(Path::new);
            let source_path_reappeared = fs::symlink_metadata(after).is_ok();
            let before_state = operation_journal_path_state(before, |path| {
                operation_restore_original_identity_matches(&log, path)
            });
            let after_state = operation_journal_path_state(after, |path| {
                operation_restore_identity_matches(&log, path)
            });
            let observed_after = after_state;
            let (before_state, after_state) = rename_path_states(&log, before_state, after_state);
            let source_path_reappeared = source_path_reappeared
                && !(observed_after == OperationJournalPathState::Matches
                    && after_state == OperationJournalPathState::Missing);
            let claim_state = claim.map_or(OperationJournalPathState::Missing, |path| {
                operation_journal_path_state(path, |candidate| {
                    restore_claim_identity_matches(&log, candidate)
                })
            });

            if before_state == OperationJournalPathState::Matches
                && after_state == OperationJournalPathState::Missing
                && claim_state == OperationJournalPathState::Missing
            {
                log.can_undo = false;
                log.can_restore = false;
                log.restored_at = Some(current_timestamp_ms().to_string());
                log.restore_status = "restored".to_string();
                log.restore_phase = "completed".to_string();
                log.restore_error = None;
                if let Err(failure) = operation_restore_final_identity_check(&log) {
                    log.restored_at = None;
                    set_restore_manual_review(
                        &mut log,
                        "target_committed",
                        failure.code,
                        failure.detail,
                    );
                    db.finalize_operation_restore_outcome(std::slice::from_ref(&log))
                        .map_err(|persist_error| persist_error.to_string())?;
                } else if let Err(error) = db.finalize_successful_operation_restore(&log) {
                    log.restored_at = None;
                    set_restore_manual_review(
                        &mut log,
                        "target_committed",
                        crate::recovery::RecoveryErrorCode::TargetCommittedDurabilityUnknown,
                        format!(
                            "restore was committed but final reconciliation transaction failed: {error}; do not auto retry"
                        ),
                    );
                    db.finalize_operation_restore_outcome(std::slice::from_ref(&log))
                        .map_err(|persist_error| persist_error.to_string())?;
                }
                reconciled += 1;
                continue;
            }
            let target_commit_observed = before_state == OperationJournalPathState::Matches
                || matches!(
                    log.restore_phase.as_str(),
                    "target_committed" | "source_cleanup_pending" | "completed"
                );
            if restore_source_binding(&log).is_none() {
                set_restore_manual_review(
                    &mut log,
                    "target_committed",
                    crate::recovery::RecoveryErrorCode::RestoreSourceIdentityUnreadable,
                    "the restore claim cannot be bound to the forward publication; preserve all paths",
                );
            } else if source_path_reappeared && target_commit_observed {
                set_restore_manual_review(
                    &mut log,
                    "source_cleanup_pending",
                    crate::recovery::RecoveryErrorCode::RestoreSourcePathReappeared,
                    "restore source path reappeared after the target commit; preserve the claim and review both paths",
                );
            } else if matches!(
                claim_state,
                OperationJournalPathState::Mismatch | OperationJournalPathState::Unreadable
            ) {
                let code = if claim_state == OperationJournalPathState::Unreadable {
                    crate::recovery::RecoveryErrorCode::ClaimIdentityUnreadable
                } else {
                    crate::recovery::RecoveryErrorCode::ClaimIdentityMismatch
                };
                set_restore_manual_review(
                    &mut log,
                    if before_state == OperationJournalPathState::Matches {
                        "target_committed"
                    } else {
                        "source_claimed"
                    },
                    code,
                    "persisted restore claim identity is mismatched or unreadable; do not auto retry.",
                );
            } else if before_state == OperationJournalPathState::Mismatch
                || before_state == OperationJournalPathState::Unreadable
            {
                let code = if before_state == OperationJournalPathState::Unreadable {
                    crate::recovery::RecoveryErrorCode::TargetCommittedIdentityUnreadable
                } else {
                    crate::recovery::RecoveryErrorCode::TargetCommittedIdentityMismatch
                };
                set_restore_manual_review(
                    &mut log,
                    "target_committed",
                    code,
                    "restore target or source identity is mismatched or unreadable; do not auto retry.",
                );
            } else if after_state == OperationJournalPathState::Mismatch
                || after_state == OperationJournalPathState::Unreadable
            {
                let code = if after_state == OperationJournalPathState::Unreadable {
                    crate::recovery::RecoveryErrorCode::RestoreSourceIdentityUnreadable
                } else {
                    crate::recovery::RecoveryErrorCode::RestoreSourceIdentityMismatch
                };
                set_restore_manual_review(
                    &mut log,
                    "target_committed",
                    code,
                    "restore source identity cannot be trusted; do not auto retry",
                );
            } else if before_state == OperationJournalPathState::Matches
                && after_state == OperationJournalPathState::Missing
                && claim_state == OperationJournalPathState::Matches
            {
                set_restore_manual_review(
                    &mut log,
                    "source_cleanup_pending",
                    crate::recovery::RecoveryErrorCode::TargetCommittedSourceCleanupPending,
                    "restored target and restore claim both exist; do not auto retry source cleanup.",
                );
            } else if before_state == OperationJournalPathState::Missing
                && after_state == OperationJournalPathState::Matches
                && claim_state == OperationJournalPathState::Missing
            {
                log.status = "success".to_string();
                log.can_undo = true;
                log.can_restore = true;
                log.restore_status = "not_restored".to_string();
                log.restore_phase = "rolled_back".to_string();
                log.restore_error = Some(crate::recovery::format_recovery_message(
                    crate::recovery::RecoveryErrorCode::RestorePendingReconciliation,
                    "restore was interrupted before filesystem commit; it remains available and will not be auto-retried",
                ));
                clear_restore_claim(&mut log);
            } else if before_state == OperationJournalPathState::Missing
                && after_state == OperationJournalPathState::Missing
                && claim_state == OperationJournalPathState::Matches
            {
                log.status = "manual_review".to_string();
                log.can_undo = false;
                log.can_restore = false;
                log.restore_status = "manual_review".to_string();
                log.restore_phase = "source_claimed".to_string();
                log.restore_error = Some(
                    "restore_pending_reconciliation: restore source claim was recovered without a committed target; do not auto retry."
                        .to_string(),
                );
            } else {
                set_restore_manual_review(
                    &mut log,
                    "target_committed",
                    crate::recovery::RecoveryErrorCode::TargetCommittedDurabilityUnknown,
                    "restore path state is ambiguous after the filesystem boundary; preserve the claim and do not auto retry",
                );
            }
            db.finalize_operation_restore_outcome(std::slice::from_ref(&log))
                .map_err(|error| error.to_string())?;
            reconciled += 1;
        }
    }
    Ok(reconciled)
}

fn reconcile_pending_replacement_restore(log: &OperationLogDto) -> OperationLogDto {
    let before = Path::new(&log.path_before);
    let after = Path::new(&log.path_after);
    let backup = replacement_backup_path_for_log(log);
    let claim = log.restore_claim_path.as_deref().map(Path::new);
    let before_state = operation_journal_path_state(before, |path| {
        operation_restore_original_identity_matches(log, path)
    });
    let current_after_state =
        operation_journal_path_state(after, |path| operation_restore_identity_matches(log, path));
    let restored_after_state = operation_journal_path_state(after, |path| {
        replacement_backup_identity_result(log, path)
            .map(|_| true)
            .map_err(|_| ())
    });
    let backup_state = operation_journal_path_state(&backup, |path| {
        replacement_backup_identity_result(log, path)
            .map(|_| true)
            .map_err(|_| ())
    });
    let claim_state = claim.map_or(OperationJournalPathState::Missing, |path| {
        operation_journal_path_state(path, |candidate| {
            restore_claim_identity_matches(log, candidate)
        })
    });

    if before_state == OperationJournalPathState::Matches
        && restored_after_state == OperationJournalPathState::Matches
        && backup_state == OperationJournalPathState::Missing
        && claim_state == OperationJournalPathState::Missing
    {
        let mut restored = log.clone();
        restored.status = "success".to_string();
        restored.can_undo = false;
        restored.can_restore = false;
        restored.restored_at = Some(current_timestamp_ms().to_string());
        restored.restore_status = "restored".to_string();
        restored.restore_error = None;
        restored.restore_phase = "completed".to_string();
        return restored;
    }

    if before_state == OperationJournalPathState::Missing
        && current_after_state == OperationJournalPathState::Matches
        && backup_state == OperationJournalPathState::Matches
        && claim_state == OperationJournalPathState::Missing
    {
        let mut available = log.clone();
        available.status = "success".to_string();
        available.can_undo = true;
        available.can_restore = true;
        available.restore_status = "not_restored".to_string();
        available.restore_phase = "rolled_back".to_string();
        available.restore_error = Some(
            "restore_pending_reconciliation: replacement restore was interrupted before the first filesystem commit; it remains available and will not be auto-retried."
                .to_string(),
        );
        clear_restore_claim(&mut available);
        return available;
    }

    let mut review = log.clone();
    set_restore_manual_review(
        &mut review,
        if before_state == OperationJournalPathState::Matches {
            "target_committed"
        } else {
            "source_claimed"
        },
        if matches!(
            claim_state,
            OperationJournalPathState::Mismatch | OperationJournalPathState::Unreadable
        ) {
            if claim_state == OperationJournalPathState::Unreadable {
                crate::recovery::RecoveryErrorCode::ClaimIdentityUnreadable
            } else {
                crate::recovery::RecoveryErrorCode::ClaimIdentityMismatch
            }
        } else if matches!(
            before_state,
            OperationJournalPathState::Mismatch | OperationJournalPathState::Unreadable
        ) || matches!(
            restored_after_state,
            OperationJournalPathState::Mismatch | OperationJournalPathState::Unreadable
        ) {
            if before_state == OperationJournalPathState::Unreadable
                || restored_after_state == OperationJournalPathState::Unreadable
            {
                crate::recovery::RecoveryErrorCode::TargetCommittedIdentityUnreadable
            } else {
                crate::recovery::RecoveryErrorCode::TargetCommittedIdentityMismatch
            }
        } else {
            crate::recovery::RecoveryErrorCode::TargetCommittedDurabilityUnknown
        },
        "replacement restore has an ambiguous source, target, or retained-backup state; preserve all paths and do not auto retry",
    );
    review
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RestoreVolumeRelation {
    SameVolume,
    CrossVolume,
    Unknown,
}

pub(crate) fn restore_volume_relation(log: &OperationLogDto) -> RestoreVolumeRelation {
    match (
        log.source_platform_volume_id.as_deref(),
        log.target_platform_volume_id.as_deref(),
    ) {
        (Some(source), Some(target)) if source == target => RestoreVolumeRelation::SameVolume,
        (Some(_), Some(_)) => RestoreVolumeRelation::CrossVolume,
        _ => RestoreVolumeRelation::Unknown,
    }
}

pub(crate) fn is_directory_move_log(log: &OperationLogDto) -> bool {
    log.operation_type == "move"
        && (crate::file_ops::manual_transfer::directory_tree_journal_fingerprint(
            log.target_full_hash.as_deref(),
        )
        .is_some()
            || crate::file_ops::manual_transfer::transfer_directory_tree_fingerprint(&log.id)
                .is_some()
            || Path::new(&log.path_after)
                .symlink_metadata()
                .is_ok_and(|metadata| metadata.is_dir()))
}

pub(crate) fn is_copy_operation_log(log: &OperationLogDto) -> bool {
    matches!(
        log.operation_type.as_str(),
        "copy" | "duplicate" | "copy_replace" | "duplicate_replace"
    )
}

pub(crate) fn is_copy_replacement_log(log: &OperationLogDto) -> bool {
    matches!(
        log.operation_type.as_str(),
        "copy_replace" | "duplicate_replace"
    )
}

pub(crate) fn is_directory_copy_log(log: &OperationLogDto) -> bool {
    is_copy_operation_log(log)
        && crate::file_ops::manual_transfer::directory_tree_journal_fingerprint(
            log.target_full_hash.as_deref(),
        )
        .is_some()
}

pub(crate) fn directory_move_tree_fingerprint(log: &OperationLogDto) -> Option<&str> {
    crate::file_ops::manual_transfer::directory_tree_journal_fingerprint(
        log.target_full_hash.as_deref(),
    )
    .or_else(|| {
        (restore_volume_relation(log) == RestoreVolumeRelation::SameVolume
            && log.target_platform_file_id.is_some()
            && log.target_platform_file_id == log.source_platform_file_id)
            .then(|| crate::file_ops::manual_transfer::transfer_directory_tree_fingerprint(&log.id))
            .flatten()
    })
}

/// The forward publication is the restore source. Its ID is scoped to its
/// own volume, even when the forward move copied within a single volume.
pub(crate) fn expected_restore_identity_from_log(
    log: &OperationLogDto,
) -> Option<crate::fs_safety::ExpectedFileIdentity> {
    if log.operation_type == "replace" {
        let platform_volume_id = log.source_platform_volume_id.clone();
        let platform_file_id = platform_volume_id
            .as_ref()
            .and(log.source_platform_file_id.clone());
        return Some(crate::fs_safety::ExpectedFileIdentity {
            size: log.source_size?,
            modified_ns: None,
            platform_volume_id,
            platform_file_id,
            sample_hash: log.source_quick_hash.clone(),
            full_hash: log.source_full_hash.clone(),
        });
    }
    if is_copy_operation_log(log) {
        return Some(crate::fs_safety::ExpectedFileIdentity {
            size: log.source_size?,
            modified_ns: log
                .source_modified_ns
                .as_deref()
                .and_then(|value| value.parse::<i128>().ok()),
            platform_volume_id: log.source_platform_volume_id.clone(),
            platform_file_id: log.source_platform_file_id.clone(),
            sample_hash: log.source_quick_hash.clone(),
            full_hash: log.source_full_hash.clone(),
        });
    }
    if is_directory_move_log(log) {
        let size = fs::symlink_metadata(&log.path_after)
            .ok()
            .map(|metadata| metadata.len())
            .or(log.source_size)?;
        return Some(crate::fs_safety::ExpectedFileIdentity {
            size,
            modified_ns: None,
            platform_volume_id: log.target_platform_volume_id.clone(),
            platform_file_id: log.target_platform_file_id.clone(),
            sample_hash: None,
            full_hash: None,
        });
    }
    let platform_file_id = log
        .target_platform_volume_id
        .as_ref()
        .and(log.target_platform_file_id.clone());
    Some(crate::fs_safety::ExpectedFileIdentity {
        size: log.source_size?,
        modified_ns: None,
        platform_volume_id: log.target_platform_volume_id.clone(),
        platform_file_id,
        sample_hash: log.source_quick_hash.clone(),
        full_hash: log
            .target_full_hash
            .clone()
            .or_else(|| log.source_full_hash.clone()),
    })
}

fn physical_pair<'a>(
    volume: &'a Option<String>,
    file: &'a Option<String>,
) -> Option<(&'a str, &'a str)> {
    Some((
        volume.as_deref().filter(|v| !v.is_empty() && *v != "0")?,
        file.as_deref().filter(|v| !v.is_empty() && *v != "0")?,
    ))
}

/// A prepared claim must bind the forward publication. An older row without
/// a claim can still identify the exact object from the forward receipt.
pub(crate) fn restore_source_binding(log: &OperationLogDto) -> Option<(&str, &str)> {
    let published = if log.operation_type == "replace" || is_copy_operation_log(log) {
        physical_pair(&log.source_platform_volume_id, &log.source_platform_file_id)?
    } else {
        physical_pair(&log.target_platform_volume_id, &log.target_platform_file_id)?
    };
    if log.restore_claim_path.is_some()
        || log.restore_claim_platform_volume_id.is_some()
        || log.restore_claim_platform_file_id.is_some()
    {
        let claim = physical_pair(
            &log.restore_claim_platform_volume_id,
            &log.restore_claim_platform_file_id,
        )?;
        if claim != published {
            return None;
        }
    }
    Some(published)
}

/// Without a live publication receipt the journal can prove only physical
/// continuity from the restore source. Never substitute the original source
/// ID, or accept a new copy just because its bytes or volume match.
fn expected_restore_original_identity_from_log(
    log: &OperationLogDto,
) -> Option<crate::fs_safety::ExpectedFileIdentity> {
    let (volume, file) = restore_source_binding(log)?;
    let mut expected = restore_destination_identity(log)?;
    if expected.platform_volume_id.as_deref() != Some(volume) {
        return None;
    }
    expected.platform_file_id = Some(file.to_owned());
    Some(expected)
}

/// Expected content and destination volume only. The published file ID must
/// come from the live receipt or proven continuity on restart.
fn restore_destination_identity(
    log: &OperationLogDto,
) -> Option<crate::fs_safety::ExpectedFileIdentity> {
    let directory = is_directory_move_log(log);
    let size = if directory {
        fs::symlink_metadata(&log.path_before)
            .ok()
            .map(|metadata| metadata.len())
            .or(log.source_size)?
    } else {
        log.source_size?
    };
    let mut expected = crate::fs_safety::ExpectedFileIdentity {
        size,
        modified_ns: None,
        platform_volume_id: log.source_platform_volume_id.clone(),
        platform_file_id: None,
        sample_hash: None,
        full_hash: None,
    };
    if !directory {
        expected.sample_hash = log.source_quick_hash.clone();
        expected.full_hash = log.source_full_hash.clone();
        if log.operation_type != "replace" {
            expected.full_hash = expected.full_hash.or_else(|| log.target_full_hash.clone());
        }
    }
    Some(expected)
}

fn capture_recovery_identity(
    path: &Path,
    expected: &crate::fs_safety::ExpectedFileIdentity,
) -> Result<crate::fs_safety::ExpectedFileIdentity, crate::fs_safety::IdentityError> {
    if expected.full_hash.is_some() || expected.sample_hash.is_some() {
        crate::fs_safety::capture_identity(path, None)
    } else {
        crate::fs_safety::capture_namespace_identity_only(path, None)
    }
}

pub(crate) fn journal_identity_matches(log: &OperationLogDto, path: &Path) -> Result<bool, ()> {
    let Some(expected) = expected_identity_from_log(log) else {
        return Err(());
    };
    let capture = capture_recovery_identity(path, &expected);
    capture
        .map(|actual| crate::fs_safety::recovery_identity_matches(&expected, &actual))
        .map_err(|_| ())
}

fn is_forward_namespace_move(log: &OperationLogDto) -> bool {
    matches!(
        log.operation_type.as_str(),
        "rename" | "move" | "move_rename" | "move_to_trash"
    )
}

// Between a namespace rename and its receipt, equal bytes and timestamps
// cannot identify the target. The only recoverable case without a receipt
// is the very same physical object recorded before the move. Directory
// transfers still need the target tree proof and an explicit identity pair.
fn pending_target_identity_matches(log: &OperationLogDto, path: &Path) -> Result<bool, ()> {
    if is_forward_namespace_move(log)
        && physical_pair(&log.target_platform_volume_id, &log.target_platform_file_id).is_none()
    {
        if log.target_platform_volume_id.is_some()
            || log.target_platform_file_id.is_some()
            || log.target_full_hash.is_some()
            || physical_pair(&log.source_platform_volume_id, &log.source_platform_file_id).is_none()
            || is_directory_move_log(log)
        {
            return Err(());
        }
        return journal_identity_matches(log, path);
    }
    journal_target_identity_matches(log, path)
}

pub(crate) fn journal_target_identity_matches(
    log: &OperationLogDto,
    path: &Path,
) -> Result<bool, ()> {
    if is_directory_move_log(log) {
        let actual =
            crate::fs_safety::capture_namespace_identity_only(path, None).map_err(|_| ())?;
        if log.target_platform_volume_id.as_deref() != actual.platform_volume_id.as_deref()
            || log.target_platform_file_id.as_deref() != actual.platform_file_id.as_deref()
        {
            return Ok(false);
        }
        let Some(expected_tree) = directory_move_tree_fingerprint(log) else {
            return Err(());
        };
        let actual_tree =
            crate::file_ops::manual_transfer::directory_tree_snapshot(path).map_err(|_| ())?;
        return Ok(actual_tree == expected_tree);
    }
    let Some(size) = log.source_size else {
        return Err(());
    };
    let expected = crate::fs_safety::ExpectedFileIdentity {
        size,
        modified_ns: if log.target_platform_file_id.is_none() {
            log.source_modified_ns
                .as_deref()
                .and_then(|value| value.parse::<i128>().ok())
        } else {
            None
        },
        platform_volume_id: log.target_platform_volume_id.clone(),
        platform_file_id: log.target_platform_file_id.clone(),
        sample_hash: log.source_quick_hash.clone(),
        full_hash: log
            .target_full_hash
            .clone()
            .or_else(|| log.source_full_hash.clone()),
    };
    let capture = capture_recovery_identity(path, &expected);
    capture
        .map(|actual| crate::fs_safety::recovery_identity_matches(&expected, &actual))
        .map_err(|_| ())
}

pub(crate) fn operation_restore_identity_result(
    log: &OperationLogDto,
    path: &Path,
) -> Result<(), crate::recovery::RecoveryFailure> {
    let Some(expected) = expected_restore_identity_from_log(log) else {
        return Err(crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::RestoreSourceIdentityUnreadable,
            "restore identity is incomplete",
        ));
    };
    let actual = capture_recovery_identity(path, &expected).map_err(|error| {
        let code = match error {
            crate::fs_safety::IdentityError::SourceMissing
            | crate::fs_safety::IdentityError::Io(_) => {
                crate::recovery::RecoveryErrorCode::RestoreSourceIdentityUnreadable
            }
            crate::fs_safety::IdentityError::Symlink
            | crate::fs_safety::IdentityError::UnsupportedFileType
            | crate::fs_safety::IdentityError::DirectoryManifestNameEncodingFailed
            | crate::fs_safety::IdentityError::Cancelled
            | crate::fs_safety::IdentityError::ContentReadRejected(_) => {
                crate::recovery::RecoveryErrorCode::RestoreSourceIdentityUnreadable
            }
        };
        crate::recovery::RecoveryFailure::new(
            code,
            format!("restore source identity could not be read: {error}"),
        )
    })?;
    if !crate::fs_safety::identity_matches(&expected, &actual) {
        return Err(crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::RestoreSourceIdentityMismatch,
            "restore source identity does not match the operation journal",
        ));
    }
    if is_directory_move_log(log) || is_directory_copy_log(log) {
        let expected_tree = if is_directory_move_log(log) {
            directory_move_tree_fingerprint(log)
        } else {
            crate::file_ops::manual_transfer::directory_tree_journal_fingerprint(
                log.target_full_hash.as_deref(),
            )
        };
        let Some(expected_tree) = expected_tree else {
            return Err(crate::recovery::RecoveryFailure::new(
                crate::recovery::RecoveryErrorCode::RestoreSourceIdentityUnreadable,
                "directory restore source tree proof is missing",
            ));
        };
        let actual_tree =
            crate::file_ops::manual_transfer::directory_tree_snapshot(path).map_err(|error| {
                crate::recovery::RecoveryFailure::new(
                    crate::recovery::RecoveryErrorCode::RestoreSourceIdentityUnreadable,
                    format!("directory restore source tree could not be verified: {error}"),
                )
            })?;
        if actual_tree != expected_tree {
            return Err(crate::recovery::RecoveryFailure::new(
                crate::recovery::RecoveryErrorCode::RestoreSourceIdentityMismatch,
                "directory restore source tree no longer matches its committed journal proof",
            ));
        }
    }
    Ok(())
}

/// The old destination of a replacement is retained at a deterministic
/// private path. Older namespace-only rows do not require another content
/// scan. Rows with content proof must match it. At least one complete proof
/// must be present before the retained object can participate in restore.
pub(crate) fn replacement_backup_identity_result(
    log: &OperationLogDto,
    path: &Path,
) -> Result<(), crate::recovery::RecoveryFailure> {
    verified_replacement_backup_identity(log, path).map(|_| ())
}

pub(crate) fn verified_replacement_backup_identity(
    log: &OperationLogDto,
    path: &Path,
) -> Result<crate::fs_safety::ExpectedFileIdentity, crate::recovery::RecoveryFailure> {
    let expected_hash = log.target_full_hash.as_deref();
    let has_physical_identity =
        log.target_platform_volume_id.is_some() && log.target_platform_file_id.is_some();
    if expected_hash.is_none() && !has_physical_identity {
        return Err(crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::TargetCommittedIdentityUnreadable,
            "replacement backup identity is incomplete",
        ));
    }
    let actual = if expected_hash.is_some() {
        crate::fs_safety::capture_namespace_identity(path, None)
    } else {
        crate::fs_safety::capture_namespace_identity_only(path, None)
    }
    .map_err(|error| {
        crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::TargetCommittedIdentityUnreadable,
            format!("replacement backup identity could not be read: {error}"),
        )
    })?;
    let hash_matches =
        expected_hash.is_none_or(|expected| actual.full_hash.as_deref() == Some(expected));
    let matches = hash_matches
        && log
            .target_platform_volume_id
            .as_deref()
            .is_none_or(|expected| actual.platform_volume_id.as_deref() == Some(expected))
        && log
            .target_platform_file_id
            .as_deref()
            .is_none_or(|expected| actual.platform_file_id.as_deref() == Some(expected));
    if !matches {
        return Err(crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::TargetCommittedIdentityMismatch,
            "replacement backup identity does not match the operation journal",
        ));
    }
    Ok(actual)
}

pub(crate) fn replacement_backup_path_for_log(log: &OperationLogDto) -> PathBuf {
    let source = Path::new(&log.path_before);
    let target = Path::new(&log.path_after);
    let current = crate::fs_safety::atomic_move::replacement_backup_path(source, target);
    if replacement_backup_identity_result(log, &current).is_ok() {
        return current;
    }
    #[cfg(windows)]
    {
        let legacy = crate::fs_safety::atomic_move::legacy_replacement_backup_path(source, target);
        if replacement_backup_identity_result(log, &legacy).is_ok() {
            return legacy;
        }
    }
    current
}

pub(crate) fn operation_restore_original_identity_result(
    log: &OperationLogDto,
    path: &Path,
) -> Result<(), crate::recovery::RecoveryFailure> {
    let Some(expected) = expected_restore_original_identity_from_log(log) else {
        return Err(crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::TargetCommittedIdentityUnreadable,
            "restore original-path identity is incomplete",
        ));
    };
    let actual = capture_recovery_identity(path, &expected).map_err(|error| {
        crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::TargetCommittedIdentityUnreadable,
            format!("restore original-path identity could not be read: {error}"),
        )
    })?;
    if !crate::fs_safety::identity_matches(&expected, &actual) {
        return Err(crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::TargetCommittedIdentityMismatch,
            "restore original-path identity does not match the operation journal",
        ));
    }
    if is_directory_move_log(log) {
        let Some(expected_tree) = directory_move_tree_fingerprint(log) else {
            return Err(crate::recovery::RecoveryFailure::new(
                crate::recovery::RecoveryErrorCode::TargetCommittedIdentityUnreadable,
                "directory restore tree proof is missing",
            ));
        };
        let actual_tree =
            crate::file_ops::manual_transfer::directory_tree_snapshot(path).map_err(|error| {
                crate::recovery::RecoveryFailure::new(
                    crate::recovery::RecoveryErrorCode::TargetCommittedIdentityUnreadable,
                    format!("restored directory tree could not be verified: {error}"),
                )
            })?;
        if actual_tree != expected_tree {
            return Err(crate::recovery::RecoveryFailure::new(
                crate::recovery::RecoveryErrorCode::TargetCommittedIdentityMismatch,
                "restored directory tree does not match its committed journal proof",
            ));
        }
    }
    Ok(())
}

pub(crate) fn operation_restore_identity_matches(
    log: &OperationLogDto,
    path: &Path,
) -> Result<bool, ()> {
    match operation_restore_identity_result(log, path) {
        Ok(()) => Ok(true),
        Err(failure) => match failure.code {
            crate::recovery::RecoveryErrorCode::RestoreSourceIdentityMismatch => Ok(false),
            _ => Err(()),
        },
    }
}

pub(crate) fn operation_restore_original_identity_matches(
    log: &OperationLogDto,
    path: &Path,
) -> Result<bool, ()> {
    match operation_restore_original_identity_result(log, path) {
        Ok(()) => Ok(true),
        Err(failure) => match failure.code {
            crate::recovery::RecoveryErrorCode::TargetCommittedIdentityMismatch => Ok(false),
            _ => Err(()),
        },
    }
}

pub(crate) fn restore_claim_identity_matches(
    log: &OperationLogDto,
    path: &Path,
) -> Result<bool, ()> {
    verified_restore_claim_identity(log, path).map(|proof| proof.is_some())
}

pub(super) fn verified_restore_claim_identity(
    log: &OperationLogDto,
    path: &Path,
) -> Result<Option<crate::fs_safety::ExpectedFileIdentity>, ()> {
    let Some(size) = log.source_size else {
        return Err(());
    };
    let full_hash = log
        .restore_claim_full_hash
        .clone()
        .or_else(|| log.source_full_hash.clone());
    let (volume, file) = restore_source_binding(log).ok_or(())?;
    let expected = crate::fs_safety::ExpectedFileIdentity {
        size,
        modified_ns: None,
        platform_volume_id: Some(volume.to_owned()),
        platform_file_id: Some(file.to_owned()),
        sample_hash: log.source_quick_hash.clone(),
        full_hash,
    };
    let actual = capture_recovery_identity(path, &expected).map_err(|_| ())?;
    Ok(crate::fs_safety::recovery_identity_matches(&expected, &actual).then_some(actual))
}

pub(crate) fn operation_restore_final_identity_check(
    log: &OperationLogDto,
) -> Result<(), crate::recovery::RecoveryFailure> {
    verify_restore_publications(log, None)
}

// Only the live operation can supply these receipts. Never promote an inferred
// method, pathname observation or missing receipt to an equivalent proof.
pub(crate) fn verify_restore_publications(
    log: &OperationLogDto,
    receipts: Option<&[crate::fs_safety::PublishedObjectReceipt]>,
) -> Result<(), crate::recovery::RecoveryFailure> {
    use crate::fs_safety::AtomicMoveMethod;
    let mismatch = || {
        crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::TargetCommittedIdentityMismatch,
            "restore commit method or physical object differs from the publication proof",
        )
    };
    let primary = !is_copy_operation_log(log);
    let backup = is_replacement_log(log);
    if primary && restore_source_binding(log).is_none() {
        return Err(mismatch());
    }
    if let Some(receipts) = receipts {
        if receipts.len() != usize::from(primary) + usize::from(backup) {
            return Err(mismatch());
        }
        for (index, receipt) in receipts.iter().enumerate() {
            let restoring_backup = !primary || index > 0;
            let path = if restoring_backup {
                &log.path_after
            } else {
                &log.path_before
            };
            let current = crate::fs_safety::capture_namespace_identity_only(Path::new(path), None)
                .map_err(|_| mismatch())?;
            let id = &receipt.identity;
            let published =
                physical_pair(&id.platform_volume_id, &id.platform_file_id).ok_or_else(mismatch)?;
            if current.platform_volume_id != id.platform_volume_id
                || current.platform_file_id != id.platform_file_id
                || (!receipt.is_directory
                    && (current.size != id.size || current.modified_ns != id.modified_ns))
                || receipt.method == AtomicMoveMethod::PermanentDeleteQuarantine
            {
                return Err(mismatch());
            }
            let origin = if restoring_backup {
                physical_pair(&log.target_platform_volume_id, &log.target_platform_file_id)
            } else {
                restore_source_binding(log)
            };
            if receipt.method == AtomicMoveMethod::SameVolumeNoReplace && origin != Some(published)
            {
                return Err(mismatch());
            }
        }
    }
    if backup {
        if receipts.is_none()
            && physical_pair(&log.target_platform_volume_id, &log.target_platform_file_id).is_none()
        {
            return Err(mismatch());
        }
        let mut proof = log.clone();
        if let Some(receipt) = receipts.and_then(|r| r.last()) {
            // The backup may have been recreated on a portable volume.
            proof
                .target_platform_volume_id
                .clone_from(&receipt.identity.platform_volume_id);
            proof
                .target_platform_file_id
                .clone_from(&receipt.identity.platform_file_id);
        }
        replacement_backup_identity_result(&proof, Path::new(&log.path_after))?;
        if !primary {
            return Ok(());
        }
        if receipts.is_none() {
            return operation_restore_original_identity_result(log, Path::new(&log.path_before));
        }
    }
    if is_copy_operation_log(log) {
        return match fs::symlink_metadata(&log.path_after) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Ok(_) => Err(crate::recovery::RecoveryFailure::new(
                crate::recovery::RecoveryErrorCode::RestoreSourcePathReappeared,
                "copied target still exists after undo; preserve it and review the operation",
            )),
            Err(error) => Err(crate::recovery::RecoveryFailure::new(
                crate::recovery::RecoveryErrorCode::RestoreSourceIdentityUnreadable,
                format!("copied target absence could not be verified: {error}"),
            )),
        };
    }
    let source = Path::new(&log.path_after);
    if !backup {
        match fs::symlink_metadata(source) {
        Ok(_) if log.operation_type == "rename"
            && crate::fs_safety::case_alias(Path::new(&log.path_before), source) => {}
        Ok(_) => {
            return Err(crate::recovery::RecoveryFailure::new(
                crate::recovery::RecoveryErrorCode::RestoreSourcePathReappeared,
                "restore source path reappeared after the filesystem commit; preserve the restore claim and review both paths",
            ))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(crate::recovery::RecoveryFailure::new(
                crate::recovery::RecoveryErrorCode::RestoreSourceIdentityUnreadable,
                format!("restore source absence could not be verified: {error}"),
            ))
        }
    }
    }
    let target = Path::new(&log.path_before);
    let Some(receipt) = receipts.and_then(|r| r.first()) else {
        return operation_restore_original_identity_result(log, target);
    };
    let mut expected = restore_destination_identity(log).ok_or_else(|| {
        crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::TargetCommittedIdentityUnreadable,
            "restore target identity is incomplete",
        )
    })?;
    if !backup
        && expected.platform_volume_id.is_some()
        && expected.platform_volume_id != receipt.identity.platform_volume_id
    {
        return Err(mismatch());
    }
    // Only a live replacement receipt can supply a different volume.
    // Restart still requires the original journaled volume and file ID.
    expected
        .platform_volume_id
        .clone_from(&receipt.identity.platform_volume_id);
    expected
        .platform_file_id
        .clone_from(&receipt.identity.platform_file_id);
    let actual = capture_recovery_identity(target, &expected).map_err(|error| {
        crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::TargetCommittedIdentityUnreadable,
            format!("restore target identity could not be read: {error}"),
        )
    })?;
    if !crate::fs_safety::identity_matches(&expected, &actual) {
        return Err(crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::TargetCommittedIdentityMismatch,
            "restore target identity does not match the operation journal",
        ));
    }
    Ok(())
}

pub(crate) fn validate_operation_restore_final_identity(
    log: &OperationLogDto,
    receipts: Option<&[crate::fs_safety::PublishedObjectReceipt]>,
) -> Result<(), String> {
    verify_restore_publications(log, receipts).map_err(|failure| failure.message())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OperationJournalPathState {
    Missing,
    Matches,
    Mismatch,
    Unreadable,
}

pub(crate) fn operation_journal_path_state(
    path: &Path,
    identity_matches: impl FnOnce(&Path) -> Result<bool, ()>,
) -> OperationJournalPathState {
    classify_operation_journal_path_state(fs::symlink_metadata(path), || identity_matches(path))
}

pub(crate) fn classify_operation_journal_path_state(
    metadata: Result<fs::Metadata, io::Error>,
    identity_matches: impl FnOnce() -> Result<bool, ()>,
) -> OperationJournalPathState {
    match metadata {
        Ok(_) => match identity_matches() {
            Ok(true) => OperationJournalPathState::Matches,
            Ok(false) => OperationJournalPathState::Mismatch,
            Err(()) => OperationJournalPathState::Unreadable,
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => OperationJournalPathState::Missing,
        Err(_) => OperationJournalPathState::Unreadable,
    }
}

// Both paths can resolve after a case-only rename. Count a spelling as absent
// only after both identity checks and an exact on-disk name check succeeded.
fn rename_path_states(
    log: &OperationLogDto,
    before: OperationJournalPathState,
    after: OperationJournalPathState,
) -> (OperationJournalPathState, OperationJournalPathState) {
    use OperationJournalPathState::{Matches, Missing};
    if log.operation_type == "rename" && before == Matches && after == Matches {
        let (a, b) = (Path::new(&log.path_before), Path::new(&log.path_after));
        if crate::fs_safety::case_alias(a, b) {
            return (Matches, Missing);
        }
        if crate::fs_safety::case_alias(b, a) {
            return (Missing, Matches);
        }
    }
    (before, after)
}
