//! Extra preconditions for an explicit, single-copy Safe Trash review.
//! The opaque transfer plan still owns the operation, paths and journal.
use super::*;
use crate::file_ops::OperationPreviewRequest;
use crate::path_identity::normalize_path;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DuplicateReview {
    group_id: String,
    revision: i64,
    keep_file_id: String,
    copy_file_id: String,
}

const STALE: &str = "duplicate_review_stale";

// Transfer capture canonicalizes Windows paths to verbatim drive/UNC
// spellings. Compare only validated equivalents, retaining component case.
fn review_path(value: &str) -> Result<String, String> {
    if cfg!(windows) {
        if let Some(path) =
            crate::path_identity::normalize_extended_windows_path_text(value).map_err(|_| STALE)?
        {
            return Ok(path);
        }
    }
    Ok(normalize_path(Path::new(value)))
}

fn validate_pair<'a>(
    review: &DuplicateReview,
    members: &'a [DedupeGroupMemberDto],
    operations: &[OperationPreviewRequest],
) -> Result<[&'a DedupeGroupMemberDto; 2], String> {
    let [op] = operations else {
        return Err(STALE.into());
    };
    let find = |id: &str| {
        members
            .iter()
            .find(|m| {
                m.group_id == review.group_id
                    && m.file_id == id
                    && m.identity_status == "verified"
                    && m.physical_key.is_some()
                    && !m.is_hardlink_alias
            })
            .ok_or(STALE)
    };
    let copy = find(&review.copy_file_id)?;
    let keep = find(&review.keep_file_id)?;
    if op.operation_type != "move_to_trash"
        || op.file_id != copy.file_id
        || review_path(&copy.path_snapshot)? != review_path(&op.source_path)?
        || copy.physical_key == keep.physical_key
        || copy.size != keep.size
        || copy.size <= 0
    {
        return Err(STALE.into());
    }
    Ok([copy, keep])
}

pub(crate) fn verify(
    db: &Database,
    review: &DuplicateReview,
    operations: &[OperationPreviewRequest],
    cancel: &AtomicBool,
) -> Result<(), String> {
    let authority = db.get_dedupe_authority().map_err(|_| STALE)?;
    let group = db
        .get_duplicate_group(&review.group_id)
        .map_err(|_| STALE)?
        .ok_or(STALE)?;
    if authority.status != "healthy"
        || authority.last_authoritative_run_id.as_ref() != Some(&group.last_built_run_id)
        || group.status != "active"
        || group.revision != review.revision
        || group.full_hash_algorithm != "blake3"
        || group.full_hash_version != 1
    {
        return Err(STALE.into());
    }
    let members = db
        .list_duplicate_group_members(&group.id)
        .map_err(|_| STALE)?;
    let pair = validate_pair(review, &members, operations)?;
    let mut checked = Vec::with_capacity(2);
    for (index, member) in pair.into_iter().enumerate() {
        db.verify_indexed_file_identity(&member.file_id)
            .map_err(|_| STALE)?;
        let path = Path::new(&member.path_snapshot);
        let identity = capture_analysis_identity(path).map_err(|_| STALE)?;
        if index == 0
            && capture_analysis_identity(Path::new(&operations[0].source_path))
                .map_err(|_| STALE)?
                != identity
        {
            return Err(STALE.into());
        }
        if identity.physical_key != member.physical_key
            || identity.link_count != Some(1)
            || identity.modified_ns != member.modified_ns
            || identity.size != member.size as u64
            || member.size != group.size_each
        {
            return Err(STALE.into());
        }
        let (hash, bytes) =
            hash_subject_with_identity(path, &identity, cancel).map_err(|_| STALE)?;
        if hash != group.full_hash || bytes != identity.size {
            return Err(STALE.into());
        }
        checked.push((path, identity));
    }
    // The first file can change while the keeper's content is being read.
    let current = db.get_dedupe_authority().map_err(|_| STALE)?;
    if cancel.load(Ordering::Acquire)
        || current.status != "healthy"
        || current.revision != authority.revision
        || checked
            .iter()
            .any(|(path, identity)| capture_analysis_identity(path).as_ref().ok() != Some(identity))
    {
        return Err(STALE.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn review_paths_accept_only_equivalent_drive_and_unc_prefixes() {
        assert_eq!(review_path("//?/C:/folder/file").unwrap(), "C:/folder/file");
        assert_eq!(
            review_path("//?/UNC/server/share/file").unwrap(),
            "//server/share/file"
        );
        assert!(review_path("//?/C:/folder/../file").is_err());
        assert!(review_path("//./C:/folder/file").is_err());
        assert_ne!(review_path("//?/C:/folder/File").unwrap(), "C:/folder/file");
    }

    #[test]
    fn duplicate_trash_requires_one_distinct_verified_copy_and_the_original_plan() {
        let review = DuplicateReview {
            group_id: "g".into(),
            revision: 1,
            keep_file_id: "a".into(),
            copy_file_id: "b".into(),
        };
        let member = |id: &str| DedupeGroupMemberDto {
            group_id: "g".into(),
            file_id: id.into(),
            path_snapshot: format!("/data/{id}"),
            physical_key: Some(id.into()),
            identity_status: "verified".into(),
            is_hardlink_alias: false,
            size: 42,
            modified_ns: Some(3),
            verified_at: 2,
        };
        let mut members = [member("a"), member("b")];
        let mut plan = [OperationPreviewRequest {
            id: "preview".into(),
            file_id: "b".into(),
            operation_type: "move_to_trash".into(),
            source_path: normalize_path(Path::new("/data/b")),
            target_path: "trash".into(),
            old_name: "b".into(),
            new_name: "b".into(),
            is_executable: Some(true),
        }];
        assert!(validate_pair(&review, &members, &plan).is_ok());
        assert!(validate_pair(&review, &members[1..], &plan).is_err());
        assert!(validate_pair(&review, &members, &[]).is_err());
        plan[0].file_id = "a".into();
        assert!(validate_pair(&review, &members, &plan).is_err());
        plan[0].file_id = "b".into();
        members[0].physical_key = Some("b".into());
        assert!(validate_pair(&review, &members, &plan).is_err());
        members[0] = member("a");
        members[1].is_hardlink_alias = true;
        assert!(validate_pair(&review, &members, &plan).is_err());
        members[1] = member("b");
        plan[0].operation_type = "system_trash".into();
        assert!(validate_pair(&review, &members, &plan).is_err());
    }
}
