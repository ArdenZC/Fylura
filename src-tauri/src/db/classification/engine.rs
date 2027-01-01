use super::super::queries::{scoped_files_sql_with_extra_where, ScopedFilesSql};
use super::super::*;
use super::{
    builtin_rules::{classify_builtin, legacy_builtin_classification_rules},
    naming::{build_suggested_name, build_target_path, OrganizeRootConfig},
};
use crate::settings::AppSettings;
use rusqlite::{
    params, params_from_iter, types::Value as SqlValue, Connection, TransactionBehavior,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

impl Database {
    pub fn execute_rules_for_scope_v2(
        &self,
        request: ExecuteRulesForScopeV2Request,
    ) -> Result<RuleExecutionResultV2, DbError> {
        if !request.confirmed {
            return Err(DbError::Validation(
                "rule_execution_confirmation_required".to_string(),
            ));
        }
        // Freeze the complete backend authority for this execution. Catalog
        // mutations take the same gate, so a concurrent learned/user/settings
        // change cannot land between validation and a classification batch.
        let _catalog_guard = super::super::queries::rules_repo::catalog_execution_guard();
        let catalog = self.get_rule_catalog_state()?;
        if catalog.revision != request.expected_catalog_revision {
            return Err(DbError::Validation(
                "rule_catalog_revision_conflict".to_string(),
            ));
        }
        let settings = crate::settings::get_app_settings(self)?;
        let active_rules = self.authoritative_rules_for_settings(&settings)?;
        let classification_version = classification_version_for_rules(&active_rules, &settings)?;
        let snapshot = self.capture_rule_execution_snapshot(
            &request.scope,
            catalog.revision,
            &settings,
            &active_rules,
            &classification_version,
        )?;
        let scope = self.resolve_authoritative_rule_scope(&request.scope)?;
        let mut pass = self.classify_selected_files(
            scoped_files_sql(Some(&scope)),
            request.mode,
            &active_rules,
            &settings,
            Some(snapshot.library_revision),
        )?;
        let committed_revision = snapshot
            .library_revision
            .saturating_add(pass.published_batches);
        if pass.partial.is_none() {
            let revalidate = || -> Result<(), DbError> {
                // Revalidate catalog/settings/rule/scope authority after the write
                // batches. The library revision is intentionally allowed to advance
                // here because these batches publish classification metadata; root and
                // catalog revisions must remain identical to the frozen snapshot.
                let after_settings = crate::settings::get_app_settings(self)?;
                let after_rules = self.authoritative_rules_for_settings(&after_settings)?;
                let after_version =
                    classification_version_for_rules(&after_rules, &after_settings)?;
                let after_catalog = self.get_rule_catalog_state()?;
                let after = self.capture_rule_execution_snapshot(
                    &request.scope,
                    after_catalog.revision,
                    &after_settings,
                    &after_rules,
                    &after_version,
                )?;
                // Sparse pages and rows rejected by the write-time checks can make
                // the number of commits differ from ceil(updated / batch size).
                if after_catalog.revision != catalog.revision
                    || after.library_revision != committed_revision
                    || snapshot.authority_fingerprint != after.authority_fingerprint
                {
                    return Err(DbError::Validation(
                        "rule_execution_snapshot_stale".to_string(),
                    ));
                }
                Ok(())
            };
            if let Err(error) = revalidate() {
                if pass.published_batches == 0 {
                    return Err(error);
                }
                // Persisted updates cannot become an ordinary failure merely
                // because final authority revalidation was interrupted.
                pass.partial = Some(RuleExecutionPartial {
                    committed_library_revision: committed_revision,
                    failed_batch: None,
                    reason: "rule_execution_revalidation_failed",
                });
                pass.summary.warning = Some("rule_execution_revalidation_failed".into());
            }
        }
        Ok(RuleExecutionResultV2 {
            summary: pass.summary,
            partial: pass.partial,
            catalog_revision: catalog.revision,
            classification_version,
        })
    }

    pub(crate) fn execute_authoritative_rules_for_scope(
        &self,
        scope: &LibraryScope,
        mode: RuleExecutionMode,
    ) -> Result<RuleExecutionSummary, DbError> {
        let settings = crate::settings::get_app_settings(self)?;
        let active_rules = self.authoritative_rules_for_settings(&settings)?;
        self.execute_active_rules_for_scope_with_settings(scope, &active_rules, mode, &settings)
    }

    pub(crate) fn execute_authoritative_rules_for_paths(
        &self,
        paths: &[String],
    ) -> Result<RuleExecutionSummary, DbError> {
        let settings = crate::settings::get_app_settings(self)?;
        let active_rules = self.authoritative_rules_for_settings(&settings)?;
        self.execute_active_rules_for_paths_with_settings(paths, &active_rules, &settings)
    }

    fn authoritative_rules_for_settings(
        &self,
        settings: &AppSettings,
    ) -> Result<Vec<Rule>, DbError> {
        let persisted = self.load_enabled_persisted_rules()?;
        let rules = Self::active_rules_for_preview(&persisted, settings);
        for rule in &rules {
            super::super::queries::rules_repo::validate_user_rule(rule)?;
        }
        Ok(rules)
    }

    pub(crate) fn active_rules_for_preview(
        persisted: &[Rule],
        settings: &AppSettings,
    ) -> Vec<Rule> {
        let selected = persisted
            .iter()
            .filter(|rule| match rule.source {
                RuleSource::User => true,
                RuleSource::Learned => false,
                RuleSource::System => settings.use_legacy_builtin_classification_rules,
                _ => false,
            })
            .cloned();
        if settings.use_legacy_builtin_classification_rules {
            legacy_builtin_classification_rules()
                .into_iter()
                .chain(selected)
                .collect::<Vec<_>>()
        } else {
            selected.collect::<Vec<_>>()
        }
    }

    fn capture_rule_execution_snapshot(
        &self,
        scope: &FileLibraryScopeV2,
        catalog_revision: i64,
        settings: &AppSettings,
        rules: &[Rule],
        classification_version: &str,
    ) -> Result<RuleExecutionSnapshot, DbError> {
        let conn = self.conn()?;
        let resolved = super::super::queries::library::resolve_scope(&conn, scope)?;
        if !matches!(resolved.health.state.as_str(), "healthy" | "empty") {
            return Err(DbError::Validation(
                "rule_execution_scope_unavailable".to_string(),
            ));
        }
        let mut root_state = Vec::new();
        for root in &resolved.health.roots {
            let state = conn.query_row(
                "SELECT id, revision, current_generation, needs_reconciliation,
                        watcher_rule_recovery_required, watcher_revision,
                        watcher_applied_revision
                 FROM scan_roots WHERE id = ?1",
                params![root.id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, i64>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, i64>(6)?,
                    ))
                },
            )?;
            root_state.push(state);
        }
        let library_revision = super::super::queries::library::current_library_revision(&conn)?;
        let rules_fingerprint = rule_version_for_rules(rules)?;
        let settings_fingerprint = Sha256::digest(serde_json::to_vec(settings)?);
        let scope_fingerprint =
            Sha256::digest(serde_json::to_vec(&(scope, &resolved.health, &root_state))?);
        let authority_fingerprint = format!(
            "{catalog_revision}:{}:{}:{}:{}",
            hex_digest(&settings_fingerprint),
            rules_fingerprint,
            classification_version,
            hex_digest(&scope_fingerprint)
        );
        Ok(RuleExecutionSnapshot {
            authority_fingerprint,
            library_revision,
        })
    }

    fn resolve_authoritative_rule_scope(
        &self,
        scope: &FileLibraryScopeV2,
    ) -> Result<LibraryScope, DbError> {
        let conn = self.conn()?;
        let resolved = super::super::queries::library::resolve_scope(&conn, scope)?;
        if !matches!(resolved.health.state.as_str(), "healthy" | "empty") {
            return Err(DbError::Validation(
                "rule_execution_scope_unavailable".to_string(),
            ));
        }
        let mut roots = Vec::new();
        for root in resolved.health.roots.iter().filter(|root| root.available) {
            let path = conn.query_row(
                "SELECT normalized_path FROM scan_roots WHERE id = ?1",
                params![root.id],
                |row| row.get::<_, String>(0),
            )?;
            roots.push(path);
        }
        Ok(LibraryScope::Roots { roots })
    }

    #[cfg(test)]
    pub fn execute_rules_on_inbox(
        &self,
        rules: Vec<Rule>,
    ) -> Result<RuleExecutionSummary, DbError> {
        self.execute_rules_for_scope(&LibraryScope::All, rules)
    }

    #[cfg(test)]
    pub fn execute_rules_for_scope(
        &self,
        scope: &LibraryScope,
        rules: Vec<Rule>,
    ) -> Result<RuleExecutionSummary, DbError> {
        self.execute_rules_for_scope_with_mode(scope, rules, RuleExecutionMode::InboxOnly)
    }

    #[cfg(test)]
    pub fn execute_rules_for_scope_with_mode(
        &self,
        scope: &LibraryScope,
        rules: Vec<Rule>,
        mode: RuleExecutionMode,
    ) -> Result<RuleExecutionSummary, DbError> {
        let settings = crate::settings::get_app_settings(self)?;
        self.execute_rules_for_scope_with_settings(scope, rules, mode, &settings)
    }

    #[cfg(test)]
    fn execute_rules_for_scope_with_settings(
        &self,
        scope: &LibraryScope,
        rules: Vec<Rule>,
        mode: RuleExecutionMode,
        settings: &AppSettings,
    ) -> Result<RuleExecutionSummary, DbError> {
        let all_rules = active_rules_for_manual_rules(rules, settings);
        self.execute_active_rules_for_scope_with_settings(scope, &all_rules, mode, settings)
    }

    fn execute_active_rules_for_scope_with_settings(
        &self,
        scope: &LibraryScope,
        all_rules: &[Rule],
        mode: RuleExecutionMode,
        settings: &AppSettings,
    ) -> Result<RuleExecutionSummary, DbError> {
        self.classify_selected_files(
            scoped_files_sql(Some(scope)),
            mode,
            all_rules,
            settings,
            None,
        )
        .map(|pass| pass.summary)
    }

    #[cfg(test)]
    pub fn execute_rules_for_paths(
        &self,
        paths: &[String],
        rules: Vec<Rule>,
    ) -> Result<RuleExecutionSummary, DbError> {
        let settings = crate::settings::get_app_settings(self)?;
        self.execute_rules_for_paths_with_settings(paths, rules, &settings)
    }

    #[cfg(test)]
    fn execute_rules_for_paths_with_settings(
        &self,
        paths: &[String],
        rules: Vec<Rule>,
        settings: &AppSettings,
    ) -> Result<RuleExecutionSummary, DbError> {
        let all_rules = active_rules_for_manual_rules(rules, settings);
        self.execute_active_rules_for_paths_with_settings(paths, &all_rules, settings)
    }

    fn execute_active_rules_for_paths_with_settings(
        &self,
        paths: &[String],
        all_rules: &[Rule],
        settings: &AppSettings,
    ) -> Result<RuleExecutionSummary, DbError> {
        let target_paths = classification_path_candidates(paths, 500);
        if target_paths.is_empty() {
            return Ok(empty_classification_summary());
        }
        let placeholders = std::iter::repeat_n("?", target_paths.len())
            .collect::<Vec<_>>()
            .join(", ");
        // Resolve the bounded path set through its unique index first. Without
        // this subquery SQLite can choose an ordered scan of the entire Inbox.
        let mut scoped = scoped_files_sql_with_extra_where(
            None,
            Some(&format!(
                "f.rowid IN (SELECT rowid FROM files WHERE path IN ({placeholders}))"
            )),
        );
        scoped
            .params
            .extend(target_paths.into_iter().map(SqlValue::Text));
        self.classify_selected_files(
            scoped,
            RuleExecutionMode::InboxOnly,
            all_rules,
            settings,
            None,
        )
        .map(|pass| pass.summary)
    }

    fn classify_selected_files(
        &self,
        scoped: ScopedFilesSql,
        mode: RuleExecutionMode,
        all_rules: &[Rule],
        settings: &AppSettings,
        expected_library_revision: Option<i64>,
    ) -> Result<ClassificationPass, DbError> {
        let inputs = ClassificationInputs::new(all_rules, settings, current_unix_seconds())?;
        let mut conn = self.conn()?;
        let mut pages = ClassificationPages::new(&conn, scoped, mode)?;
        let mut summary = empty_classification_summary();
        let mut published_batches = 0_i64;
        let mut page_number = 0_i64;
        let mut failed_files = None;
        let run = (|| -> Result<(), DbError> {
            loop {
                page_number += 1;
                failed_files = None;
                let Some(mut batch) = pages.next(&conn)? else {
                    return Ok(());
                };
                summary.scanned += batch.len() as i64;
                batch.retain(|row| should_classify_file(row, &inputs));
                if batch.is_empty() {
                    continue;
                }
                failed_files = Some(batch.len() as i64);
                let result = execute_classification_batch(
                    &mut conn,
                    &batch,
                    all_rules,
                    &inputs,
                    settings,
                    expected_library_revision.map(|rev| rev.saturating_add(published_batches)),
                )?;
                if result.updated > 0 {
                    published_batches += 1;
                }
                summary.updated += result.updated;
                summary.needs_confirmation += result.needs_confirmation;
            }
        })();
        let partial = if let Err(error) = run {
            // Legacy inbox classification does not have a confirmed V2 revision
            // or a partial receipt consumer. Preserve its error contract.
            let Some(revision) = expected_library_revision.filter(|_| published_batches > 0) else {
                return Err(error);
            };
            let reason = match &error {
                DbError::Validation(code) if code == "rule_execution_snapshot_stale" => {
                    "rule_execution_snapshot_stale"
                }
                _ if failed_files.is_some() => "rule_execution_batch_failed",
                _ => "rule_execution_page_failed",
            };
            summary.failed_files = failed_files;
            summary.failed_batches = Some(1);
            summary.warning = Some(reason.into());
            Some(RuleExecutionPartial {
                committed_library_revision: revision.saturating_add(published_batches),
                failed_batch: Some(page_number),
                reason,
            })
        } else {
            None
        };
        summary.skipped =
            summary.scanned - summary.updated - summary.failed_files.unwrap_or_default();
        Ok(ClassificationPass {
            summary,
            published_batches,
            partial,
        })
    }
}

struct ClassificationPass {
    summary: RuleExecutionSummary,
    published_batches: i64,
    partial: Option<RuleExecutionPartial>,
}

fn empty_classification_summary() -> RuleExecutionSummary {
    RuleExecutionSummary {
        scanned: 0,
        updated: 0,
        skipped: 0,
        needs_confirmation: 0,
        failed_batches: None,
        failed_files: None,
        warning: None,
    }
}

// rowid is a local seek key only. Classification changes lifecycle and other
// fields, so OFFSET over the remaining Inbox would skip rows. Bound the scan
// at its initial end and continue to use file identity and CAS for every write.
struct ClassificationPages {
    sql: String,
    params: Vec<SqlValue>,
    first_rowid: i64,
    last_rowid: Option<i64>,
}

impl ClassificationPages {
    fn new(
        conn: &Connection,
        scoped: ScopedFilesSql,
        mode: RuleExecutionMode,
    ) -> Result<Self, DbError> {
        let lifecycle = match mode {
            RuleExecutionMode::InboxOnly => "AND f.lifecycle = 'Inbox'",
            RuleExecutionMode::AllChangedOrRuleChanged => "",
        };
        let sql = format!(
            r#"
            WITH {}
            SELECT f.id, f.path, f.name, f.extension, f.size, f.mtime, f.ctime, f.is_dir, f.state_code,
                   f.file_type, f.purpose, f.lifecycle, f.context, f.risk_level, f.suggested_action,
                   f.suggested_target_path, f.suggested_name, f.confidence, f.classification_reason,
                   f.classification_status, f.matched_rules, f.requires_confirmation, f.content_hash,
                   EXISTS (SELECT 1 FROM active_duplicate_membership AS dg WHERE dg.file_id = f.id),
                   f.is_stale, f.last_seen_at, f.last_classified_at, f.classified_rule_version,
                   f.last_classified_mtime, f.last_classified_size, f.rowid AS classification_rowid
            FROM scoped_files AS f
            WHERE f.id NOT GLOB 'zen-canvas-source:*:epoch:*'
              {lifecycle}
              AND f.rowid BETWEEN ? AND ?
            ORDER BY f.rowid
            LIMIT {CLASSIFY_BATCH_SIZE}
            "#,
            scoped.cte
        );
        Ok(Self {
            sql,
            params: scoped.params,
            first_rowid: i64::MIN,
            last_rowid: conn.query_row("SELECT max(rowid) FROM files", [], |row| row.get(0))?,
        })
    }

    // Only owned rows leave this function. No SQLite cursor or read transaction
    // can hold a WAL read mark across the next classification commit.
    fn next(&mut self, conn: &Connection) -> Result<Option<Vec<IndexedFileRow>>, DbError> {
        let Some(end) = self.last_rowid else {
            return Ok(None);
        };
        let bounds = [SqlValue::Integer(self.first_rowid), SqlValue::Integer(end)];
        let mut stmt = conn.prepare_cached(&self.sql)?;
        let mut rows = stmt.query(params_from_iter(self.params.iter().chain(&bounds)))?;
        let mut batch = Vec::with_capacity(CLASSIFY_BATCH_SIZE);
        let mut last = self.first_rowid;
        while let Some(row) = rows.next()? {
            last = row.get("classification_rowid")?;
            batch.push(indexed_file_from_row(row)?);
        }
        if batch.len() == CLASSIFY_BATCH_SIZE && last < end {
            self.first_rowid = last + 1;
        } else {
            self.last_rowid = None;
        }
        Ok((!batch.is_empty()).then_some(batch))
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
pub struct ExecuteRulesForScopeV2Request {
    pub scope: FileLibraryScopeV2,
    pub mode: RuleExecutionMode,
    pub expected_catalog_revision: i64,
    pub confirmed: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleExecutionPartial {
    pub committed_library_revision: i64,
    pub failed_batch: Option<i64>,
    pub reason: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleExecutionResultV2 {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub partial: Option<RuleExecutionPartial>,
    pub summary: RuleExecutionSummary,
    pub catalog_revision: i64,
    pub classification_version: String,
}

#[cfg(test)]
fn active_rules_for_manual_rules(rules: Vec<Rule>, settings: &AppSettings) -> Vec<Rule> {
    let user_rules = rules
        .into_iter()
        .filter(|rule| rule.enabled)
        .filter(|rule| {
            rule.source == RuleSource::User
                || (settings.use_legacy_builtin_classification_rules
                    && rule.source == RuleSource::System)
        });
    if settings.use_legacy_builtin_classification_rules {
        legacy_builtin_classification_rules()
            .into_iter()
            .chain(user_rules)
            .collect()
    } else {
        user_rules.collect()
    }
}

pub(crate) fn rule_version_for_rules(rules: &[Rule]) -> Result<String, DbError> {
    let mut stable_rules = rules.to_vec();
    stable_rules.sort_by(|left, right| {
        left.priority
            .partial_cmp(&right.priority)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.id.cmp(&right.id))
            .then_with(|| left.name.cmp(&right.name))
            .then_with(|| left.source.cmp(&right.source))
    });
    let payload = serde_json::to_string(&stable_rules)?;
    let digest = Sha256::digest(payload.as_bytes());
    Ok(digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>())
}

fn classification_version_for_rules(
    rules: &[Rule],
    settings: &AppSettings,
) -> Result<String, DbError> {
    let rules_version = rule_version_for_rules(rules)?;
    let payload = format!(
        "{rules_version}:tie_break=id-v1:classification=v3:legacy={}:folder_naming_language={}:organize_root_mode={:?}:organize_root_path={}",
        settings.use_legacy_builtin_classification_rules,
        settings.folder_naming_language,
        settings.organize_root_mode,
        settings.organize_root_path.as_deref().unwrap_or_default()
    );
    let digest = Sha256::digest(payload.as_bytes());
    Ok(digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>())
}

fn hex_digest(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[derive(Debug, Clone)]
struct RuleExecutionSnapshot {
    authority_fingerprint: String,
    #[allow(dead_code)]
    library_revision: i64,
}

// Freeze one evaluation instant for paging, filtering and publication. The
// persisted 64-hex version remains an engine marker. Older versions naturally
// trigger one refresh, without changing the rule catalog or user corrections.
struct ClassificationInputs {
    version: String,
    evaluated_at: i64,
    age_boundaries: Vec<i64>,
    reads_risk: bool,
}

impl ClassificationInputs {
    fn new(rules: &[Rule], settings: &AppSettings, evaluated_at: i64) -> Result<Self, DbError> {
        let mut age_boundaries = Vec::new();
        if settings.use_legacy_builtin_classification_rules {
            // classify_builtin uses inclusive cutoffs at 14, 30 and 180 days.
            age_boundaries.extend([15, 31, 181]);
        }
        let mut reads_risk = false;
        for condition in rules
            .iter()
            .filter(|rule| rule.enabled)
            .flat_map(|rule| &rule.groups)
            .flat_map(|group| &group.conditions)
        {
            reads_risk |= condition.field.as_str() == "risk_level";
            let days = json_value_to_i64(&condition.value);
            match condition.operator.as_str() {
                "olderThanDays" => age_boundaries.push(days.saturating_add(1)),
                "newerThanDays" => age_boundaries.push(days),
                _ => {}
            }
        }
        age_boundaries.sort_unstable();
        age_boundaries.dedup();
        Ok(Self {
            version: classification_version_for_rules(rules, settings)?,
            evaluated_at,
            age_boundaries,
            reads_risk,
        })
    }

    fn fingerprint(&self, row: &IndexedFileRow, risk: &str) -> String {
        let age = age_in_days(self.evaluated_at, row.mtime);
        let interval = self.age_boundaries.partition_point(|&day| day <= age);
        let mut hash = blake3::Hasher::new();
        for value in [
            self.version.as_str(),
            &row.path,
            &row.name,
            &row.extension,
            &normalized_file_type(row),
            risk,
        ] {
            hash.update(&(value.len() as u64).to_le_bytes());
            hash.update(value.as_bytes());
        }
        hash.update(&[u8::from(row.is_dir), u8::from(row.is_duplicate)]);
        hash.update(&(interval as u64).to_le_bytes());
        hash.finalize().to_hex().to_string()
    }
}

fn age_in_days(now: i64, mtime: i64) -> i64 {
    now.saturating_sub(mtime).max(0) / 86_400
}

fn should_classify_file(row: &IndexedFileRow, inputs: &ClassificationInputs) -> bool {
    if row_has_protected_classification(row) {
        return false;
    }
    row.last_classified_at == 0
        || row.last_classified_mtime != row.mtime
        || row.last_classified_size != row.size
        || row.classified_rule_version != inputs.fingerprint(row, &row.risk_level)
}

fn row_has_protected_classification(row: &IndexedFileRow) -> bool {
    serde_json::from_str::<Vec<String>>(&row.matched_rules)
        .map(|rules| {
            rules.iter().any(|rule| {
                rule.starts_with("ai:")
                    || rule == "user_correction"
                    || rule == "user_confirmed"
                    || rule == "manual"
            })
        })
        .unwrap_or(false)
}

fn classification_path_candidates(paths: &[String], limit: usize) -> Vec<String> {
    let mut candidates = Vec::new();
    for path in paths
        .iter()
        .map(|path| path.trim())
        .filter(|path| !path.is_empty())
    {
        let path = trim_trailing_path_separators(path);
        if path.is_empty() {
            continue;
        }
        let normalized_path = normalize_path_text(path);
        for candidate in path_lookup_candidates(path, &normalized_path) {
            push_unique(&mut candidates, candidate);
            if candidates.len() >= limit {
                return candidates;
            }
        }
    }
    candidates
}

fn execute_classification_batch(
    conn: &mut Connection,
    batch: &[IndexedFileRow],
    all_rules: &[Rule],
    inputs: &ClassificationInputs,
    settings: &AppSettings,
    expected_library_revision: Option<i64>,
) -> Result<RuleExecutionSummary, DbError> {
    let mut updated = 0_i64;
    let mut needs_confirmation = 0_i64;
    let classified_at = inputs.evaluated_at;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // A new page can see concurrent library changes. Reject such a page before
    // it can publish anything outside the confirmed V2 snapshot.
    if let Some(expected) = expected_library_revision {
        if current_library_revision(&tx)? != expected {
            return Err(DbError::Validation(
                "rule_execution_snapshot_stale".to_string(),
            ));
        }
    }
    {
        let mut stmt = tx.prepare(
            r#"
                UPDATE files
                SET file_type = ?2,
                    purpose = ?3,
                    lifecycle = ?4,
                    context = ?5,
                    risk_level = ?6,
                    suggested_action = ?7,
                    suggested_target_path = ?8,
                    suggested_name = ?9,
                    confidence = ?10,
                    classification_reason = ?11,
                    classification_status = ?12,
                    matched_rules = ?13,
                    requires_confirmation = ?14,
                    last_classified_at = ?15,
                    classified_rule_version = ?16,
                    last_classified_mtime = ?17,
                    last_classified_size = ?18
                WHERE id = ?1 AND mtime = ?17 AND size = ?18
                  AND matched_rules = ?19 AND last_classified_at = ?20
                  AND classified_rule_version = ?21 AND path = ?22 COLLATE BINARY
                  AND is_stale = ?23 AND classification_status = ?24
                  AND lifecycle = ?25 AND name = ?26 COLLATE BINARY
                  AND extension = ?27 COLLATE BINARY AND ctime = ?28
                  AND is_dir = ?29 AND file_type = ?30 AND risk_level = ?31
                  AND EXISTS (SELECT 1 FROM active_duplicate_membership AS dg
                              WHERE dg.file_id = files.id) = ?32
                "#,
        )?;

        for row in batch {
            let classification = classify_indexed_file_at(row, all_rules, settings, classified_at)?;
            // An explicit risk condition consumes the pre-write value. Otherwise
            // the engine's own risk assignment must not force a second pass.
            let risk = if inputs.reads_risk {
                &row.risk_level
            } else {
                &classification.risk_level
            };
            let fingerprint = inputs.fingerprint(row, risk);
            // The selection snapshot can predate a user correction, a rename
            // or another writer's classification. Compare at write time.
            let changed = stmt.execute(params![
                row.id,
                classification.file_type,
                classification.purpose,
                classification.lifecycle,
                classification.context,
                classification.risk_level,
                classification.suggested_action,
                classification.suggested_target_path,
                classification.suggested_name,
                classification.confidence,
                classification.classification_reason,
                classification.classification_status,
                classification.matched_rules,
                bool_to_i64(classification.requires_confirmation),
                classified_at,
                fingerprint,
                row.mtime,
                row.size,
                row.matched_rules,
                row.last_classified_at,
                row.classified_rule_version,
                row.path,
                row.is_stale,
                row.classification_status,
                row.lifecycle,
                row.name,
                row.extension,
                row.ctime,
                row.is_dir,
                row.file_type,
                row.risk_level,
                row.is_duplicate
            ])?;
            if changed == 1 {
                updated += 1;
                needs_confirmation += i64::from(classification.requires_confirmation);
            }
        }
    }
    if updated > 0 {
        crate::db::bump_library_query_revision_in_transaction(&tx)?;
    }
    tx.commit()?;

    Ok(RuleExecutionSummary {
        scanned: batch.len() as i64,
        updated,
        skipped: batch.len() as i64 - updated,
        needs_confirmation,
        failed_batches: None,
        failed_files: None,
        warning: None,
    })
}

pub(crate) fn classify_indexed_file(
    row: &IndexedFileRow,
    all_rules: &[Rule],
    settings: &AppSettings,
) -> Result<ClassificationUpdate, DbError> {
    classify_indexed_file_at(row, all_rules, settings, current_unix_seconds())
}

fn classify_indexed_file_at(
    row: &IndexedFileRow,
    all_rules: &[Rule],
    settings: &AppSettings,
    evaluated_at: i64,
) -> Result<ClassificationUpdate, DbError> {
    let file_type = normalized_file_type(row);
    let age_days = age_in_days(evaluated_at, row.mtime);
    let safety = classify_builtin(row, &file_type, age_days);
    let builtin = if settings.use_legacy_builtin_classification_rules {
        safety.clone()
    } else {
        fallback_classification(row)
    };
    // Keep references to the frozen rule snapshot while ranking. Cloning the
    // full rule AST for every match makes bounded impact previews scale with
    // the persisted rule count; only the winning rule's action is cloned below.
    let mut candidates = all_rules
        .iter()
        .filter_map(|rule| {
            evaluate_rule(rule, row, &file_type, age_days)
                .then_some((rule.weight + rule.priority * 0.1, rule))
        })
        .collect::<Vec<_>>();
    candidates.sort_by(|left, right| {
        right
            .0
            .partial_cmp(&left.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                right
                    .1
                    .priority
                    .partial_cmp(&left.1.priority)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| left.1.id.cmp(&right.1.id))
            .then_with(|| left.1.source.cmp(&right.1.source))
            .then_with(|| left.1.name.cmp(&right.1.name))
    });

    let top = candidates.first();
    let runner_up = candidates.get(1);
    let has_conflict = top
        .zip(runner_up)
        .map(|(top, runner_up)| top.0 - runner_up.0 <= 10.0)
        .unwrap_or(false);
    let action = top
        .map(|candidate| merge_action(&builtin.action, &candidate.1.action))
        .unwrap_or_else(|| builtin.action.clone());
    let mut matched_rule_names = candidates
        .iter()
        .map(|candidate| matched_rule_marker(candidate.1))
        .collect::<Vec<_>>();
    let confidence = top
        .map(|candidate| (candidate.0 / 100.0).clamp(0.35, 0.98))
        .unwrap_or(builtin.confidence);
    let mut risk_level = action
        .risk_level
        .clone()
        .unwrap_or_else(|| default_if_empty(&row.risk_level, "Unknown").into());
    let safety_guard_applied = safety
        .action
        .risk_level
        .as_deref()
        .is_some_and(|value| value == "Sensitive" || value == "System");
    if safety_guard_applied {
        risk_level = safety
            .action
            .risk_level
            .clone()
            .unwrap_or_else(|| "Sensitive".into());
        if !matched_rule_names
            .iter()
            .any(|rule| rule == "safety_guard:sensitive_or_system")
        {
            matched_rule_names.push("safety_guard:sensitive_or_system".to_string());
        }
    }
    let suggested_action = safe_action(
        action
            .suggested_action
            .clone()
            .unwrap_or_else(|| default_if_empty(&row.suggested_action, "Keep").into())
            .as_str(),
        risk_level.as_str(),
    );
    let suggested_target_path = build_target_path(
        row,
        &file_type,
        action.target_template.as_deref(),
        &settings.folder_naming_language,
        &OrganizeRootConfig::from(settings),
    );
    let suggested_name = build_suggested_name(row, action.rename_template.as_deref());
    let requires_confirmation = risk_level.as_str() == "Sensitive"
        || has_conflict
        || confidence < 0.65
        || suggested_action == "Review"
        || suggested_action == "DeleteCandidate";

    Ok(ClassificationUpdate {
        file_type,
        purpose: action
            .purpose
            .clone()
            .unwrap_or_else(|| default_if_empty(&row.purpose, "Unknown").into())
            .to_string(),
        lifecycle: action
            .lifecycle
            .clone()
            .unwrap_or_else(|| default_if_empty(&row.lifecycle, "Inbox").into())
            .to_string(),
        context: action
            .context
            .clone()
            .unwrap_or_else(|| row.context.clone()),
        risk_level: risk_level.to_string(),
        suggested_action,
        suggested_target_path,
        suggested_name,
        confidence,
        classification_reason: build_classification_reason(
            &matched_rule_names,
            has_conflict,
            risk_level.as_str(),
        ),
        classification_status: CLASSIFICATION_STATUS_CLASSIFIED.to_string(),
        matched_rules: serde_json::to_string(&matched_rule_names)?,
        requires_confirmation,
    })
}

fn matched_rule_marker(rule: &Rule) -> String {
    match rule.source.as_str() {
        "system" => format!("legacy_builtin:{}", rule.id),
        "learned" => format!("learned:{}", rule.id),
        _ => format!("rule:{}", rule.id),
    }
}

fn evaluate_rule(rule: &Rule, row: &IndexedFileRow, file_type: &str, age_days: i64) -> bool {
    if !rule.enabled || rule.groups.is_empty() {
        return false;
    }
    let results = rule
        .groups
        .iter()
        .map(|group| evaluate_group(group, row, file_type, age_days))
        .collect::<Vec<_>>();
    match &rule.root_operator {
        RuleOperator::And => results.iter().all(|value| *value),
        RuleOperator::Or => results.iter().any(|value| *value),
        RuleOperator::Unknown | RuleOperator::Invalid(_) => false,
    }
}

fn evaluate_group(
    group: &RuleConditionGroup,
    row: &IndexedFileRow,
    file_type: &str,
    age_days: i64,
) -> bool {
    if group.conditions.is_empty() {
        return false;
    }
    let results = group
        .conditions
        .iter()
        .map(|condition| evaluate_condition(condition, row, file_type, age_days))
        .collect::<Vec<_>>();
    match &group.operator {
        RuleOperator::Or => results.iter().any(|value| *value),
        RuleOperator::And => results.iter().all(|value| *value),
        RuleOperator::Unknown | RuleOperator::Invalid(_) => false,
    }
}

fn evaluate_condition(
    condition: &RuleCondition,
    row: &IndexedFileRow,
    file_type: &str,
    age_days: i64,
) -> bool {
    let raw = condition_value(&condition.field, row, file_type);
    let expected = json_value_to_string(&condition.value).trim().to_lowercase();
    if expected.is_empty() {
        return false;
    }
    match condition.operator.as_str() {
        // Canonical sizes are JSON floats (100.0), file sizes are integer bytes.
        "equals" if condition.field.as_str() == "size" => {
            let bytes = json_value_to_f64(&condition.value);
            bytes.fract() == 0.0 && i128::from(row.size) == bytes as i128
        }
        "greaterThan" => raw.parse::<f64>().unwrap_or(0.0) > json_value_to_f64(&condition.value),
        "lessThan" => raw.parse::<f64>().unwrap_or(0.0) < json_value_to_f64(&condition.value),
        "olderThanDays" => age_days > json_value_to_i64(&condition.value),
        "newerThanDays" => age_days < json_value_to_i64(&condition.value),
        operator => matches_rule_text(&raw, operator, &expected),
    }
}

pub(crate) fn matches_rule_text(raw: &str, operator: &str, expected_lower: &str) -> bool {
    let value = raw.to_lowercase();
    match operator {
        "contains" => value.contains(expected_lower),
        "equals" | "is" => value == expected_lower,
        "startsWith" => value.starts_with(expected_lower),
        "endsWith" => value.ends_with(expected_lower),
        _ => false,
    }
}

fn condition_value(field: &str, row: &IndexedFileRow, file_type: &str) -> String {
    match field {
        "name" => row.name.clone(),
        "extension" => {
            if row.is_dir {
                "folder".to_string()
            } else {
                row.extension.clone()
            }
        }
        "file_type" => file_type.to_string(),
        "path" => row.path.clone(),
        "directory" => parent_directory(&row.path),
        "size" => row.size.to_string(),
        "modified_at" => unix_seconds_to_iso(row.mtime),
        "is_duplicate" => row.is_duplicate.to_string(),
        "risk_level" => row.risk_level.clone(),
        _ => String::new(),
    }
}

fn merge_action(base: &RuleAction, override_action: &RuleAction) -> RuleAction {
    RuleAction {
        purpose: override_action
            .purpose
            .clone()
            .or_else(|| base.purpose.clone()),
        lifecycle: override_action
            .lifecycle
            .clone()
            .or_else(|| base.lifecycle.clone()),
        context: override_action
            .context
            .clone()
            .or_else(|| base.context.clone()),
        risk_level: override_action
            .risk_level
            .clone()
            .or_else(|| base.risk_level.clone()),
        suggested_action: override_action
            .suggested_action
            .clone()
            .or_else(|| base.suggested_action.clone()),
        target_template: override_action
            .target_template
            .clone()
            .or_else(|| base.target_template.clone()),
        rename_template: override_action
            .rename_template
            .clone()
            .or_else(|| base.rename_template.clone()),
    }
}

fn build_classification_reason(
    matched_rules: &[String],
    has_conflict: bool,
    risk_level: &str,
) -> String {
    let mut parts = if matched_rules.is_empty() {
        vec!["No strong rule matched".to_string()]
    } else {
        vec![format!(
            "Matched {}",
            matched_rules
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        )]
    };
    if has_conflict {
        parts.push("similar rule scores require review".to_string());
    }
    if risk_level == "Sensitive" {
        parts.push("sensitive files require manual confirmation".to_string());
    }
    parts.join("; ")
}

fn safe_action(action: &str, risk_level: &str) -> String {
    if (risk_level == "Sensitive" && action != "Keep") || action == "DeleteCandidate" {
        "Review".to_string()
    } else {
        action.to_string()
    }
}

fn fallback_classification(row: &IndexedFileRow) -> BuiltinClassification {
    // Rule outputs (including a resolved absolute target) are never defaults
    // for the next run. The version also identifies older no-match rows that
    // inherited a target after their last rule marker disappeared.
    let from_engine = row.classified_rule_version.len() == 64
        && row
            .classified_rule_version
            .bytes()
            .all(|b| b.is_ascii_hexdigit());
    if from_engine && !row_has_protected_classification(row) {
        return BuiltinClassification {
            action: RuleAction {
                purpose: Some("Unknown".into()),
                lifecycle: Some("Inbox".into()),
                context: Some(String::new()),
                risk_level: Some(default_if_empty(&row.risk_level, "Unknown").into()),
                suggested_action: Some("Keep".into()),
                ..RuleAction::default()
            },
            confidence: 0.0,
        };
    }
    BuiltinClassification {
        action: RuleAction {
            purpose: Some(default_if_empty(&row.purpose, "Unknown").into()),
            lifecycle: Some(default_if_empty(&row.lifecycle, "Inbox").into()),
            risk_level: Some(default_if_empty(&row.risk_level, "Unknown").into()),
            suggested_action: Some(default_if_empty(&row.suggested_action, "Keep").into()),
            target_template: (!row.suggested_target_path.trim().is_empty())
                .then(|| row.suggested_target_path.clone()),
            context: Some(row.context.clone()),
            ..RuleAction::default()
        },
        confidence: row.confidence.clamp(0.0, 1.0),
    }
}

pub(crate) fn normalized_file_type(row: &IndexedFileRow) -> String {
    effective_file_type(&row.file_type, &row.extension, row.is_dir).to_string()
}

pub(crate) fn effective_file_type<'a>(stored: &'a str, extension: &str, is_dir: bool) -> &'a str {
    if stored.is_empty() || stored == "Other" {
        infer_file_type(extension, is_dir)
    } else {
        stored
    }
}

fn default_if_empty(value: &str, fallback: &str) -> String {
    if value.is_empty() {
        fallback.to_string()
    } else {
        value.to_string()
    }
}

fn json_value_to_string(value: &Value) -> String {
    match value {
        Value::String(value) => value.clone(),
        Value::Number(value) => value.to_string(),
        Value::Bool(value) => value.to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn json_value_to_f64(value: &Value) -> f64 {
    match value {
        Value::Number(value) => value.as_f64().unwrap_or(0.0),
        Value::String(value) => value.parse().unwrap_or(0.0),
        Value::Bool(true) => 1.0,
        Value::Bool(false) => 0.0,
        _ => 0.0,
    }
}

fn json_value_to_i64(value: &Value) -> i64 {
    json_value_to_f64(value) as i64
}

#[cfg(test)]
mod concurrent_classification_tests {
    use super::*;

    struct TestDir(std::path::PathBuf);

    impl TestDir {
        fn new() -> Self {
            let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(".tmp-tests")
                .join(format!("classification-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&root).unwrap();
            Self(root)
        }

        fn database(&self) -> Database {
            Database::open(self.0.join("db.sqlite")).unwrap()
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn seed_files(db: &Database, count: usize) {
        // Equal names and timestamps exercise page boundaries. Include zero
        // and negative rowids, which are valid for the files table.
        db.conn()
            .unwrap()
            .execute(
                "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n < ?1)
             INSERT INTO files (rowid,id,path,name,extension,size,mtime,ctime)
             SELECT n-2,'item-'||n,'/paged/'||n||'/same.txt','same.txt','txt',20,3,3 FROM seq",
                [count as i64],
            )
            .unwrap();
    }

    #[test]
    fn incremental_inputs_follow_path_and_age_without_overwriting_user_corrections() {
        let dir = TestDir::new();
        let db = dir.database();
        seed_files(&db, 1);
        let conn = db.conn().unwrap();
        let mut pages =
            ClassificationPages::new(&conn, scoped_files_sql(None), RuleExecutionMode::InboxOnly)
                .unwrap();
        let mut row = pages.next(&conn).unwrap().unwrap().remove(0);
        let settings = AppSettings {
            use_legacy_builtin_classification_rules: true,
            ..Default::default()
        };
        let snapshot =
            |age: i64| ClassificationInputs::new(&[], &settings, 3 + 86_400 * age).unwrap();
        let inputs = snapshot(13);
        row.last_classified_at = 1;
        row.last_classified_size = row.size;
        row.last_classified_mtime = row.mtime;
        row.classified_rule_version = inputs.fingerprint(&row, &row.risk_level);
        assert!(!should_classify_file(&row, &snapshot(14)));
        assert!(should_classify_file(&row, &snapshot(15)));
        row.path = "/other/same.txt".into();
        assert!(should_classify_file(&row, &inputs));
        row.matched_rules = r#"["user_correction"]"#.into();
        assert!(!should_classify_file(&row, &inputs));
    }

    #[test]
    fn inbox_scope_and_paths_work_with_one_pool_slot_available() {
        let dir = TestDir::new();
        let db = dir.database();
        seed_files(&db, 3);
        let mut slots = 0;
        db.for_each_test_connection(|_| {
            slots += 1;
            Ok(())
        })
        .unwrap();
        let _held = (1..slots).map(|_| db.conn().unwrap()).collect::<Vec<_>>();

        let paths = db
            .execute_rules_for_paths(&["/paged/1/same.txt".into()], vec![])
            .unwrap();
        assert_eq!((paths.scanned, paths.updated), (1, 1));
        let scope = db
            .execute_rules_for_scope(
                &LibraryScope::Roots {
                    roots: vec!["/paged/2".into()],
                },
                vec![],
            )
            .unwrap();
        assert_eq!((scope.scanned, scope.updated), (1, 1));
        let inbox = db.execute_rules_on_inbox(vec![]).unwrap();
        assert_eq!(inbox.updated, 1);
    }

    #[test]
    fn v2_reports_committed_prefix_when_next_page_fails() {
        let dir = TestDir::new();
        let db = dir.database();
        seed_files(&db, CLASSIFY_BATCH_SIZE + 2);
        db.conn()
            .unwrap()
            .execute_batch(&format!(
                "INSERT INTO scan_roots (id, normalized_path, display_name, source_kind, enabled,
                    health_status, needs_reconciliation, watcher_rule_recovery_required,
                    watcher_revision, watcher_applied_revision, created_at, updated_at)
               VALUES ('paged', '/paged', 'paged', 'file_library', 1, 'healthy', 0, 0, 0, 0, 1, 1);
             CREATE TRIGGER fail_next_page BEFORE UPDATE OF classified_rule_version ON files
                WHEN OLD.id = 'item-{}' BEGIN SELECT RAISE(ABORT,'test interruption');END;",
                CLASSIFY_BATCH_SIZE + 2
            ))
            .unwrap();
        let request = ExecuteRulesForScopeV2Request {
            scope: FileLibraryScopeV2::Roots {
                scan_root_ids: vec!["paged".into()],
            },
            mode: RuleExecutionMode::AllChangedOrRuleChanged,
            expected_catalog_revision: db.get_rule_catalog_state().unwrap().revision,
            confirmed: true,
        };
        let before = current_library_revision(&db.conn().unwrap()).unwrap();
        let outcome = db.execute_rules_for_scope_v2(request.clone()).unwrap();
        let partial = outcome.partial.unwrap();
        assert_eq!(partial.failed_batch, Some(2));
        assert_eq!(partial.committed_library_revision, before + 1);
        assert_eq!(
            current_library_revision(&db.conn().unwrap()).unwrap(),
            before + 1
        );
        assert_eq!(outcome.summary.updated, CLASSIFY_BATCH_SIZE as i64);
        assert_eq!(outcome.summary.failed_files, Some(2));
        assert_eq!(outcome.summary.skipped, 0);
        assert_eq!(outcome.summary.failed_batches, Some(1));
        let classified: i64 = db
            .conn()
            .unwrap()
            .query_row(
                "SELECT count(*) FROM files WHERE last_classified_at > 0",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(classified, CLASSIFY_BATCH_SIZE as i64);
        db.conn()
            .unwrap()
            .execute_batch("DROP TRIGGER fail_next_page;")
            .unwrap();
        let rerun = db.execute_rules_for_scope_v2(request).unwrap();
        assert!(rerun.partial.is_none());
        assert_eq!(rerun.summary.updated, 2);
    }

    #[test]
    fn v2_counts_sparse_publications_and_skips_fully_classified_pages() {
        let dir = TestDir::new();
        let db = dir.database();
        let total = 2 * CLASSIFY_BATCH_SIZE + 3;
        seed_files(&db, total);
        db.conn()
            .unwrap()
            .execute_batch(
                r#"INSERT INTO scan_roots (id, normalized_path, display_name, source_kind, enabled,
                    health_status, needs_reconciliation, watcher_rule_recovery_required,
                    watcher_revision, watcher_applied_revision, created_at, updated_at)
               VALUES ('paged', '/paged', 'paged', 'file_library', 1, 'healthy', 0, 0, 0, 0, 1, 1);
               UPDATE files SET matched_rules='["user_correction"]' WHERE rowid % 2 = 0;"#,
            )
            .unwrap();
        let revision = || current_library_revision(&db.conn().unwrap()).unwrap();
        let before = revision();
        let request = ExecuteRulesForScopeV2Request {
            scope: FileLibraryScopeV2::Roots {
                scan_root_ids: vec!["paged".into()],
            },
            mode: RuleExecutionMode::AllChangedOrRuleChanged,
            expected_catalog_revision: db.get_rule_catalog_state().unwrap().revision,
            confirmed: true,
        };
        let first = db
            .execute_rules_for_scope_v2(request.clone())
            .unwrap()
            .summary;
        assert_eq!(first.scanned, total as i64);
        assert_eq!(first.skipped, (total / 2) as i64);
        assert_eq!(first.updated, first.scanned - first.skipped);
        assert_eq!(revision(), before + 3);

        let second = db.execute_rules_for_scope_v2(request).unwrap().summary;
        assert_eq!(
            (second.scanned, second.updated, second.skipped),
            (total as i64, 0, total as i64)
        );
        assert_eq!(revision(), before + 3);
    }

    #[test]
    fn page_releases_wal_and_stale_v2_writes_fail_before_publication() {
        let dir = TestDir::new();
        let db = dir.database();
        seed_files(&db, CLASSIFY_BATCH_SIZE + 1);
        let mut conn = db.conn().unwrap();
        let revision = current_library_revision(&conn).unwrap();
        let mut pages =
            ClassificationPages::new(&conn, scoped_files_sql(None), RuleExecutionMode::InboxOnly)
                .unwrap();
        let batch = pages.next(&conn).unwrap().unwrap();
        assert_eq!(batch.len(), CLASSIFY_BATCH_SIZE);

        // A concurrent writer can checkpoint the entire WAL between pages,
        // even while the first batch and its pooled connection are alive.
        // Keep the writer outside r2d2. Leasing another slot can trigger a
        // background idle connection's schema read during the checkpoint.
        // A cursor pinned by pages cannot clear within this wait because its
        // connection and page iterator stay alive on this very thread.
        let mut other = rusqlite::Connection::open(db.path()).unwrap();
        other
            .busy_timeout(std::time::Duration::from_secs(1))
            .unwrap();
        let tx = other.transaction().unwrap();
        tx.execute(
            "INSERT INTO files (id,path,name) VALUES ('later','/paged/later','later')",
            [],
        )
        .unwrap();
        crate::db::bump_library_query_revision_in_transaction(&tx).unwrap();
        tx.commit().unwrap();
        let checkpoint: (i64, i64, i64) = other
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .unwrap();
        assert_eq!(checkpoint, (0, 0, 0));

        let error = execute_classification_batch(
            &mut conn,
            &batch,
            &[],
            &ClassificationInputs::new(&[], &AppSettings::default(), 1).unwrap(),
            &AppSettings::default(),
            Some(revision),
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "rule_execution_snapshot_stale");
        assert_eq!(current_library_revision(&conn).unwrap(), revision + 1);
        let tail = pages.next(&conn).unwrap().unwrap();
        assert_eq!(tail.len(), 1);
        assert_eq!(tail[0].id, format!("item-{}", CLASSIFY_BATCH_SIZE + 1));
        assert!(pages.next(&conn).unwrap().is_none());
    }

    #[test]
    fn stale_batch_preserves_correction_and_ignores_input_order_for_ties() {
        let dir = TestDir::new();
        let db = dir.database();
        let mut conn = db.conn().unwrap();
        conn.execute(
            "INSERT INTO files (id,path,name,extension,size,mtime,ctime,is_dir,state_code)
            VALUES ('sample','/sample.txt','sample.txt','txt',20,3,3,0,0)",
            [],
        )
        .unwrap();
        let row = conn
            .query_row(
                "SELECT id,path,name,extension,size,mtime,ctime,is_dir,state_code,
            file_type,purpose,lifecycle,context,risk_level,suggested_action,suggested_target_path,
            suggested_name,confidence,classification_reason,classification_status,matched_rules,
            requires_confirmation,content_hash,0,is_stale,last_seen_at,last_classified_at,
            classified_rule_version,last_classified_mtime,last_classified_size FROM files",
                [],
                indexed_file_from_row,
            )
            .unwrap();
        let settings = AppSettings::default();
        let mut a = legacy_builtin_classification_rules()
            .into_iter()
            .find(|rule| evaluate_rule(rule, &row, "Document", 1))
            .expect("matching rule");
        a.id = "a".into();
        let mut b = a.clone();
        b.id = "b".into();
        b.name = "other".into();
        let f = |rules: &[Rule]| {
            classify_indexed_file(&row, rules, &settings)
                .unwrap()
                .matched_rules
        };
        let forward = f(&[a.clone(), b.clone()]);
        assert_eq!(forward, f(&[b, a]));
        assert_ne!(forward, "[]");
        conn.execute(
            r#"UPDATE files SET matched_rules='["user_correction"]', purpose='user'"#,
            [],
        )
        .unwrap();
        let result = execute_classification_batch(
            &mut conn,
            &[row],
            &[],
            &ClassificationInputs::new(&[], &settings, 1).unwrap(),
            &settings,
            None,
        )
        .unwrap();
        assert_eq!(
            (result.updated, result.skipped, result.needs_confirmation),
            (0, 1, 0)
        );
        assert_eq!(
            conn.query_row("SELECT purpose FROM files", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "user"
        );
    }
}
