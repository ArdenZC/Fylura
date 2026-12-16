use super::*;

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum CaptureIntent {
    Sources(CaptureRequest),
    #[cfg(windows)]
    Resume {
        #[serde(rename = "resumeLogId")]
        log_id: String,
        #[serde(rename = "destinationDirectory")]
        destination: String,
        restart: bool,
    },
    Retry {
        #[serde(rename = "retryLogId")]
        retry_log_id: String,
        action: String,
        #[serde(rename = "destinationDirectory")]
        destination_directory: String,
    },
}

impl FileWorkspaceRuntime {
    pub(crate) fn capture_intent(
        &self,
        intent: CaptureIntent,
    ) -> Result<Vec<TransferTicket>, String> {
        let (id, action, destination, resume) = match intent {
            #[cfg(windows)]
            CaptureIntent::Resume {
                log_id,
                destination,
                restart,
            } => (log_id, "copy".into(), destination, Some(restart)),
            CaptureIntent::Sources(request) => return self.capture_transfer(request),
            CaptureIntent::Retry {
                retry_log_id,
                action,
                destination_directory,
            } => (retry_log_id, action, destination_directory, None::<bool>),
        };
        let denied = "transfer_retry_source_changed";
        let rows = self
            .inner
            .database
            .get_operation_logs_by_ids(&[id])
            .map_err(|_| denied)?;
        let [log] = rows.as_slice() else {
            return Err(denied.into());
        };
        let source = Path::new(&log.path_before);
        let target = Path::new(&log.path_after);
        let parent = target.parent().ok_or(denied)?;
        let permitted = if resume.is_some() {
            log.status == "manual_review"
                && log.operation_type == "copy"
                && log
                    .target_full_hash
                    .as_deref()
                    .is_some_and(|h| h.starts_with("copy-range-v1:"))
        } else {
            log.status == "failed" && log.operation_phase == "rolled_back"
        };
        if !permitted
            || !matches!(action.as_str(), "copy" | "move" | "duplicate")
            || log.operation_type != action
            || parent != Path::new(&destination)
            || !target.is_absolute()
            || !source.is_absolute()
            || (action != "duplicate" && target.file_name() != source.file_name())
            || log.source_platform_file_id.is_none()
            || log.source_platform_volume_id.is_none()
            || log.source_modified_ns.is_none()
            || !source.is_file()
        {
            return Err(denied.into());
        }
        let _parent = VerifiedDirectory::open_existing(parent).map_err(|_| denied)?;
        #[cfg(windows)]
        if resume.is_some()
            && !crate::fs_safety::copy_commit::checkpoint::matches_parent(
                &_parent,
                log.target_full_hash.as_deref(),
            )
        {
            return Err("transfer_retry_target_changed".into());
        }
        if path_entry_exists(target)? {
            return Err("transfer_retry_target_changed".into());
        }
        let mut captured = self.capture_transfer_source(
            source.into(),
            crate::file_ops::RECOVERY_ACTION_FILE_ID.into(),
            None,
            None,
        )?;
        let identity = &captured.identity;
        if captured.ticket.is_directory
            || identity.platform_file_id != log.source_platform_file_id
            || identity.platform_volume_id != log.source_platform_volume_id
            || Some(identity.size) != log.source_size
            || identity.modified_ns.map(|n| n.to_string()) != log.source_modified_ns
            || !crate::file_ops::recovery::journal_identity_matches(log, source).unwrap_or(false)
        {
            return Err(denied.into());
        }
        if let Some(restart) = resume {
            captured.continuation = Some((log.id.clone(), restart));
        }
        self.register_transfer_sources(vec![captured], Vec::new())
    }
}

#[cfg(windows)]
pub(super) fn continuation(
    db: &Database,
    sources: &[Source],
) -> Result<Option<(OperationLogDto, bool)>, String> {
    let Some((id, restart)) = sources.iter().find_map(|s| s.continuation.as_ref()) else {
        return Ok(None);
    };
    let log = db
        .get_operation_log_by_id(id)
        .map_err(|_| "transfer_reference_expired")?
        .ok_or("transfer_reference_expired")?;
    if log.status != "manual_review"
        || log.operation_type != "copy"
        || !log
            .target_full_hash
            .as_deref()
            .is_some_and(|s| s.starts_with("copy-range-v1:"))
    {
        return Err("transfer_reference_expired".into());
    }
    Ok(Some((log, *restart)))
}
