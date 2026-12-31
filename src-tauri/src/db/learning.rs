use super::*;
use rusqlite::params;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassificationCorrectionRequest {
    pub file_type: String,
    pub purpose: String,
    pub lifecycle: String,
    pub context: String,
    pub risk_level: String,
    pub suggested_action: String,
    pub target_template: String,
    pub suggested_name: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct ClassificationSnapshot {
    file_id: String,
    file_name: String,
    file_path: String,
    extension: String,
    source: String,
    file_type: String,
    purpose: String,
    lifecycle: String,
    context: String,
    risk_level: String,
    suggested_action: String,
    suggested_target_path: String,
    suggested_name: String,
    confidence: f64,
    reason: String,
    keywords: Vec<String>,
    matched_rules: Vec<String>,
}

pub(crate) fn has_user_classification(markers: &str) -> bool {
    serde_json::from_str::<Vec<String>>(markers)
        .map(|v| {
            v.iter()
                .any(|m| matches!(m.as_str(), "user_correction" | "user_confirmed"))
        })
        .unwrap_or(true)
}

impl Database {
    pub fn confirm_classification_for_file(&self, file_id: &str) -> Result<(), DbError> {
        let _catalog_guard = crate::db::catalog_execution_guard();
        let mut conn = self.conn()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let row = indexed_file_by_id(&tx, file_id)?;

        let source = classification_source(&row.matched_rules);
        let keywords = Vec::new();
        let snapshot = ClassificationSnapshot::from_row(&row, source, keywords);
        insert_classification_history(&tx, &snapshot, true)?;
        tx.execute(
            "UPDATE files SET matched_rules = ?2 WHERE id = ?1",
            params![
                file_id,
                append_matched_rule_marker(&row.matched_rules, "user_confirmed")?
            ],
        )?;
        crate::db::bump_library_query_revision_in_transaction(&tx)?;
        tx.commit()?;
        Ok(())
    }

    pub fn correct_classification_for_file(
        &self,
        file_id: &str,
        correction: ClassificationCorrectionRequest,
    ) -> Result<(), DbError> {
        let _catalog_guard = crate::db::catalog_execution_guard();
        let mut conn = self.conn()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let row = indexed_file_by_id(&tx, file_id)?;

        let correction = sanitize_correction(correction)?;
        let settings: Option<String> = rusqlite::OptionalExtension::optional(tx.query_row(
            "SELECT value FROM app_settings WHERE key=?1",
            [crate::settings::APP_SETTINGS_KEY],
            |r| r.get(0),
        ))?;
        let app_settings: crate::settings::AppSettings = settings
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default();
        let suggested_target_path = build_target_path(
            &row,
            &correction.file_type,
            (!correction.target_template.is_empty()).then_some(correction.target_template.as_str()),
            &app_settings.folder_naming_language,
            &OrganizeRootConfig::from(&app_settings),
        );
        let suggested_name = correction.suggested_name.clone().unwrap_or_default();
        let reason = correction
            .reason
            .clone()
            .unwrap_or_else(|| "User corrected classification.".to_string());
        let requires_confirmation = correction.risk_level == "Sensitive"
            || correction.suggested_action == "Review"
            || correction.suggested_action == "DeleteCandidate"
            || correction.confidence() < 0.65;
        let original = ClassificationSnapshot::from_row(
            &row,
            classification_source(&row.matched_rules),
            Vec::new(),
        );
        let keywords = Vec::new();
        let corrected = ClassificationSnapshot {
            file_id: row.id.clone(),
            file_name: row.name.clone(),
            file_path: row.path.clone(),
            extension: row.extension.clone(),
            source: "user_correction".to_string(),
            file_type: correction.file_type.clone(),
            purpose: correction.purpose.clone(),
            lifecycle: correction.lifecycle.clone(),
            context: correction.context.clone(),
            risk_level: correction.risk_level.clone(),
            suggested_action: correction.suggested_action.clone(),
            suggested_target_path: suggested_target_path.clone(),
            suggested_name: suggested_name.clone(),
            confidence: 1.0,
            reason: reason.clone(),
            keywords,
            matched_rules: vec!["user_correction".to_string()],
        };

        tx.execute(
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
                confidence = 1.0,
                classification_reason = ?10,
                classification_status = 'classified',
                matched_rules = ?11,
                requires_confirmation = ?12,
                last_classified_at = ?13,
                classified_rule_version = ?14,
                last_classified_mtime = ?15,
                last_classified_size = ?16
            WHERE id = ?1
            "#,
            params![
                row.id,
                correction.file_type,
                correction.purpose,
                correction.lifecycle,
                correction.context,
                correction.risk_level,
                correction.suggested_action,
                suggested_target_path,
                suggested_name,
                reason,
                serde_json::to_string(&corrected.matched_rules)?,
                bool_to_i64(requires_confirmation),
                current_unix_seconds(),
                "user_correction",
                row.mtime,
                row.size
            ],
        )?;
        insert_classification_feedback(&tx, &original, &corrected)?;
        insert_classification_history(&tx, &corrected, true)?;
        crate::db::bump_library_query_revision_in_transaction(&tx)?;
        tx.commit()?;
        Ok(())
    }
}

impl ClassificationSnapshot {
    fn from_row(row: &IndexedFileRow, source: String, keywords: Vec<String>) -> Self {
        Self {
            file_id: row.id.clone(),
            file_name: row.name.clone(),
            file_path: row.path.clone(),
            extension: row.extension.clone(),
            source,
            file_type: row.file_type.clone(),
            purpose: row.purpose.clone(),
            lifecycle: row.lifecycle.clone(),
            context: row.context.clone(),
            risk_level: row.risk_level.clone(),
            suggested_action: row.suggested_action.clone(),
            suggested_target_path: row.suggested_target_path.clone(),
            suggested_name: row.suggested_name.clone(),
            confidence: row.confidence,
            reason: row.classification_reason.clone(),
            keywords,
            matched_rules: serde_json::from_str::<Vec<String>>(&row.matched_rules)
                .unwrap_or_default(),
        }
    }
}

impl ClassificationCorrectionRequest {
    fn confidence(&self) -> f64 {
        1.0
    }
}

fn indexed_file_by_id(
    conn: &rusqlite::Connection,
    file_id: &str,
) -> Result<IndexedFileRow, DbError> {
    conn.query_row(
        r#"
        SELECT f.id, f.path, f.name, f.extension, f.size,
               f.mtime, f.ctime, f.is_dir, f.state_code,
               f.file_type, f.purpose, f.lifecycle, f.context,
               f.risk_level, f.suggested_action, f.suggested_target_path,
               f.suggested_name, f.confidence, f.classification_reason,
               f.classification_status, f.matched_rules, f.requires_confirmation,
               f.content_hash,
               EXISTS (SELECT 1 FROM active_duplicate_membership WHERE file_id = f.id) AS is_duplicate,
               f.is_stale, f.last_seen_at,
               f.last_classified_at, f.classified_rule_version,
               f.last_classified_mtime, f.last_classified_size
        FROM files AS f
        WHERE f.id = ?1 AND f.is_stale=0 AND f.is_dir=0
        "#,
        params![file_id],
        indexed_file_from_row,
    )
    .map_err(DbError::from)
}

fn insert_classification_history(
    conn: &rusqlite::Transaction<'_>,
    snapshot: &ClassificationSnapshot,
    user_confirmed: bool,
) -> Result<(), DbError> {
    conn.execute(
        r#"
        INSERT INTO classification_history (
            id, file_id, file_name, file_path, extension, source, file_type,
            purpose, lifecycle, context, risk_level, suggested_action,
            suggested_target_path, suggested_name, confidence, reason,
            keywords_json, user_confirmed, created_at
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
        "#,
        params![
            new_learning_id("classification-history", &snapshot.file_id),
            snapshot.file_id,
            snapshot.file_name,
            snapshot.file_path,
            snapshot.extension,
            snapshot.source,
            snapshot.file_type,
            snapshot.purpose,
            snapshot.lifecycle,
            snapshot.context,
            snapshot.risk_level,
            snapshot.suggested_action,
            snapshot.suggested_target_path,
            snapshot.suggested_name,
            snapshot.confidence,
            snapshot.reason,
            serde_json::to_string(&snapshot.keywords)?,
            bool_to_i64(user_confirmed),
            current_unix_seconds()
        ],
    )?;
    Ok(())
}

fn insert_classification_feedback(
    conn: &rusqlite::Transaction<'_>,
    original: &ClassificationSnapshot,
    corrected: &ClassificationSnapshot,
) -> Result<(), DbError> {
    conn.execute(
        r#"
        INSERT INTO classification_feedback (
            id, file_id, file_name, original_json, corrected_json, created_at
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6)
        "#,
        params![
            new_learning_id("classification-feedback", &original.file_id),
            original.file_id,
            original.file_name,
            serde_json::to_string(original)?,
            serde_json::to_string(corrected)?,
            current_unix_seconds()
        ],
    )?;
    Ok(())
}

fn sanitize_correction(
    mut correction: ClassificationCorrectionRequest,
) -> Result<ClassificationCorrectionRequest, DbError> {
    correction.file_type = require_allowed("fileType", &correction.file_type, FILE_TYPES)?;
    correction.purpose = require_allowed("purpose", &correction.purpose, PURPOSES)?;
    correction.lifecycle = require_allowed("lifecycle", &correction.lifecycle, LIFECYCLES)?;
    correction.risk_level = require_allowed("riskLevel", &correction.risk_level, RISK_LEVELS)?;
    correction.suggested_action = require_allowed(
        "suggestedAction",
        &correction.suggested_action,
        SUGGESTED_ACTIONS,
    )?;
    correction.context = correction.context.trim().chars().take(120).collect();
    correction.target_template = sanitize_target_template(&correction.target_template)?;
    correction.suggested_name = correction
        .suggested_name
        .as_deref()
        .map(sanitize_suggested_name)
        .filter(|value| !value.is_empty());
    correction.reason = correction
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.chars().take(500).collect());
    if correction.risk_level == "Sensitive" && correction.suggested_action != "Keep" {
        correction.suggested_action = "Review".to_string();
    }
    if correction.suggested_action == "DeleteCandidate" {
        correction.suggested_action = "Review".to_string();
    }
    Ok(correction)
}

fn require_allowed(field: &str, value: &str, allowed: &[&str]) -> Result<String, DbError> {
    let trimmed = value.trim();
    allowed
        .iter()
        .find(|item| **item == trimmed)
        .map(|item| (*item).to_string())
        .ok_or_else(|| DbError::Validation(format!("{field} has unsupported value.")))
}

fn sanitize_target_template(value: &str) -> Result<String, DbError> {
    let template = value.trim().replace('\\', "/");
    if template.is_empty() {
        return Ok(String::new());
    }
    if template.starts_with('/') || template.starts_with("//") {
        return Err(DbError::Validation(
            "targetTemplate must be a relative path template.".to_string(),
        ));
    }
    if template.len() >= 2 && template.as_bytes().get(1) == Some(&b':') {
        return Err(DbError::Validation(
            "targetTemplate must not contain a Windows drive prefix.".to_string(),
        ));
    }
    if template.contains('\0') {
        return Err(DbError::Validation(
            "targetTemplate must not contain NUL.".to_string(),
        ));
    }
    if template
        .split('/')
        .any(|segment| segment == ".." || segment.trim().is_empty())
    {
        return Err(DbError::Validation(
            "targetTemplate must not contain empty or parent segments.".to_string(),
        ));
    }
    if template
        .chars()
        .any(|ch| matches!(ch, '*' | '?' | '<' | '>' | '|' | '"' | ':'))
    {
        return Err(DbError::Validation(
            "targetTemplate contains unsafe characters.".to_string(),
        ));
    }
    Ok(template)
}

fn sanitize_suggested_name(value: &str) -> String {
    value
        .trim()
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
        .trim_matches('.')
        .to_string()
}

fn classification_source(matched_rules_json: &str) -> String {
    let rules = serde_json::from_str::<Vec<String>>(matched_rules_json).unwrap_or_default();
    if rules.iter().any(|rule| rule == "user_correction") {
        "user_correction".to_string()
    } else if rules.iter().any(|rule| rule == "user_confirmed") {
        "user_confirmed".to_string()
    } else if rules.iter().any(|rule| rule.starts_with("ai:")) {
        "ai".to_string()
    } else if rules
        .iter()
        .any(|rule| rule.starts_with("learned:") || rule.starts_with("learned"))
    {
        "learned".to_string()
    } else if rules.iter().any(|rule| rule.contains("system")) {
        "system".to_string()
    } else {
        "user".to_string()
    }
}

fn append_matched_rule_marker(
    matched_rules_json: &str,
    marker: &str,
) -> Result<String, serde_json::Error> {
    let mut rules = serde_json::from_str::<Vec<String>>(matched_rules_json).unwrap_or_default();
    if !rules.iter().any(|rule| rule == marker) {
        rules.push(marker.to_string());
    }
    serde_json::to_string(&rules)
}

fn new_learning_id(prefix: &str, _file_id: &str) -> String {
    crate::ids::new_job_id(prefix)
}

const FILE_TYPES: &[&str] = &[
    "Document",
    "Image",
    "Video",
    "Audio",
    "Code",
    "ArchivePackage",
    "Installer",
    "Spreadsheet",
    "Presentation",
    "Other",
];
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
    "Rename",
    "Move",
    "MoveAndRename",
    "Archive",
    "Review",
    "DeleteCandidate",
];
#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use std::{
        path::{Path, PathBuf},
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn confirm_preserves_history_without_creating_a_rule() {
        let db = test_db();
        insert_learning_file(&db, "file-1", "/tmp/Scala/Scala试卷.pdf");
        db.confirm_classification_for_file("file-1")
            .expect("confirm classification");
        let conn = Connection::open(db.path()).expect("open db");

        assert_eq!(row_count(&conn, "classification_history"), 1);
        let confirmed: i64 = conn
            .query_row(
                "SELECT user_confirmed FROM classification_history",
                [],
                |row| row.get(0),
            )
            .expect("confirmed");
        let matched_rules: String = conn
            .query_row(
                "SELECT matched_rules FROM files WHERE id = 'file-1'",
                [],
                |row| row.get(0),
            )
            .expect("matched rules");
        assert_eq!(confirmed, 1);
        assert_eq!(row_count(&conn, "rules"), 0);
        assert!(matched_rules.contains("user_confirmed"));
    }

    #[test]
    fn correction_writes_feedback_history_and_updates_file() {
        let db = test_db();
        insert_learning_file(&db, "file-1", "/tmp/Scala/Scala试卷.pdf");
        db.correct_classification_for_file("file-1", valid_correction())
            .expect("correct classification");
        let conn = Connection::open(db.path()).expect("open db");

        assert_eq!(row_count(&conn, "classification_feedback"), 1);
        assert_eq!(row_count(&conn, "classification_history"), 1);
        let row: (String, String, String) = conn
            .query_row(
                "SELECT purpose, lifecycle, matched_rules FROM files WHERE id = 'file-1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("file row");
        assert_eq!(row.0, "Teaching");
        assert_eq!(row.1, "Active");
        assert!(row.2.contains("user_correction"));
    }

    #[test]
    fn learned_rule_does_not_override_system_sensitive_rule() {
        let db = test_db();
        insert_learning_file(&db, "file-1", "/tmp/Scala/Scala讲义.pdf");
        db.correct_classification_for_file("file-1", valid_correction())
            .expect("learn normal rule");
        assert!(db.load_enabled_persisted_rules().unwrap().is_empty());

        insert_learning_file(&db, "file-2", "/tmp/Scala/passport Scala.pdf");
        db.execute_rules_for_paths(&["/tmp/Scala/passport Scala.pdf".to_string()], Vec::new())
            .expect("execute rules");
        let conn = Connection::open(db.path()).expect("open db");
        let risk: String = conn
            .query_row(
                "SELECT risk_level FROM files WHERE id = 'file-2'",
                [],
                |row| row.get(0),
            )
            .expect("risk");
        assert_eq!(risk, "Sensitive");
    }

    #[test]
    fn correction_never_promotes_or_reenables_historical_learned_rows() {
        let db = test_db();
        let conn = Connection::open(db.path()).unwrap();
        conn.execute_batch(
            "INSERT INTO rules(id,name,source,enabled,groups_json) VALUES
          ('unsafe','old','learned',1,'invalid'), ('off','off','learned',0,'invalid');",
        )
        .unwrap();
        insert_learning_file(&db, "one", "/Users/test/Desktop/a.pdf");
        db.correct_classification_for_file("one", valid_correction())
            .unwrap();
        assert!(db.load_enabled_persisted_rules().unwrap().is_empty());
        assert_eq!(row_count(&conn, "rules"), 2);
        assert_eq!(
            conn.query_row("SELECT enabled FROM rules WHERE id='off'", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(row_count(&conn, "classification_feedback"), 1);
        for i in 0..16 {
            let path = format!("/Users/test/Desktop/unrelated-{i}.pdf");
            db.insert_file(InsertFileRequest {
                id: format!("other{i}"),
                name: format!("unrelated-{i}.pdf"),
                path: path.clone(),
                extension: "pdf".into(),
                size: 1,
                mtime: 1,
                ctime: 1,
                is_dir: false,
                state_code: 0,
            })
            .unwrap();
            db.execute_rules_for_paths(&[path], Vec::new()).unwrap();
        }
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM files WHERE id!='one' AND (purpose='Teaching' OR matched_rules LIKE '%learned%')",[],|r| r.get::<_,i64>(0)).unwrap(),0);
    }

    #[test]
    fn invalid_correction_enum_is_rejected() {
        let mut correction = valid_correction();
        correction.file_type = "BadType".to_string();
        assert!(sanitize_correction(correction).is_err());
    }

    #[test]
    fn absolute_target_template_is_rejected() {
        let mut correction = valid_correction();
        correction.target_template = "C:/Users/Zen/Documents".to_string();
        assert!(sanitize_correction(correction).is_err());
    }

    #[test]
    fn parent_target_template_is_rejected() {
        let mut correction = valid_correction();
        correction.target_template = "Teaching/../Secrets".to_string();
        assert!(sanitize_correction(correction).is_err());
    }

    fn valid_correction() -> ClassificationCorrectionRequest {
        ClassificationCorrectionRequest {
            file_type: "Document".to_string(),
            purpose: "Teaching".to_string(),
            lifecycle: "Active".to_string(),
            context: "Scala".to_string(),
            risk_level: "Normal".to_string(),
            suggested_action: "Move".to_string(),
            target_template: "Teaching/Scala".to_string(),
            suggested_name: None,
            reason: Some("User correction.".to_string()),
        }
    }

    fn test_db() -> Database {
        Database::open(test_db_path()).expect("open test database")
    }

    fn insert_learning_file(db: &Database, id: &str, path: &str) {
        let name = Path::new(path)
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or(path)
            .to_string();
        let extension = Path::new(path)
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_string();
        db.insert_file(InsertFileRequest {
            id: id.to_string(),
            path: path.to_string(),
            name,
            extension,
            size: 2048,
            mtime: 1_700_000_000,
            ctime: 1_700_000_000,
            is_dir: false,
            state_code: 0,
        })
        .expect("insert file");
    }

    fn test_db_path() -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        std::env::temp_dir().join(format!("zen-canvas-learning-test-{nonce}.sqlite3"))
    }

    fn row_count(conn: &rusqlite::Connection, table: &str) -> i64 {
        conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .expect("count table")
    }
}
