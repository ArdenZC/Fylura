use super::*;

pub(crate) fn is_replacement_log(log: &OperationLogDto) -> bool {
    log.operation_type == "replace" || is_copy_replacement_log(log)
}

// A pending copy replacement has three distinct objects. source_* still
// describes the user's untouched file, claim_* describes its staged copy,
// and target_* describes the old destination, even after it becomes a backup.
fn claimed_object_matches(log: &OperationLogDto, path: &Path) -> Result<bool, ()> {
    let expected = crate::fs_safety::ExpectedFileIdentity {
        size: log.source_size.ok_or(())?,
        platform_file_id: Some(log.claim_platform_file_id.clone().ok_or(())?),
        platform_volume_id: Some(log.claim_platform_volume_id.clone().ok_or(())?),
        modified_ns: None,
        sample_hash: log.source_quick_hash.clone(),
        full_hash: log
            .claim_full_hash
            .clone()
            .or_else(|| log.source_full_hash.clone()),
    };
    let actual = capture_recovery_identity(path, &expected).map_err(|_| ())?;
    Ok(crate::fs_safety::identity_matches(&expected, &actual))
}

fn record_verified_backup(log: &mut OperationLogDto, backup: &Path) {
    // Expose the verified backup through the existing manual History actions.
    // Do not replace the source claim, which can still hold a different object.
    log.operation_phase = "manual_review".into();
    log.restore_status = "manual_review".into();
    log.restore_phase = "manual_review".into();
    log.restore_error = Some(
        "Replacement backup retained. Review the destination and source before recovering it."
            .into(),
    );
    log.restore_claim_path = Some(normalize_path(backup));
    log.restore_claim_created_at = log.claim_created_at.clone();
    log.restore_claim_platform_file_id = log.target_platform_file_id.clone();
    log.restore_claim_platform_volume_id = log.target_platform_volume_id.clone();
    log.restore_claim_full_hash = log.target_full_hash.clone();
}

pub(crate) fn retain_verified_replacement_backup(log: &mut OperationLogDto) {
    let backup = replacement_backup_path_for_log(log);
    if replacement_backup_identity_result(log, &backup).is_ok() {
        record_verified_backup(log, &backup);
    }
}

pub(super) fn reconcile(log: &mut OperationLogDto) {
    use OperationJournalPathState::{Matches, Missing, Unreadable};
    log.can_restore = false;
    log.can_undo = false;
    let copy = is_copy_replacement_log(log);
    let before = Path::new(&log.path_before);
    let after = Path::new(&log.path_after);
    let backup = replacement_backup_path_for_log(log);
    let old_target = |path: &Path| {
        replacement_backup_identity_result(log, path)
            .map(|_| true)
            .map_err(|_| ())
    };
    let backup_state = operation_journal_path_state(&backup, old_target);
    let before_state =
        operation_journal_path_state(before, |path| claimed_object_matches(log, path));
    let claim_state = log.source_claim_path.as_deref().map_or(Unreadable, |path| {
        operation_journal_path_state(Path::new(path), |path| claimed_object_matches(log, path))
    });
    let original_intact = !copy
        || (log.source_platform_file_id.is_some()
            && log.source_platform_volume_id.is_some()
            && journal_identity_matches(log, Path::new(&log.source_path)) == Ok(true));
    let source_resolved = original_intact && claim_state == Missing;
    if source_resolved
        && backup_state == Missing
        && before_state == if copy { Missing } else { Matches }
        && operation_journal_path_state(after, old_target) == Matches
    {
        log.status = "failed".into();
        log.operation_phase = "rolled_back".into();
        log.error_message =
            Some("Interrupted replacement left the source and old destination intact.".into());
        return;
    }
    if source_resolved
        && log.operation_phase == "completed"
        && backup_state == Matches
        && before_state == Missing
        && operation_journal_path_state(after, |path| claimed_object_matches(log, path)) == Matches
    {
        if copy {
            log.source_platform_file_id = log.claim_platform_file_id.clone();
            log.source_platform_volume_id = log.claim_platform_volume_id.clone();
            log.source_modified_ns = None;
        }
        log.status = "success".into();
        log.can_restore = true;
        log.can_undo = true;
        log.error_message = None;
        return;
    }
    log.status = "manual_review".into();
    log.operation_phase = "manual_review".into();
    log.error_message = Some("Interrupted replacement requires review of the source, claim, destination and retained backup.".into());
    if backup_state == Matches {
        record_verified_backup(log, &backup);
    }
}
