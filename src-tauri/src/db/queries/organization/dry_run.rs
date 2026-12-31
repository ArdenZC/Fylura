use super::*;
use crate::path_identity::reservation_key;
use std::path::PathBuf;

pub(super) fn build_organization_dry_run(
    conn: &rusqlite::Connection,
    request: &OrganizationPlanSelectionRequest,
) -> Result<OrganizationPlanDryRunDto, DbError> {
    let plan_id = {
        #[cfg(test)]
        let _profile = OrganizationExecutionProfileTimer::new("dry_run.validate_plan_id");
        validate_id(&request.plan_id, "organization_plan_id_invalid")?
    };
    {
        #[cfg(test)]
        let _profile = OrganizationExecutionProfileTimer::new("dry_run.revision_status_query");
        require_plan_revision_and_status(
            conn,
            &plan_id,
            request.expected_plan_revision,
            &["ready", "partially_completed"],
        )?;
    }
    let source_query = {
        #[cfg(test)]
        let _profile = OrganizationExecutionProfileTimer::new("dry_run.source_query_load");
        load_plan_source_query(conn, &plan_id)?
    };
    let selected = {
        #[cfg(test)]
        let _profile = OrganizationExecutionProfileTimer::new("dry_run.selected_items_query");
        selected_plan_items(conn, request)?
    };
    let file_ids = selected
        .iter()
        .map(|item| item.file_id_snapshot.clone())
        .collect::<Vec<_>>();
    let current_files = {
        #[cfg(test)]
        let _profile = OrganizationExecutionProfileTimer::new("dry_run.current_files_batch_load");
        load_indexed_files_for_projection(conn, &file_ids)?
    };
    let scope_memberships = {
        const SCOPE_ID_CHUNK: usize = 500;
        let mut memberships = HashMap::with_capacity(file_ids.len());
        for chunk in file_ids.chunks(SCOPE_ID_CHUNK) {
            let matching_ids = {
                #[cfg(test)]
                let _profile =
                    OrganizationExecutionProfileTimer::new("dry_run.scope_membership_query");
                files_matching_authoritative_query_scope(conn, &source_query, chunk)
            };
            match matching_ids {
                Ok(matching_ids) => {
                    for file_id in chunk {
                        memberships.insert(file_id.clone(), Ok(matching_ids.contains(file_id)));
                    }
                }
                Err(_) => {
                    for file_id in chunk {
                        memberships.insert(file_id.clone(), Err(()));
                    }
                }
            }
        }
        memberships
    };
    let mut scope_memberships = scope_memberships;
    for file_id in file_ids.iter().filter(|id| one_off::is_source_id(id)) {
        scope_memberships.insert(file_id.clone(), Ok(true));
    }
    let mut items = Vec::with_capacity(selected.len());
    let mut reservations = Vec::with_capacity(selected.len());
    let mut stale_count = 0_i64;
    let mut fingerprint_parts = vec![plan_id.clone(), request.expected_plan_revision.to_string()];

    for item in selected {
        let current = current_files.get(&item.file_id_snapshot).cloned();
        let mut source_health = "healthy";
        let mut blocking_code = item.blocking_code.clone();
        let mut live_proposal = None;
        let mut final_target = item.proposed_target_path.clone();
        let mut collision = false;
        let mut invalid_filename = false;
        let mut classification_inputs = Vec::new();

        if let Some(row) = current.as_ref() {
            let source_unchanged = normalize_text_for_compare(&row.path)
                == normalize_text_for_compare(&item.source_path_snapshot)
                && row.size == item.source_size_snapshot
                && row.mtime == item.source_mtime_snapshot
                && row.is_dir == item.source_is_dir_snapshot;
            if !source_unchanged {
                source_health = "stale";
                blocking_code = Some("source_identity_changed".to_string());
            }
            let scope_match = scope_memberships
                .get(&item.file_id_snapshot)
                .copied()
                .unwrap_or(Err(()));
            match scope_match {
                Ok(true) => {}
                Ok(false) => {
                    source_health = "invalid_scope";
                    blocking_code = Some("managed_scope_membership_changed".to_string());
                }
                Err(_) => {
                    source_health = "invalid_scope";
                    blocking_code = Some("managed_scope_unavailable".to_string());
                }
            }
            classification_inputs.extend([
                row.file_type.clone(),
                row.purpose.clone(),
                row.lifecycle.clone(),
                row.context.clone(),
                row.risk_level.clone(),
                row.suggested_action.clone(),
                row.suggested_target_path.clone(),
                row.suggested_name.clone(),
                row.confidence.to_bits().to_string(),
                row.classification_reason.clone(),
                row.classification_status.clone(),
                row.matched_rules.clone(),
                row.requires_confirmation.to_string(),
                row.content_hash.clone(),
                row.ctime.to_string(),
                row.last_classified_at.to_string(),
                row.classified_rule_version.clone(),
                row.last_classified_mtime.to_string(),
                row.last_classified_size.to_string(),
            ]);
            let proposal = {
                #[cfg(test)]
                let _profile =
                    OrganizationExecutionProfileTimer::new("dry_run.current_proposal_query");
                current_organization_proposal(conn, row)?
            };
            if proposal.fingerprint != item.proposal_fingerprint {
                source_health = "stale";
                blocking_code = Some("live_proposal_changed".to_string());
            }
            final_target = if let Some(edited) = item.edited_name.as_deref() {
                if crate::file_ops::validate_safe_file_name(edited).is_err() {
                    invalid_filename = true;
                    blocking_code = Some("organization_edited_filename_invalid".to_string());
                }
                std::path::Path::new(&proposal.target_directory)
                    .join(edited)
                    .to_string_lossy()
                    .to_string()
            } else {
                proposal.target_path.clone()
            };
            collision = {
                #[cfg(test)]
                let _profile = OrganizationExecutionProfileTimer::new(
                    "dry_run.target_collision_filesystem_check",
                );
                normalize_text_for_compare(&final_target) != normalize_text_for_compare(&row.path)
                    && std::path::Path::new(&final_target).exists()
            };
            if collision {
                blocking_code = Some("organization_target_collision".to_string());
            }
            let edited_collision_resolved = item.edited_name.is_some()
                && proposal.blocking_code.as_deref() == Some("target_collision")
                && !collision
                && !invalid_filename;
            if edited_collision_resolved
                && matches!(
                    blocking_code.as_deref(),
                    Some("target_collision" | "organization_target_collision")
                )
            {
                blocking_code = None;
            }
            live_proposal = Some(proposal);
        } else {
            source_health = "missing";
            blocking_code = Some("source_missing".to_string());
        }

        let (operation_kind, risk_level, requires_confirmation, preview_id, mut live_validity) =
            live_proposal.as_ref().map_or_else(
                || {
                    (
                        item.proposal_kind.clone(),
                        item.risk_level.clone(),
                        item.requires_confirmation,
                        None,
                        "stale".to_string(),
                    )
                },
                |proposal| {
                    (
                        proposal.kind.clone(),
                        proposal.risk.clone(),
                        proposal.requires_confirmation,
                        proposal.preview_id.clone(),
                        proposal.validity.clone(),
                    )
                },
            );
        if item.edited_name.is_some()
            && live_proposal.as_ref().is_some_and(|proposal| {
                proposal.blocking_code.as_deref() == Some("target_collision")
            })
            && !collision
            && !invalid_filename
        {
            live_validity = "needs_review".to_string();
        }
        let explicitly_reviewed = matches!(item.decision.as_str(), "accepted" | "edited")
            && matches!(item.validity.as_str(), "ready" | "needs_review");
        let supported_operation =
            matches!(operation_kind.as_str(), "move" | "rename" | "move_rename");
        let executable = explicitly_reviewed
            && source_health == "healthy"
            && matches!(live_validity.as_str(), "ready" | "needs_review")
            && supported_operation
            && preview_id.is_some()
            && !collision
            && !invalid_filename
            && blocking_code.is_none();
        if matches!(source_health, "stale" | "missing" | "invalid_scope") {
            stale_count += 1;
        }
        let parent_directory_to_create = {
            #[cfg(test)]
            let _profile =
                OrganizationExecutionProfileTimer::new("dry_run.parent_directory_filesystem_check");
            std::path::Path::new(&final_target)
                .parent()
                .filter(|path| !path.exists())
                .map(|path| path.to_string_lossy().to_string())
        };
        let (cross_volume, parent_evidence, reservation) =
            destination_evidence(&item.source_path_snapshot, &final_target);
        #[cfg(test)]
        let _fingerprint_profile =
            OrganizationExecutionProfileTimer::new("dry_run.fingerprint_and_result_build");
        let canonical_item_fingerprint = blake3::hash(
            [
                vec![
                    item.id.clone(),
                    item.file_id_snapshot.clone(),
                    item.revision.to_string(),
                    item.decision.clone(),
                    item.edited_name.clone().unwrap_or_default(),
                    item.proposal_fingerprint.clone(),
                    source_health.to_string(),
                    operation_kind.clone(),
                    final_target.clone(),
                    risk_level.clone(),
                    requires_confirmation.to_string(),
                    collision.to_string(),
                    cross_volume.to_string(),
                    parent_evidence,
                    preview_id.clone().unwrap_or_default(),
                    current
                        .as_ref()
                        .map(|row| row.path.clone())
                        .unwrap_or_default(),
                    current
                        .as_ref()
                        .map(|row| row.size.to_string())
                        .unwrap_or_default(),
                    current
                        .as_ref()
                        .map(|row| row.mtime.to_string())
                        .unwrap_or_default(),
                    current
                        .as_ref()
                        .map(|row| row.is_dir.to_string())
                        .unwrap_or_default(),
                ],
                classification_inputs,
            ]
            .concat()
            .join("\0")
            .as_bytes(),
        )
        .to_hex()
        .to_string();
        reservations.push((reservation, item.source_size_snapshot));
        fingerprint_parts.push(canonical_item_fingerprint);
        items.push(OrganizationDryRunItemDto {
            item_id: item.id,
            operation_kind,
            from: current
                .as_ref()
                .map(|row| row.path.clone())
                .unwrap_or(item.source_path_snapshot),
            to: final_target,
            edited_filename: item.edited_name,
            parent_directory_to_create,
            collision,
            cross_volume,
            risk_level,
            requires_confirmation,
            source_health: source_health.to_string(),
            authoritative_preview_id: preview_id,
            executable,
            blocking_code,
        });
    }

    let conflicts = conflict_indices(&reservations);
    let mut kinds = HashSet::new();
    let mut total_bytes = 0_i64;
    let mut executable_count = 0_i64;
    for (index, item) in items.iter_mut().enumerate() {
        if conflicts.contains(&index) {
            item.collision = true;
            item.executable = false;
            item.blocking_code
                .get_or_insert_with(|| "organization_target_collision".into());
            fingerprint_parts.push(format!("batch_collision:{index}"));
        }
        if item.executable {
            total_bytes = total_bytes.saturating_add(reservations[index].1);
            executable_count += 1;
            kinds.insert(item.operation_kind.clone());
        }
    }
    let blocked_count = items.len() as i64 - executable_count;
    let dry_run_fingerprint = blake3::hash(fingerprint_parts.join("\0").as_bytes())
        .to_hex()
        .to_string();
    let mut operation_kinds = kinds.into_iter().collect::<Vec<_>>();
    operation_kinds.sort();
    Ok(OrganizationPlanDryRunDto {
        plan_id,
        plan_revision: request.expected_plan_revision,
        selected_count: items.len() as i64,
        executable_count,
        blocked_count,
        stale_count,
        total_bytes,
        operation_kinds,
        items,
        execution_batch_limit: ORGANIZATION_EXECUTION_MAX_ITEMS,
        dry_run_fingerprint,
    })
}

fn selected_plan_items(
    conn: &rusqlite::Connection,
    request: &OrganizationPlanSelectionRequest,
) -> Result<Vec<OrganizationPlanItemDto>, DbError> {
    if request.all_accepted != request.item_ids.is_empty() {
        return Err(DbError::Validation(
            "organization_selection_invalid".to_string(),
        ));
    }
    let sql = "SELECT id, plan_id, ordinal, file_id_snapshot, source_path_snapshot,
            source_name_snapshot, source_size_snapshot, source_mtime_snapshot,
            source_is_dir_snapshot, proposal_fingerprint, proposal_kind,
            proposed_target_directory, proposed_name, proposed_target_path,
            decision, edited_name, validity, confidence, risk_level,
            requires_confirmation, blocking_code, blocking_detail,
            authoritative_preview_id, operation_log_id, execution_id, revision,
            created_at, updated_at
         FROM organization_plan_items WHERE plan_id = ?1
           AND decision IN ('accepted', 'edited')"
        .to_string();
    let requested = request.item_ids.iter().cloned().collect::<HashSet<_>>();
    let mut items = {
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![request.plan_id], item_from_row)?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    if !request.all_accepted {
        items.retain(|item| requested.contains(&item.id));
        if items.len() != requested.len() {
            return Err(DbError::Validation(
                "organization_selection_item_invalid".to_string(),
            ));
        }
    }
    items.sort_by_key(|item| (item.ordinal, item.id.clone()));
    Ok(items)
}

// This is a risk projection, never execution authority. Bind the nearest
// existing parent to the dry-run fingerprint so a same-path replacement or
// creation of a previously missing ancestor requires another preview.
pub(super) fn destination_evidence(source: &str, target: &str) -> (bool, String, Reservation) {
    use std::path::Path;
    let unknown = || {
        (
            true,
            "parent-unverified".to_owned(),
            (None, reservation_key(Path::new(target))),
        )
    };
    let Ok(source_id) =
        crate::fs_safety::physical::capture_source_object_identity(Path::new(source))
    else {
        return unknown();
    };
    let Some(volume) = source_id.platform_volume_id else {
        return unknown();
    };
    for (depth, parent) in Path::new(target).ancestors().skip(1).enumerate() {
        match std::fs::symlink_metadata(parent) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Ok(meta) if meta.is_dir() && !meta.is_symlink() => {}
            _ => return unknown(),
        }
        let Ok(bound) = crate::fs_safety::VerifiedDirectory::open_existing(parent) else {
            return unknown();
        };
        let id = bound.identity();
        let cross = volume != id.volume_id || namespace_cross_volume(source, target);
        let Ok(suffix) = Path::new(target).strip_prefix(parent) else {
            return unknown();
        };
        let reservation = (
            Some((id.volume_id.clone(), id.file_id.clone())),
            reservation_key(suffix),
        );
        return (
            cross,
            format!("{depth}:{}:{}", id.volume_id, id.file_id),
            reservation,
        );
    }
    unknown()
}

// Different UNC shares remain a conservative boundary even when two
// servers return the same serial. Equal drive letters alone prove nothing.
pub(super) fn namespace_cross_volume(left: &str, right: &str) -> bool {
    fn volume(path: &str) -> String {
        let normalized = path.replace('\\', "/").to_ascii_lowercase();
        let unc = normalized.strip_prefix("//?/unc/").or_else(|| {
            if normalized.starts_with("//?/") {
                None
            } else {
                normalized.strip_prefix("//")
            }
        });
        if let Some(unc) = unc {
            let mut parts = unc.split('/');
            return format!(
                "//{}/{}",
                parts.next().unwrap_or_default(),
                parts.next().unwrap_or_default()
            );
        }
        normalized
            .trim_start_matches("//?/")
            .split('/')
            .next()
            .unwrap_or_default()
            .to_owned()
    }
    volume(left) != volume(right)
}

// Reserve all names before selecting an execution prefix. The verified ancestor
// separates unrelated directories. An unknown ancestor can only add a conflict.
// A planned file also conflicts with a directory required by another item.
type Reservation = (Option<(String, String)>, PathBuf);
fn conflict_indices(reservations: &[(Reservation, i64)]) -> HashSet<usize> {
    let mut files = HashMap::with_capacity(reservations.len());
    let mut conflicts = HashSet::new();
    for (index, ((parent, path), _)) in reservations.iter().enumerate() {
        if let Some(first) = files.insert((parent, path.as_path()), index) {
            conflicts.extend([first, index]);
        }
    }
    for (index, ((parent, path), _)) in reservations.iter().enumerate() {
        for ancestor in path.ancestors().skip(1) {
            if let Some(&file_index) = files.get(&(parent, ancestor)) {
                conflicts.extend([file_index, index]);
            }
        }
    }
    conflicts
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(dir: &str, path: &str) -> (Reservation, i64) {
        (
            (
                Some(("volume".into(), dir.into())),
                reservation_key(std::path::Path::new(path)),
            ),
            10,
        )
    }
    #[test]
    fn batch_blocks_all_duplicates_and_missing_directory_conflicts_across_execution_prefixes() {
        let mut targets = vec![
            entry("a", "same"),
            entry("b", "same"),
            entry("a", "same/child"),
            entry("a", "same"),
        ];
        for i in 0..ORGANIZATION_EXECUTION_MAX_ITEMS {
            targets.push(entry("a", &format!("{i}.txt")));
        }
        targets.push(entry("a", "same"));
        assert_eq!(
            conflict_indices(&targets),
            HashSet::from([0, 2, 3, targets.len() - 1])
        );
    }
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn batch_reserves_equivalent_spellings_without_merging_parent_identities() {
        let items = [
            entry("p", "Book/Café.txt"),
            entry("p", "book/cafe\u{301}.TXT"),
            entry("q", "book/café.txt"),
        ];
        assert_eq!(conflict_indices(&items), HashSet::from([0, 1]));
    }
}
