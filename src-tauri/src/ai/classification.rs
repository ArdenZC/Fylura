//! Production admission and the diagnostic parser. Direct provider execution and
//! the historical files writer are compiled only in the compatibility tests.
use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use rusqlite::{params_from_iter, types::Value as SqlValue};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Runtime, State, WebviewWindow};

use super::{
    prompts::{
        ai_file_classification_system_prompt,
        build_ai_classification_prompt as build_ai_classification_prompt_body, clean_ai_json_text,
        extract_first_json_value,
    },
    schema::{AIChatMessage, AIProviderKind},
    semantic::FILE_TYPES,
    settings::{get_ai_settings_for_db, normalize_ai_settings, AISettings},
};
use crate::{
    db::{
        indexed_file_from_row, normalize_path_text, parent_directory, scoped_files_sql,
        trim_trailing_path_separators, unix_seconds_to_iso, Database, DbError, IndexedFileRow,
        LibraryScope,
    },
    file_naming::{
        filename_has_mismatched_extension, normalize_proposed_file_name, ExtensionChangePolicy,
    },
    window_auth::require_main_window,
};

pub const AI_CLASSIFICATION_PROGRESS_EVENT: &str = "ai-classification-progress";
const DEFAULT_AI_CLASSIFICATION_LIMIT: u32 = 100;

#[derive(Clone, Default)]
pub struct AIClassificationCancellationToken {
    transition: Arc<std::sync::Mutex<()>>,
    cancel: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
}

impl AIClassificationCancellationToken {
    pub(crate) fn begin(&self) -> Result<AIClassificationRunGuard, String> {
        let _transition = self.transition.lock().unwrap_or_else(|e| e.into_inner());
        self.running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .map_err(|_| "Another AI classification job is already running.".to_string())?;
        self.cancel.store(false, Ordering::Release);
        Ok(AIClassificationRunGuard {
            cancel: Arc::clone(&self.cancel),
            running: Arc::clone(&self.running),
        })
    }

    pub fn cancel_for_lifecycle(&self) {
        let _transition = self.transition.lock().unwrap_or_else(|e| e.into_inner());
        self.cancel.store(true, Ordering::Release);
    }
}

pub(crate) struct AIClassificationRunGuard {
    cancel: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
}

impl AIClassificationRunGuard {
    pub(crate) fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }
}

impl Drop for AIClassificationRunGuard {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Release);
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AIClassificationProgressPayload {
    pub job_id: String,
    pub processed: usize,
    pub total: usize,
    pub batch_index: usize,
    pub batch_count: usize,
    pub completed_batches: usize,
    pub failed_batches: usize,
    pub updated: i64,
    pub skipped: i64,
    pub needs_confirmation: i64,
    pub stage: String,
    pub current_file_preview: String,
    pub elapsed_ms: u128,
    pub estimated_remaining_ms: Option<u128>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AIClassificationOptions {
    pub pending_only: Option<bool>,
    pub only_unclassified: Option<bool>,
    pub only_low_confidence: Option<bool>,
    pub limit: Option<u32>,
    pub force: Option<bool>,
    pub allow_overwrite_user_corrections: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AIClassificationInputFile {
    pub ref_id: String,
    pub name: String,
    pub extension: String,
    pub path: Option<String>,
    pub parent: Option<String>,
    pub size: i64,
    pub modified_at: String,
    pub is_dir: bool,
    pub existing_file_type: String,
    pub existing_purpose: String,
    pub existing_lifecycle: String,
    pub existing_risk_level: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AIClassificationOutput {
    #[serde(default, alias = "ref_id")]
    pub ref_id: Option<String>,
    #[serde(default)]
    pub id: String,
    #[serde(default = "default_file_type", alias = "file_type")]
    pub file_type: String,
    #[serde(default = "default_purpose", alias = "purpose")]
    pub purpose: String,
    #[serde(default = "default_lifecycle", alias = "lifecycle")]
    pub lifecycle: String,
    #[serde(default, alias = "context")]
    pub context: String,
    #[serde(default = "default_risk_level", alias = "risk_level")]
    pub risk_level: String,
    #[serde(default = "default_suggested_action", alias = "suggested_action")]
    pub suggested_action: String,
    #[serde(default, alias = "target_template")]
    pub target_template: String,
    #[serde(default, alias = "suggested_name")]
    pub suggested_name: Option<String>,
    #[serde(default = "default_confidence", alias = "confidence")]
    pub confidence: f64,
    #[serde(default, alias = "reason")]
    pub reason: String,
    #[serde(default, alias = "keywords")]
    pub keywords: Vec<String>,
    #[serde(
        default = "default_requires_confirmation",
        alias = "requires_confirmation"
    )]
    pub requires_confirmation: bool,
    #[serde(skip)]
    pub missing_optional_fields: Vec<String>,
    #[serde(skip)]
    pub fallback_applied: bool,
    #[serde(skip)]
    pub item_parse_warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct SanitizedAIClassification {
    id: String,
    file_type: String,
    purpose: String,
    lifecycle: String,
    context: String,
    risk_level: String,
    suggested_action: String,
    target_template: String,
    suggested_name: String,
    confidence: f64,
    reason: String,
    keywords: Vec<String>,
    requires_confirmation: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct AIClassificationIdEntry {
    pub(crate) ref_id: String,
    pub(crate) real_file_id: String,
    pub(crate) path: String,
    pub(crate) name: String,
    pub(crate) extension: String,
    pub(crate) is_dir: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct AIClassificationIdResolution {
    pub(crate) real_file_id: String,
    pub(crate) returned_ref_id: Option<String>,
    pub(crate) returned_id: Option<String>,
    pub(crate) matched: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct AIClassificationIdMap {
    pub(crate) entries: Vec<AIClassificationIdEntry>,
    ref_to_id: HashMap<String, String>,
    real_ids: HashSet<String>,
    path_to_id: HashMap<String, String>,
}

impl AIClassificationIdMap {
    pub(crate) fn from_targets(targets: &[IndexedFileRow]) -> Self {
        let ref_ids = targets
            .iter()
            .enumerate()
            .map(|(index, _)| format!("f{}", index + 1))
            .collect::<Vec<_>>();
        Self::from_targets_with_ref_ids(targets, &ref_ids)
    }

    pub(crate) fn from_targets_with_ref_ids(
        targets: &[IndexedFileRow],
        ref_ids: &[String],
    ) -> Self {
        let mut entries = Vec::with_capacity(targets.len());
        let mut ref_to_id = HashMap::with_capacity(targets.len());
        let mut real_ids = HashSet::with_capacity(targets.len());
        let mut path_to_id = HashMap::with_capacity(targets.len() * 2);
        for (index, row) in targets.iter().enumerate() {
            let ref_id = ref_ids
                .get(index)
                .cloned()
                .unwrap_or_else(|| format!("f{}", index + 1));
            entries.push(AIClassificationIdEntry {
                ref_id: ref_id.clone(),
                real_file_id: row.id.clone(),
                path: row.path.clone(),
                name: row.name.clone(),
                extension: row.extension.clone(),
                is_dir: row.is_dir,
            });
            ref_to_id.insert(ref_id, row.id.clone());
            real_ids.insert(row.id.clone());
            for key in path_keys(&row.path) {
                path_to_id.entry(key).or_insert_with(|| row.id.clone());
            }
        }
        Self {
            entries,
            ref_to_id,
            real_ids,
            path_to_id,
        }
    }

    pub(crate) fn resolve_output(
        &self,
        output: &AIClassificationOutput,
    ) -> Result<AIClassificationIdResolution, String> {
        let returned_ref_id = output
            .ref_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToString::to_string);
        let returned_id = output.id.trim();
        let returned_id = (!returned_id.is_empty()).then(|| returned_id.to_string());

        if let Some(ref_id) = returned_ref_id.as_deref() {
            let Some(real_file_id) = self.ref_to_id.get(ref_id) else {
                return Err("AI classification refId was not part of the request.".to_string());
            };
            return Ok(AIClassificationIdResolution {
                real_file_id: real_file_id.clone(),
                returned_ref_id,
                returned_id,
                matched: true,
            });
        }

        let Some(id) = returned_id.as_deref() else {
            return Err("AI classification result did not include refId.".to_string());
        };
        if let Some(real_file_id) = self.ref_to_id.get(id) {
            return Ok(AIClassificationIdResolution {
                real_file_id: real_file_id.clone(),
                returned_ref_id,
                returned_id,
                matched: true,
            });
        }
        if self.real_ids.contains(id) {
            return Ok(AIClassificationIdResolution {
                real_file_id: id.to_string(),
                returned_ref_id,
                returned_id,
                matched: true,
            });
        }
        for key in path_keys(id) {
            if let Some(real_file_id) = self.path_to_id.get(&key) {
                return Ok(AIClassificationIdResolution {
                    real_file_id: real_file_id.clone(),
                    returned_ref_id,
                    returned_id,
                    matched: true,
                });
            }
        }
        if is_path_like(id) {
            return Err(
                "AI returned file path instead of refId. This result was not applied.".to_string(),
            );
        }
        Err("AI classification id was not part of the request.".to_string())
    }

    fn entry_for_file_id(&self, file_id: &str) -> Option<&AIClassificationIdEntry> {
        self.entries
            .iter()
            .find(|entry| entry.real_file_id == file_id)
    }
}

/// A request receipt only. Completion belongs to Managed AI and requires a live binding.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassificationAdmission {
    pub scanned: i64,
    pub queued: i64,
    pub skipped: i64,
    pub blocker_code: Option<&'static str>,
}

fn queue_classification(
    db: &Database,
    targets: &[IndexedFileRow],
    force: bool,
    guard: &AIClassificationRunGuard,
) -> Result<ClassificationAdmission, DbError> {
    let scanned = targets.len() as i64;
    let mut conn = db.conn()?;
    // Acquire SQLite's writer slot before checking cancellation. A cancellation
    // that races this check must then see these inserts in its queue update.
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let check = || {
        if guard.cancelled() {
            Err(DbError::Validation("ai_classification_cancelled".into()))
        } else {
            Ok(())
        }
    };
    check()?;
    let admission = crate::global_index::enqueue_managed_ai_for_library_files(
        &tx,
        targets.iter().map(|row| row.id.as_str()),
        force,
    )?;
    check()?;
    let queued = admission.queued as i64;
    tx.commit()?;
    if queued > 0 {
        db.notify_managed_ai_work();
    }
    Ok(ClassificationAdmission {
        scanned,
        queued,
        skipped: scanned - queued,
        blocker_code: admission.blocker,
    })
}

#[tauri::command]
pub async fn classify_files_with_ai<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    _app: AppHandle<R>,
    cancellation: State<'_, AIClassificationCancellationToken>,
    scope: LibraryScope,
    options: Option<AIClassificationOptions>,
) -> Result<ClassificationAdmission, String> {
    require_main_window(&window)?;
    let guard = cancellation.begin()?;
    let db = db.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        let settings = normalize_ai_settings(get_ai_settings_for_db(&db).map_err(string_error)?);
        if !settings.enabled {
            return Err("AI classification is disabled.".to_string());
        }
        if settings.provider == AIProviderKind::OpenAICompatible
            && settings.api_key.trim().is_empty()
        {
            return Err("Cloud AI credentials are required.".to_string());
        }
        let force = options
            .as_ref()
            .and_then(|options| options.force)
            .unwrap_or(false);
        let targets = collect_ai_classification_targets(&db, &scope, options.as_ref(), &settings)
            .map_err(string_error)?;
        queue_classification(&db, &targets, force, &_guard).map_err(string_error)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn classify_selected_files_with_ai<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    _app: AppHandle<R>,
    cancellation: State<'_, AIClassificationCancellationToken>,
    file_ids: Vec<String>,
) -> Result<ClassificationAdmission, String> {
    require_main_window(&window)?;
    let guard = cancellation.begin()?;
    let db = db.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        let settings = normalize_ai_settings(get_ai_settings_for_db(&db).map_err(string_error)?);
        if !settings.enabled {
            return Err("AI classification is disabled.".to_string());
        }
        if settings.provider == AIProviderKind::OpenAICompatible
            && settings.api_key.trim().is_empty()
        {
            return Err("Cloud AI credentials are required.".to_string());
        }
        let targets =
            collect_selected_ai_classification_targets(&db, &file_ids).map_err(string_error)?;
        queue_classification(&db, &targets, true, &_guard).map_err(string_error)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub fn cancel_ai_classification<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    cancellation: State<'_, AIClassificationCancellationToken>,
) -> Result<(), String> {
    require_main_window(&window)?;
    let _transition = cancellation
        .transition
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    cancellation.cancel.store(true, Ordering::Release);
    db.cancel_managed_ai_queue()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

pub(crate) fn collect_ai_classification_targets(
    db: &Database,
    scope: &LibraryScope,
    options: Option<&AIClassificationOptions>,
    _settings: &AISettings,
) -> Result<Vec<IndexedFileRow>, DbError> {
    let limit = options
        .and_then(|options| options.limit)
        .unwrap_or(DEFAULT_AI_CLASSIFICATION_LIMIT)
        .clamp(1, 5000);
    let force = options.and_then(|options| options.force).unwrap_or(false);
    let allow_overwrite_user_corrections = options
        .and_then(|options| options.allow_overwrite_user_corrections)
        .unwrap_or(false);
    let pending_only = options
        .and_then(|options| options.pending_only)
        .unwrap_or(false);
    let only_unclassified = options
        .and_then(|options| options.only_unclassified)
        .unwrap_or(!pending_only);
    let only_low_confidence = options
        .and_then(|options| options.only_low_confidence)
        .unwrap_or(false);
    let mut filters = Vec::new();
    if pending_only {
        filters.push(
            "(
                f.classification_status <> 'classified'
                OR f.confidence < 0.65
                OR f.requires_confirmation = 1
                OR f.last_classified_mtime <> f.mtime
                OR f.last_classified_size <> f.size
            )",
        );
    }
    if only_unclassified {
        filters.push("f.classification_status <> 'classified'");
    }
    if only_low_confidence {
        filters.push("f.confidence < 0.65");
    }
    if !allow_overwrite_user_corrections {
        filters.push(
            "NOT (
                f.matched_rules LIKE '%user_correction%'
                OR f.matched_rules LIKE '%user_confirmed%'
                OR f.matched_rules LIKE '%manual%'
                OR f.matched_rules LIKE '%learned:%'
            )",
        );
    }
    if !force {
        filters.push(
            "NOT (
                f.classification_status = 'classified'
                AND f.confidence >= 0.65
                AND f.requires_confirmation = 0
                AND f.last_classified_mtime = f.mtime
                AND f.last_classified_size = f.size
            )",
        );
    }
    let where_clause = if filters.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", filters.join(" AND "))
    };
    let scoped = scoped_files_sql(Some(scope));
    let sql = format!(
        r#"
        WITH {}
        {}
        FROM scoped_files AS f
        {}
        ORDER BY f.mtime DESC, f.name COLLATE NOCASE ASC
        LIMIT ?
        "#,
        scoped.cte,
        select_indexed_file_columns("f"),
        where_clause
    );
    let mut params = scoped.params;
    params.push(SqlValue::Integer(i64::from(limit)));
    query_indexed_file_rows(db, &sql, params)
}

pub(crate) fn collect_selected_ai_classification_targets(
    db: &Database,
    file_ids: &[String],
) -> Result<Vec<IndexedFileRow>, DbError> {
    let mut ids = Vec::new();
    for id in file_ids
        .iter()
        .map(|id| id.trim())
        .filter(|id| !id.is_empty())
    {
        if !ids.iter().any(|existing| existing == id) {
            ids.push(id.to_string());
        }
        if ids.len() >= 500 {
            break;
        }
    }
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = std::iter::repeat_n("?", ids.len())
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        r#"
        {}
        FROM files AS f
        WHERE f.is_stale = 0
          AND f.id IN ({placeholders})
        ORDER BY f.mtime DESC, f.name COLLATE NOCASE ASC
        "#,
        select_indexed_file_columns("f")
    );
    let params = ids.into_iter().map(SqlValue::Text).collect::<Vec<_>>();
    query_indexed_file_rows(db, &sql, params)
}

pub(crate) fn build_ai_classification_prompt(
    targets: &[IndexedFileRow],
    settings: &AISettings,
) -> Result<Vec<AIChatMessage>, String> {
    build_ai_classification_prompt_with_ref_ids(targets, settings, None)
}

fn build_ai_classification_prompt_with_ref_ids(
    targets: &[IndexedFileRow],
    settings: &AISettings,
    ref_ids: Option<&[String]>,
) -> Result<Vec<AIChatMessage>, String> {
    let id_map = ref_ids
        .map(|ref_ids| AIClassificationIdMap::from_targets_with_ref_ids(targets, ref_ids))
        .unwrap_or_else(|| AIClassificationIdMap::from_targets(targets));
    let files = targets
        .iter()
        .zip(id_map.entries.iter())
        .map(|(row, entry)| ai_input_file_from_row(row, settings, &entry.ref_id))
        .collect::<Vec<_>>();
    let user_prompt = build_ai_classification_prompt_body(&files)?;
    Ok(vec![
        AIChatMessage {
            role: "system".to_string(),
            content: ai_file_classification_system_prompt(settings.enable_thinking),
        },
        AIChatMessage {
            role: "user".to_string(),
            content: user_prompt,
        },
    ])
}

pub(crate) fn parse_ai_classification_response(
    content: &str,
) -> Result<Vec<AIClassificationOutput>, String> {
    let cleaned = clean_ai_json_text(content);
    let value = serde_json::from_str::<serde_json::Value>(&cleaned)
        .or_else(|_| {
            extract_first_json_value(content)
                .ok_or_else(|| {
                    serde_json::Error::io(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "no JSON value found",
                    ))
                })
                .and_then(|value| serde_json::from_str::<serde_json::Value>(&value))
        })
        .map_err(|error| ai_classification_json_error(content, &error.to_string()))?;
    classification_outputs_from_value(value)
        .map_err(|error| ai_classification_json_error(content, &error))
}

pub(crate) fn sanitize_ai_classification_result(
    output: AIClassificationOutput,
    id_map: &AIClassificationIdMap,
) -> Result<SanitizedAIClassification, String> {
    let resolution = id_map.resolve_output(&output)?;
    let id = resolution.real_file_id;
    let file_type = require_allowed("fileType", &output.file_type, FILE_TYPES)?;
    let purpose = require_allowed("purpose", &output.purpose, PURPOSES)?;
    let lifecycle = require_allowed("lifecycle", &output.lifecycle, LIFECYCLES)?;
    let risk_level = require_allowed("riskLevel", &output.risk_level, RISK_LEVELS)?;
    let mut suggested_action = require_allowed(
        "suggestedAction",
        &output.suggested_action,
        SUGGESTED_ACTIONS,
    )?;
    let target_template = sanitize_target_template(&output.target_template)?;
    let source = id_map
        .entry_for_file_id(&id)
        .ok_or_else(|| "AI classification result was not part of the request.".to_string())?;
    let suggested_name = sanitize_suggested_name(output.suggested_name.as_deref());
    let (target_template, suggested_name, target_template_warning) =
        split_filename_from_target_template(target_template, suggested_name, &source.extension);
    let (suggested_name, suggested_name_warning) = if suggested_name.trim().is_empty() {
        (suggested_name, None)
    } else {
        match normalize_proposed_file_name(
            &source.name,
            &source.extension,
            &suggested_name,
            source.is_dir,
            ExtensionChangePolicy::Preserve,
        ) {
            Ok(name) => (name, None),
            Err(error) => (String::new(), Some(error)),
        }
    };
    let confidence = output.confidence.clamp(0.0, 1.0);
    let mut requires_confirmation = output.requires_confirmation;
    let mut reason = output.reason.trim().chars().take(500).collect::<String>();
    if output.fallback_applied {
        requires_confirmation = true;
    }

    if risk_level == "Sensitive" {
        suggested_action = "Review".to_string();
        requires_confirmation = true;
    }
    if suggested_action == "DeleteCandidate" {
        suggested_action = "Review".to_string();
    }
    if confidence < 0.65 || suggested_action == "Review" {
        requires_confirmation = true;
    }
    if target_template.is_empty()
        && matches!(
            suggested_action.as_str(),
            "Move" | "MoveAndRename" | "Archive"
        )
    {
        suggested_action = "Review".to_string();
        requires_confirmation = true;
    }
    for warning in [target_template_warning, suggested_name_warning]
        .into_iter()
        .flatten()
    {
        suggested_action = "Review".to_string();
        requires_confirmation = true;
        reason = append_ai_warning(&reason, &warning);
    }

    let value = SanitizedAIClassification {
        id,
        file_type,
        purpose,
        lifecycle,
        context: output.context.trim().chars().take(120).collect(),
        risk_level,
        suggested_action,
        target_template,
        suggested_name,
        confidence,
        reason,
        keywords: output
            .keywords
            .into_iter()
            .map(|keyword| keyword.trim().chars().take(40).collect::<String>())
            .filter(|keyword| !keyword.is_empty())
            .take(12)
            .collect(),
        requires_confirmation,
    };
    // Even diagnostics must reject NUL-delimited provider fields. Never
    // treat an invalid action or unsafe auto-confirmation as a valid parse.
    if !value.confidence.is_finite()
        || (value.suggested_action == "Review" && !value.requires_confirmation)
        || [
            &value.id,
            &value.file_type,
            &value.purpose,
            &value.lifecycle,
            &value.context,
            &value.risk_level,
            &value.suggested_action,
            &value.target_template,
            &value.suggested_name,
            &value.reason,
        ]
        .into_iter()
        .chain(value.keywords.iter())
        .any(|field| field.contains('\0'))
    {
        return Err("Invalid AI classification field or review policy.".into());
    }
    Ok(value)
}

fn query_indexed_file_rows(
    db: &Database,
    sql: &str,
    params: Vec<SqlValue>,
) -> Result<Vec<IndexedFileRow>, DbError> {
    let conn = db.conn()?;
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params_from_iter(params.iter()), indexed_file_from_row)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(DbError::from)
}

fn select_indexed_file_columns(alias: &str) -> String {
    format!(
        r#"
        SELECT {alias}.id, {alias}.path, {alias}.name, {alias}.extension, {alias}.size,
               {alias}.mtime, {alias}.ctime, {alias}.is_dir, {alias}.state_code,
               {alias}.file_type, {alias}.purpose, {alias}.lifecycle, {alias}.context,
               {alias}.risk_level, {alias}.suggested_action, {alias}.suggested_target_path,
               {alias}.suggested_name, {alias}.confidence, {alias}.classification_reason,
               {alias}.classification_status, {alias}.matched_rules, {alias}.requires_confirmation,
               {alias}.content_hash,
               EXISTS (SELECT 1 FROM active_duplicate_membership WHERE file_id = {alias}.id) AS is_duplicate,
               {alias}.is_stale, {alias}.last_seen_at,
               {alias}.last_classified_at, {alias}.classified_rule_version,
               {alias}.last_classified_mtime, {alias}.last_classified_size
        "#
    )
}

fn ai_input_file_from_row(
    row: &IndexedFileRow,
    settings: &AISettings,
    ref_id: &str,
) -> AIClassificationInputFile {
    AIClassificationInputFile {
        ref_id: ref_id.to_string(),
        name: row.name.clone(),
        extension: row.extension.clone(),
        path: settings.send_full_path.then(|| row.path.clone()),
        parent: settings
            .send_parent_path
            .then(|| parent_directory(&row.path))
            .filter(|parent| !parent.is_empty()),
        size: row.size,
        modified_at: unix_seconds_to_iso(row.mtime),
        is_dir: row.is_dir,
        existing_file_type: row.file_type.clone(),
        existing_purpose: row.purpose.clone(),
        existing_lifecycle: row.lifecycle.clone(),
        existing_risk_level: row.risk_level.clone(),
    }
}

fn path_keys(path: &str) -> Vec<String> {
    let trimmed = trim_trailing_path_separators(path.trim());
    let normalized = normalize_path_text(trimmed);
    let normalized = trim_trailing_path_separators(&normalized).to_string();
    let mut keys = vec![normalized.clone()];
    if is_path_like(path) {
        let lower = normalized.to_lowercase();
        if lower != normalized {
            keys.push(lower);
        }
    }
    keys
}

fn is_path_like(value: &str) -> bool {
    value.contains('/')
        || value.contains('\\')
        || value.as_bytes().get(1) == Some(&b':')
        || value.starts_with("//")
        || value.starts_with("\\\\")
}

fn classification_outputs_from_value(
    value: serde_json::Value,
) -> Result<Vec<AIClassificationOutput>, String> {
    if value.is_array() {
        return classification_outputs_from_array(&value);
    }

    if let Some(classifications) = value.get("classifications") {
        return classification_outputs_from_array(classifications);
    }

    if let Some(result) = value.get("result") {
        if let Some(classifications) = result.get("classifications") {
            return classification_outputs_from_array(classifications);
        }
    }

    Err("missing classifications array".to_string())
}

fn classification_outputs_from_array(
    classifications: &serde_json::Value,
) -> Result<Vec<AIClassificationOutput>, String> {
    let Some(items) = classifications.as_array() else {
        return Err("classifications is not an array".to_string());
    };
    let mut outputs = Vec::new();
    let mut skipped_invalid_items = 0_usize;
    for item in items {
        match classification_output_from_item(item) {
            Ok(Some(output)) => outputs.push(output),
            Ok(None) => skipped_invalid_items += 1,
            Err(_) => skipped_invalid_items += 1,
        }
    }
    if outputs.is_empty() {
        return Err(
            "AI 返回了 JSON，但没有任何可应用的分类项。请减少 Batch Size 或重试。".to_string(),
        );
    }
    if skipped_invalid_items > 0 {
        for output in &mut outputs {
            output
                .item_parse_warnings
                .push(format!("skippedInvalidItems={skipped_invalid_items}"));
        }
    }
    Ok(outputs)
}

fn classification_output_from_item(
    item: &serde_json::Value,
) -> Result<Option<AIClassificationOutput>, String> {
    let Some(object) = item.as_object() else {
        return Err("classification item is not an object".to_string());
    };
    if !has_any_key(object, &["refId", "ref_id", "id"]) {
        return Ok(None);
    }

    let mut missing_optional_fields = Vec::new();
    for (field, keys) in [
        ("targetTemplate", &["targetTemplate", "target_template"][..]),
        ("suggestedName", &["suggestedName", "suggested_name"][..]),
        ("reason", &["reason"][..]),
        ("keywords", &["keywords"][..]),
        ("context", &["context"][..]),
        (
            "requiresConfirmation",
            &["requiresConfirmation", "requires_confirmation"][..],
        ),
        ("confidence", &["confidence"][..]),
    ] {
        if !has_any_key(object, keys) {
            missing_optional_fields.push(field.to_string());
        }
    }

    let mut fallback_fields = Vec::new();
    for (field, keys) in [
        ("fileType", &["fileType", "file_type"][..]),
        ("purpose", &["purpose"][..]),
        ("lifecycle", &["lifecycle"][..]),
        ("riskLevel", &["riskLevel", "risk_level"][..]),
        (
            "suggestedAction",
            &["suggestedAction", "suggested_action"][..],
        ),
    ] {
        if !has_any_key(object, keys) {
            fallback_fields.push(field.to_string());
        }
    }

    let mut output = serde_json::from_value::<AIClassificationOutput>(item.clone())
        .map_err(|error| format!("classification item schema mismatch: {error}"))?;
    output.missing_optional_fields = missing_optional_fields;
    output.fallback_applied = !fallback_fields.is_empty()
        || output
            .missing_optional_fields
            .iter()
            .any(|field| matches!(field.as_str(), "confidence" | "requiresConfirmation"));
    output.item_parse_warnings = fallback_fields
        .into_iter()
        .map(|field| format!("{field} missing; safe fallback applied"))
        .collect();
    if output.fallback_applied {
        output.requires_confirmation = true;
    }
    Ok(Some(output))
}

fn has_any_key(object: &serde_json::Map<String, serde_json::Value>, keys: &[&str]) -> bool {
    keys.iter().any(|key| object.contains_key(*key))
}

fn ai_classification_json_error(content: &str, detail: &str) -> String {
    let lower = content.to_ascii_lowercase();
    if lower.contains("<think>") {
        return "模型返回了 thinking 内容，导致 JSON 解析失败。请关闭 Thinking，或换用非思考模型。"
            .to_string();
    }
    if lower.contains("```") {
        return "模型返回了 Markdown 代码块，Fylura 已尝试提取 JSON，但结构仍不符合要求。"
            .to_string();
    }
    if detail.contains("没有任何可应用的分类项") {
        return detail.to_string();
    }
    if detail.contains("classification item schema mismatch") {
        return "AI 返回了 JSON，但部分分类项缺少字段，Fylura 已尝试使用安全默认值处理。严重无效的项目会被跳过。".to_string();
    }
    format!("模型返回的内容不是 Fylura 需要的 JSON 格式。已尝试清洗，但仍失败：{detail}")
}

fn default_file_type() -> String {
    "Other".to_string()
}

fn default_purpose() -> String {
    "Unknown".to_string()
}

fn default_lifecycle() -> String {
    "Inbox".to_string()
}

fn default_risk_level() -> String {
    "Unknown".to_string()
}

fn default_suggested_action() -> String {
    "Review".to_string()
}

fn default_confidence() -> f64 {
    0.5
}

fn default_requires_confirmation() -> bool {
    true
}

fn require_allowed(field: &str, value: &str, allowed: &[&str]) -> Result<String, String> {
    let trimmed = value.trim();
    allowed
        .iter()
        .find(|item| **item == trimmed)
        .map(|item| (*item).to_string())
        .ok_or_else(|| format!("AI classification {field} has unsupported value."))
}

fn sanitize_target_template(value: &str) -> Result<String, String> {
    let template = value.trim().replace('\\', "/");
    if template.is_empty() {
        return Ok(String::new());
    }
    if template.starts_with('/') || template.starts_with("//") {
        return Err("AI targetTemplate must be relative.".to_string());
    }
    if template.len() >= 2 && template.as_bytes().get(1) == Some(&b':') {
        return Err("AI targetTemplate must not contain a Windows drive prefix.".to_string());
    }
    if template.contains('\0') {
        return Err("AI targetTemplate must not contain NUL.".to_string());
    }
    if template
        .split('/')
        .any(|segment| segment == ".." || segment.trim().is_empty())
    {
        return Err("AI targetTemplate must not contain empty or parent segments.".to_string());
    }
    if template
        .chars()
        .any(|ch| matches!(ch, '*' | '?' | '<' | '>' | '|' | '"' | ':'))
    {
        return Err("AI targetTemplate contains unsafe characters.".to_string());
    }
    Ok(template)
}

fn sanitize_suggested_name(value: Option<&str>) -> String {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return String::new();
    };
    value
        .chars()
        .map(|ch| {
            if matches!(ch, '/' | '\\' | '\0' | '*' | '?' | '<' | '>' | '|' | '"') {
                '_'
            } else {
                ch
            }
        })
        .collect::<String>()
        .trim()
        .to_string()
}

fn split_filename_from_target_template(
    target_template: String,
    suggested_name: String,
    indexed_extension: &str,
) -> (String, String, Option<String>) {
    let Some((parent, file_name)) = crate::file_naming::split_filename_from_target_directory(
        &target_template,
        indexed_extension,
    ) else {
        let normalized = target_template.trim().replace('\\', "/");
        let last = normalized.rsplit('/').next().unwrap_or(normalized.as_str());
        let warning = filename_has_mismatched_extension(last, indexed_extension).then(|| {
            "AI targetTemplate appears to contain a different file extension; manual review is required."
                .to_string()
        });
        return (target_template, suggested_name, warning);
    };
    let safe_name = if suggested_name.trim().is_empty() {
        sanitize_suggested_name(Some(&file_name))
    } else {
        suggested_name
    };
    (parent.trim_matches('/').to_string(), safe_name, None)
}

fn append_ai_warning(reason: &str, warning: &str) -> String {
    let reason = reason.trim();
    if reason.is_empty() {
        warning.to_string()
    } else {
        format!("{reason} Warning: {warning}")
    }
}

fn string_error(error: impl std::fmt::Display) -> String {
    error.to_string()
}

const PURPOSES: &[&str] = &[
    "Project",
    "Teaching",
    "Study",
    "Work",
    "Personal",
    "Career",
    "Finance",
    "Identity",
    "Media",
    "Installer",
    "Temporary",
    "Archive",
    "Unknown",
];
const LIFECYCLES: &[&str] = &[
    "Inbox",
    "Active",
    "Reference",
    "Archive",
    "Disposable",
    "Duplicate",
    "Sensitive",
];
const RISK_LEVELS: &[&str] = &["Normal", "Sensitive", "System", "Unknown"];
const SUGGESTED_ACTIONS: &[&str] = &[
    "Keep",
    "Move",
    "MoveAndRename",
    "Archive",
    "Review",
    "DeleteCandidate",
];

#[cfg(test)]
mod tests;
