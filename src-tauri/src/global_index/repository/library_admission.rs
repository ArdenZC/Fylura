use super::*;

#[derive(Default, Debug)]
pub(crate) struct LibraryAdmission {
    pub(crate) queued: usize,
    pub(crate) blocker: Option<&'static str>,
}

/// Both plan analysis and explicit classification resolve current, non-stale
/// library ids inside the same queue transaction. Never trust a cached path.
pub(crate) fn enqueue_managed_ai_for_library_files<'a>(
    transaction: &Transaction<'_>,
    file_ids: impl IntoIterator<Item = &'a str>,
    force: bool,
) -> Result<LibraryAdmission, DbError> {
    let scopes = load_enabled_scope_policies(transaction)?;
    if scopes.is_empty() {
        return Ok(LibraryAdmission {
            queued: 0,
            blocker: Some("managed_ai_scope_missing"),
        });
    }
    let mut result = LibraryAdmission::default();
    let mut requested = false;
    let mut file =
        transaction.prepare("SELECT path,name,size,mtime,matched_rules FROM files WHERE id=?1 AND is_stale=0 AND is_dir=0")?;
    let mut current=transaction.prepare(
        "SELECT entry.volume_id, entry.platform_file_id, entry.parent_platform_file_id, entry.name,
         entry.path, entry.extension, entry.is_directory, entry.size, entry.created_at_fs, entry.modified_at_fs,
         entry.file_attributes, entry.is_hidden, entry.is_system, entry.source_provider, entry.last_seen_at, entry.id
         FROM global_entries entry JOIN global_volumes volume ON volume.id=entry.volume_id
         WHERE entry.path_normalized=?1 AND entry.is_stale=0 AND entry.is_directory=0
         AND volume.enabled=1 AND (volume.platform!='windows' OR volume.scope_authorization_state='authorized')
         AND entry.scope_decision IN ('include','undetermined')
         AND EXISTS (SELECT 1 FROM managed_entries membership
                     WHERE membership.global_entry_id=entry.id
                       AND membership.managed_scope_id=?2 AND membership.enabled=1)
         AND NOT EXISTS (SELECT 1 FROM global_entries other
              WHERE other.path_normalized=entry.path_normalized AND other.is_stale=0 AND other.id<>entry.id)
         LIMIT 1")?;
    for id in file_ids {
        requested = true;
        let Some((path, name, size, mtime, markers)) = file
            .query_row([id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })
            .optional()?
        else {
            result.blocker.get_or_insert("library_file_unavailable");
            continue;
        };
        if crate::db::has_user_classification(&markers) {
            result
                .blocker
                .get_or_insert("managed_ai_user_classification_protected");
            continue;
        }
        let normalized = normalize_path(&path);
        let Some(scope) = scopes
            .iter()
            .find(|scope| path_is_within(&normalized, &scope.path))
        else {
            result.blocker.get_or_insert("managed_ai_scope_missing");
            continue;
        };
        if !scope.allow_local_ai && !scope.allow_cloud_ai {
            result
                .blocker
                .get_or_insert("managed_ai_scope_consent_required");
            continue;
        }
        let Some((entry_id, input)) = current
            .query_row(params![normalized, scope.id], |row| {
                Ok((row.get::<_, String>(15)?, global_entry_input_from_row(row)?))
            })
            .optional()?
        else {
            result
                .blocker
                .get_or_insert("managed_ai_index_or_membership_unavailable");
            continue;
        };
        if input.path != path
            || input.name != name
            || input.size != size
            || input.modified_at_fs != Some(mtime)
        {
            result
                .blocker
                .get_or_insert("managed_ai_source_identity_stale");
            continue;
        }
        if transaction.query_row("SELECT EXISTS(SELECT 1 FROM ai_analysis_state WHERE global_entry_id=?1 AND user_corrected=1)",[&entry_id],|r|r.get::<_,bool>(0))?{
            result.blocker.get_or_insert("managed_ai_user_classification_protected");
            continue;
        }
        if force {
            transaction.execute(
                "UPDATE ai_jobs SET status='stale', completed_at=?3, last_error='manual_reanalysis_requested'
                 WHERE global_entry_id=?1 AND managed_scope_id=?2 AND input_fingerprint=?4
                 AND status IN ('completed','failed','blocked_by_policy')
                 AND NOT EXISTS (SELECT 1 FROM ai_analysis_state WHERE global_entry_id=?1 AND user_corrected=1)",
                params![entry_id,scope.id,unix_now(),metadata_fingerprint(&input)])?;
        }
        if enqueue_ai_jobs_for_entry_with_scopes(transaction, &entry_id, &input, &scopes)? {
            result.queued += 1;
        } else {
            let status:Option<String> = transaction.query_row(
                "SELECT status FROM ai_jobs WHERE global_entry_id=?1 AND managed_scope_id=?2 AND input_fingerprint=?3 ORDER BY created_at DESC LIMIT 1",
                params![entry_id,scope.id,metadata_fingerprint(&input)],|r|r.get(0)).optional()?;
            result.blocker.get_or_insert(match status.as_deref() {
                Some("completed") => "managed_ai_already_analyzed",
                Some("running" | "pending") => "managed_ai_already_queued",
                Some("canceled") => "managed_ai_job_canceled",
                Some("failed") => "managed_ai_previous_failure",
                _ => "managed_ai_blocked_by_policy",
            });
        }
    }
    if !requested {
        result.blocker = Some("managed_ai_no_eligible_files");
    }
    Ok(result)
}
