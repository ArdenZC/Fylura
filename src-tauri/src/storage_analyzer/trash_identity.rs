//! Bind live Safe Trash transfers and validate historical recovery evidence.
use super::*;

fn valid_ids(volume: Option<&str>, file: Option<&str>) -> bool {
    [volume, file]
        .into_iter()
        .all(|id| id.is_some_and(|value| !value.is_empty() && value != "0"))
}

pub(super) fn bind_trash_publication(
    item: &mut CleanupTrashItem,
    receipt: &crate::fs_safety::PublishedObjectReceipt,
) -> Result<(), crate::fs_safety::AtomicMoveError> {
    use crate::fs_safety::AtomicMoveError::TargetCommittedIdentityMismatch;
    let id = &receipt.identity;
    if !valid_ids(
        id.platform_volume_id.as_deref(),
        id.platform_file_id.as_deref(),
    ) || (receipt.method == AtomicMoveMethod::SameVolumeNoReplace
        && (id.platform_volume_id != item.source_platform_volume_id
            || id.platform_file_id != item.source_platform_file_id))
        || (!receipt.is_directory && id.size != item.size)
    {
        return Err(TargetCommittedIdentityMismatch);
    }
    item.trash_platform_volume_id
        .clone_from(&id.platform_volume_id);
    item.trash_platform_file_id.clone_from(&id.platform_file_id);
    item.trash_modified_ns = id.modified_ns.map(|value| value.to_string());
    // Carry the source digest only when its publication has actually been
    // verified. A subsequent pathname observation must match this receipt.
    item.trash_quick_hash.clone_from(&item.source_quick_hash);
    item.trash_full_hash.clone_from(&item.source_full_hash);
    Ok(())
}

pub(super) fn verified_trash_destination(
    item: &CleanupTrashItem,
    method: AtomicMoveMethod,
    volume: Option<&str>,
) -> Result<crate::file_ops::FileIdentityFingerprint, String> {
    let path = Path::new(&item.trash_path);
    let file = item.source_platform_file_id.as_deref();
    let same = method == AtomicMoveMethod::SameVolumeNoReplace;
    if !valid_ids(
        item.trash_platform_volume_id.as_deref(),
        item.trash_platform_file_id.as_deref(),
    ) || (same
        && (item.trash_platform_volume_id.as_deref() != volume
            || item.trash_platform_file_id.as_deref() != file))
    {
        return Err("Safe Trash publication proof unavailable".into());
    }
    // Atomic move verified the full digest through its retained claim. Only
    // the very same regular object can inherit it at journal publication.
    if cfg!(windows)
        && same
        && item.source_full_hash.is_some()
        && item.source_modified_ns.is_some()
        && [volume, file]
            .into_iter()
            .all(|id| id.is_some_and(|v| !v.is_empty() && v != "0"))
    {
        let (meta, current) = crate::fs_safety::physical::capture_library_observation(path)
            .map_err(|error| error.to_string())?;
        if current.platform_volume_id.as_deref() != volume
            || current.platform_file_id.as_deref() != file
        {
            return Err("Safe Trash destination was replaced".into());
        }
        if meta.is_file() {
            if current.size != item.size
                || current.modified_ns.map(|ns| ns.to_string()) != item.source_modified_ns
            {
                return Err("Safe Trash destination version changed".into());
            }
            return Ok(crate::file_ops::FileIdentityFingerprint {
                size: current.size,
                modified_ns: current.modified_ns.map(i128::from),
                platform_volume_id: current.platform_volume_id,
                platform_file_id: current.platform_file_id,
                quick_hash: item.source_quick_hash.clone(),
                full_hash: item.source_full_hash.clone(),
            });
        }
    }
    let actual = safe_trash_operation_fingerprint(
        path,
        item.source_full_hash.as_deref(),
        item.source_quick_hash.as_deref(),
    )?;
    if !cleanup_physical_identity_matches(
        item.trash_platform_volume_id.as_deref(),
        item.trash_platform_file_id.as_deref(),
        &actual,
    ) {
        return Err("Safe Trash destination was replaced".into());
    }
    Ok(actual)
}

pub(super) fn safe_trash_operation_fingerprint(
    path: &Path,
    full_hash: Option<&str>,
    quick_hash: Option<&str>,
) -> Result<crate::file_ops::FileIdentityFingerprint, String> {
    if full_hash.is_some() || quick_hash.is_some() || !cfg!(target_os = "macos") {
        crate::file_ops::file_identity_fingerprint(path)
    } else {
        crate::file_ops::file_namespace_fingerprint(path)
    }
}

pub(super) fn cleanup_physical_identity_matches(
    expected_volume: Option<&str>,
    expected_file: Option<&str>,
    actual: &crate::file_ops::FileIdentityFingerprint,
) -> bool {
    if cfg!(target_os = "macos") {
        return matches!(
            (
                expected_volume,
                expected_file,
                actual.platform_volume_id.as_deref(),
                actual.platform_file_id.as_deref(),
            ),
            (Some(expected_volume), Some(expected_file), Some(actual_volume), Some(actual_file))
                if expected_volume == actual_volume && expected_file == actual_file
        );
    }

    expected_volume.is_none_or(|expected| actual.platform_volume_id.as_deref() == Some(expected))
        && expected_file.is_none_or(|expected| actual.platform_file_id.as_deref() == Some(expected))
}

pub(super) fn cleanup_has_explicit_macos_identity_provenance(item: &CleanupTrashItem) -> bool {
    // Schema 35 makes the source volume the persisted proof that the
    // physical IDs came from an explicit macOS capture. Trash/Claim IDs
    // alone are historical evidence and cannot establish that provenance.
    !cfg!(target_os = "macos") || item.source_platform_volume_id.is_some()
}

fn cleanup_claim_source_volume_id(item: &CleanupTrashItem) -> Option<&str> {
    if matches!(
        item.identity_status.as_str(),
        "restore_pending" | "restore_pending_recovery"
    ) {
        item.trash_platform_volume_id.as_deref()
    } else {
        item.source_platform_volume_id.as_deref()
    }
}

pub(super) fn safe_trash_identity_matches(item: &CleanupTrashItem, path: &Path) -> bool {
    if item.identity_status != "verified"
        || !valid_ids(
            item.trash_platform_volume_id.as_deref(),
            item.trash_platform_file_id.as_deref(),
        )
    {
        return false;
    }
    if !cleanup_has_explicit_macos_identity_provenance(item) {
        return false;
    }
    if !cfg!(target_os = "macos") && item.trash_full_hash.is_none() {
        return false;
    }
    let Ok(actual) = safe_trash_operation_fingerprint(
        path,
        item.trash_full_hash.as_deref(),
        item.trash_quick_hash.as_deref(),
    ) else {
        return false;
    };
    if actual.size != item.size
        || item
            .trash_full_hash
            .as_deref()
            .is_some_and(|expected| actual.full_hash.as_deref() != Some(expected))
    {
        return false;
    }
    if let Some(expected_quick_hash) = item.trash_quick_hash.as_deref() {
        if actual.quick_hash.as_deref() != Some(expected_quick_hash) {
            return false;
        }
    }
    cleanup_physical_identity_matches(
        item.trash_platform_volume_id.as_deref(),
        item.trash_platform_file_id.as_deref(),
        &actual,
    )
}

pub(super) fn safe_trash_restore_source_identity_check(
    item: &CleanupTrashItem,
    path: &Path,
) -> Result<bool, crate::recovery::RecoveryFailure> {
    if item.identity_status != "verified"
        || !valid_ids(
            item.trash_platform_volume_id.as_deref(),
            item.trash_platform_file_id.as_deref(),
        )
    {
        return Err(crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::ManualReviewRequired,
            "Safe Trash item has no verified identity fingerprint",
        ));
    }
    if !cleanup_has_explicit_macos_identity_provenance(item) {
        return Err(crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::RestoreSourceIdentityUnreadable,
            "Safe Trash item lacks explicit macOS source identity provenance",
        ));
    }
    if !cfg!(target_os = "macos") && item.trash_full_hash.is_none() {
        return Err(crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::ClaimIdentityUnreadable,
            "Safe Trash item full hash is missing",
        ));
    }
    let actual = safe_trash_operation_fingerprint(
        path,
        item.trash_full_hash.as_deref(),
        item.trash_quick_hash.as_deref(),
    )
    .map_err(|error| {
        crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::ClaimIdentityUnreadable,
            format!("Safe Trash item identity could not be read: {error}"),
        )
    })?;
    let matches = actual.size == item.size
        && restore_version_matches(item, &actual)
        && item
            .trash_quick_hash
            .as_deref()
            .is_none_or(|expected| actual.quick_hash.as_deref() == Some(expected))
        && item
            .trash_full_hash
            .as_deref()
            .is_none_or(|expected| actual.full_hash.as_deref() == Some(expected))
        && cleanup_physical_identity_matches(
            item.trash_platform_volume_id.as_deref(),
            item.trash_platform_file_id.as_deref(),
            &actual,
        );
    if !matches {
        return Err(crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::ClaimIdentityMismatch,
            "Safe Trash item identity changed; automatic restore is blocked for manual review",
        ));
    }
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::ClaimIdentityUnreadable,
            format!("Safe Trash item type could not be read: {error}"),
        )
    })?;
    Ok(metadata.is_dir())
}

// A receipt is produced by the filesystem publisher. Validate it before
// the copy path is allowed to retire the claimed Trash object.
pub(super) fn validate_restore_publication(
    item: &CleanupTrashItem,
    expected_is_dir: bool,
    receipt: &crate::fs_safety::PublishedObjectReceipt,
) -> Result<(), crate::fs_safety::AtomicMoveError> {
    let id = &receipt.identity;
    let method_ok = match receipt.method {
        AtomicMoveMethod::SameVolumeNoReplace => {
            id.platform_volume_id == item.trash_platform_volume_id
                && id.platform_file_id == item.trash_platform_file_id
        }
        AtomicMoveMethod::CrossVolumeCopyCommit => true,
        AtomicMoveMethod::PermanentDeleteQuarantine => false,
    };
    if !method_ok
        || expected_is_dir != receipt.is_directory
        || (!expected_is_dir && id.size != item.size)
        || !valid_ids(
            id.platform_volume_id.as_deref(),
            id.platform_file_id.as_deref(),
        )
    {
        return Err(crate::fs_safety::AtomicMoveError::TargetCommittedIdentityMismatch);
    }
    Ok(())
}

pub(super) fn safe_trash_restore_identity_check(
    item: &CleanupTrashItem,
    path: &Path,
    expected_is_dir: bool,
    method: AtomicMoveMethod,
    publication: Option<&crate::fs_safety::PublishedObjectReceipt>,
) -> Result<(), crate::recovery::RecoveryFailure> {
    if !path_confirmed_missing(Path::new(&item.trash_path))
        || item
            .source_claim_path
            .as_deref()
            .is_none_or(|path| !path_confirmed_missing(Path::new(path)))
    {
        return Err(crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::TargetCommittedSourceCleanupPending,
            "Safe Trash source or restore claim is still present or cannot be checked",
        ));
    }
    if !cfg!(target_os = "macos") && item.trash_full_hash.is_none() {
        return Err(crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::TargetCommittedIdentityUnreadable,
            "Safe Trash restore identity is incomplete",
        ));
    }
    let actual = safe_trash_operation_fingerprint(
        path,
        item.trash_full_hash.as_deref(),
        item.trash_quick_hash.as_deref(),
    )
    .map_err(|error| {
        crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::TargetCommittedIdentityUnreadable,
            format!("restored target identity could not be read: {error}"),
        )
    })?;
    if !publication.is_some_and(|receipt| {
        let id = &receipt.identity;
        receipt.method == method
            && validate_restore_publication(item, expected_is_dir, receipt).is_ok()
            && id.platform_volume_id == actual.platform_volume_id
            && id.platform_file_id == actual.platform_file_id
            && id.modified_ns == actual.modified_ns
    }) {
        return Err(crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::TargetCommittedIdentityMismatch,
            "restored target does not match the verified publication",
        ));
    }
    let actual_is_dir = fs::symlink_metadata(path)
        .map(|metadata| metadata.is_dir())
        .map_err(|error| {
            crate::recovery::RecoveryFailure::new(
                crate::recovery::RecoveryErrorCode::TargetCommittedIdentityUnreadable,
                format!("restored target type could not be read: {error}"),
            )
        })?;
    safe_trash_restore_target_identity_matches(
        item,
        &actual,
        actual_is_dir,
        expected_is_dir,
        method,
    )
}

pub(super) fn safe_trash_restore_target_identity_matches(
    item: &CleanupTrashItem,
    actual: &crate::file_ops::FileIdentityFingerprint,
    actual_is_dir: bool,
    expected_is_dir: bool,
    method: AtomicMoveMethod,
) -> Result<(), crate::recovery::RecoveryFailure> {
    if actual.size != item.size || actual_is_dir != expected_is_dir {
        return Err(crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::TargetCommittedIdentityMismatch,
            "restored target content or object type does not match the Safe Trash journal",
        ));
    }
    if let Some(expected_hash) = item.trash_full_hash.as_deref() {
        let Some(actual_full_hash) = actual.full_hash.as_deref() else {
            return Err(crate::recovery::RecoveryFailure::new(
                crate::recovery::RecoveryErrorCode::TargetCommittedIdentityUnreadable,
                "restored target full hash could not be read",
            ));
        };
        if actual_full_hash != expected_hash {
            return Err(crate::recovery::RecoveryFailure::new(
                crate::recovery::RecoveryErrorCode::TargetCommittedIdentityMismatch,
                "restored target full hash does not match the Safe Trash journal",
            ));
        }
    }
    if let Some(expected_quick_hash) = item.trash_quick_hash.as_deref() {
        let Some(actual_quick_hash) = actual.quick_hash.as_deref() else {
            return Err(crate::recovery::RecoveryFailure::new(
                crate::recovery::RecoveryErrorCode::TargetCommittedIdentityUnreadable,
                "restored target quick hash could not be read",
            ));
        };
        if actual_quick_hash != expected_quick_hash {
            return Err(crate::recovery::RecoveryFailure::new(
                crate::recovery::RecoveryErrorCode::TargetCommittedIdentityMismatch,
                "restored target quick hash does not match the Safe Trash journal",
            ));
        }
    }

    // LocalPortable can Copy-Commit on one volume. The live receipt pins
    // the destination. Only a rename must preserve the source's file ID.
    if !valid_ids(
        actual.platform_volume_id.as_deref(),
        actual.platform_file_id.as_deref(),
    ) || !valid_ids(
        item.trash_platform_volume_id.as_deref(),
        item.trash_platform_file_id.as_deref(),
    ) {
        return Err(crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::TargetCommittedIdentityUnreadable,
            "restored target or Safe Trash physical identity is unavailable",
        ));
    }
    if method != AtomicMoveMethod::CrossVolumeCopyCommit
        && (method != AtomicMoveMethod::SameVolumeNoReplace
            || !cleanup_physical_identity_matches(
                item.trash_platform_volume_id.as_deref(),
                item.trash_platform_file_id.as_deref(),
                actual,
            ))
    {
        return Err(crate::recovery::RecoveryFailure::new(
            crate::recovery::RecoveryErrorCode::TargetCommittedIdentityMismatch,
            "restored target physical identity does not match the Safe Trash rename",
        ));
    }
    Ok(())
}

// macOS may journal a namespace version without reading file contents.
// Do not treat a missing or changed version as evidence for a restart.
fn restore_version_matches(
    item: &CleanupTrashItem,
    actual: &crate::file_ops::FileIdentityFingerprint,
) -> bool {
    item.trash_full_hash.is_some()
        || item
            .trash_modified_ns
            .as_deref()
            .and_then(|ns| ns.parse::<i128>().ok())
            .is_some_and(|ns| actual.modified_ns == Some(ns))
}

pub(super) fn restore_claim_proof_complete(item: &CleanupTrashItem) -> bool {
    valid_ids(
        item.trash_platform_volume_id.as_deref(),
        item.trash_platform_file_id.as_deref(),
    ) && item.claim_platform_file_id == item.trash_platform_file_id
        && item.claim_full_hash == item.trash_full_hash
        && item
            .source_claim_path
            .as_deref()
            .is_some_and(|path| Path::new(path).is_absolute())
        && item
            .claim_created_at
            .as_deref()
            .is_some_and(|stamp| !stamp.is_empty())
}

pub(super) fn pending_safe_trash_source_identity_matches(
    item: &CleanupTrashItem,
    path: &Path,
) -> Result<bool, ()> {
    // During Restore the published source is the verified Trash object.
    // An unrelated original pathname can never establish a successful restore.
    if matches!(
        item.identity_status.as_str(),
        "restore_pending" | "restore_pending_recovery"
    ) {
        // Schema 53 has no independent slot for a restored copy. Neither
        // the old original-path fingerprint nor equal bytes prove publication.
        // Only the very same journaled Trash object can prove continuity.
        return pending_safe_trash_target_identity_matches(item, path);
    }
    pending_identity_matches(
        item,
        path,
        item.source_full_hash.as_deref(),
        item.source_quick_hash.as_deref(),
        item.source_platform_volume_id.as_deref(),
        item.source_platform_file_id.as_deref(),
    )
}

pub(super) fn pending_safe_trash_target_identity_matches(
    item: &CleanupTrashItem,
    path: &Path,
) -> Result<bool, ()> {
    pending_identity_matches(
        item,
        path,
        item.trash_full_hash.as_deref(),
        item.trash_quick_hash.as_deref(),
        item.trash_platform_volume_id.as_deref(),
        item.trash_platform_file_id.as_deref(),
    )
}

pub(super) fn pending_safe_trash_claim_identity_matches(
    item: &CleanupTrashItem,
    path: &Path,
) -> Result<bool, ()> {
    let restore = matches!(
        item.identity_status.as_str(),
        "restore_pending" | "restore_pending_recovery"
    );
    let (full, quick) = if restore {
        (
            item.trash_full_hash.as_deref(),
            item.trash_quick_hash
                .as_deref()
                .or(item.source_quick_hash.as_deref()),
        )
    } else {
        (
            item.source_full_hash.as_deref(),
            item.source_quick_hash.as_deref(),
        )
    };
    pending_identity_matches(
        item,
        path,
        item.claim_full_hash.as_deref().or(full),
        quick,
        cleanup_claim_source_volume_id(item),
        item.claim_platform_file_id.as_deref(),
    )
}

// Reopening a journal is never eligible for live move proof reuse.
fn pending_identity_matches(
    item: &CleanupTrashItem,
    path: &Path,
    full: Option<&str>,
    quick: Option<&str>,
    volume: Option<&str>,
    file: Option<&str>,
) -> Result<bool, ()> {
    if !valid_ids(volume, file) {
        return Ok(false);
    }
    if !cleanup_has_explicit_macos_identity_provenance(item)
        || (!cfg!(target_os = "macos") && full.is_none())
    {
        return Err(());
    }
    let actual = safe_trash_operation_fingerprint(path, full, quick).map_err(|_| ())?;
    let restoring = matches!(
        item.identity_status.as_str(),
        "restore_pending" | "restore_pending_recovery"
    );
    Ok(actual.size == item.size
        && (!restoring || restore_version_matches(item, &actual))
        && full.is_none_or(|hash| actual.full_hash.as_deref() == Some(hash))
        && quick.is_none_or(|hash| actual.quick_hash.as_deref() == Some(hash))
        && cleanup_physical_identity_matches(volume, file, &actual))
}
