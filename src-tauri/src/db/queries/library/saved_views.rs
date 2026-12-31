use super::*;
use crate::global_index::{validate_saved_search, SearchFilters};

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(untagged, deny_unknown_fields)]
pub enum SavedQuery {
    Global {
        #[serde(rename = "globalSearch")]
        global_search: Box<SavedSearch>,
    },
    Library(Box<FileQuerySpecV2>),
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SavedSearch {
    pub text: String,
    pub filters: SearchFilters,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_within_days: Option<u8>,
}

// A V2 reader ignores extra scope fields. On downgrade it sees an unavailable
// session, never an all-roots query. No scan session is created or authorized.
const GLOBAL_SCOPE: &str = "fylura:global-search:v1";

impl SavedQuery {
    fn canonical(self) -> Result<(Self, String, String), DbError> {
        match self {
            Self::Library(query) => {
                let (spec, json, fingerprint) = canonicalize_file_query_spec(*query)?;
                Ok((Self::Library(Box::new(spec)), json, fingerprint))
            }
            Self::Global { mut global_search } => {
                global_search.text = global_search.text.trim().to_owned();
                let filters = &global_search.filters;
                let mut criteria = filters.clone();
                criteria.mode = None;
                let days = global_search.modified_within_days;
                if (days.is_none()
                    && global_search.text.is_empty()
                    && criteria == SearchFilters::default())
                    || !matches!(days, None | Some(7 | 30))
                    || (days.is_some()
                        && (filters.modified_from.is_some() || filters.modified_to.is_some()))
                    || !matches!(
                        filters.mode.as_deref(),
                        None | Some(
                            "literal"
                                | "terms"
                                | "regex"
                                | "wildcard"
                                | "boolean"
                                | "pinyin"
                                | "initials"
                        )
                    )
                {
                    return Err(DbError::Validation("global_search_filter_invalid".into()));
                }
                validate_saved_search(&global_search.text, filters).map_err(DbError::Validation)?;
                let json = serde_json::json!({
                    "scope": {"kind":"current_scan", "scanSessionId":GLOBAL_SCOPE, "globalSearch":global_search}
                }).to_string();
                let fingerprint = blake3::hash(json.as_bytes()).to_hex().to_string();
                Ok((Self::Global { global_search }, json, fingerprint))
            }
        }
    }

    fn is_global(&self) -> bool {
        matches!(self, Self::Global { .. })
    }
}

impl Database {
    pub fn list_library_saved_views(&self) -> Result<Vec<LibrarySavedViewDto>, DbError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, display_name, query_spec_json, position, created_at, updated_at, revision FROM library_saved_views ORDER BY position, updated_at DESC, id",
        )?;
        let mut rows = stmt.query([])?;
        let mut views = Vec::new();
        while let Some(row) = rows.next()? {
            if let Some(view) = saved_view_from_row(&conn, row)? {
                views.push(view);
            } else {
                // Never log paths, the query, or the user's title. Keep the row
                // untouched for a compatible reader, with no fallback scope.
                eprintln!("Saved view unavailable: unsupported query specification");
            }
        }
        Ok(views)
    }

    pub fn create_library_saved_view(
        &self,
        request: CreateLibrarySavedViewRequest,
    ) -> Result<LibrarySavedViewDto, DbError> {
        let display_name = validate_saved_view_name(&request.display_name)?;
        let (spec, json, fingerprint) = request.query.canonical()?;
        let normalized_name = normalize_tag_name(&display_name);
        let now = current_unix_seconds();
        let id = format!("library-view-{}", uuid::Uuid::new_v4());
        let position = request.position.unwrap_or(0).max(0);
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO library_saved_views(id, display_name, normalized_name, query_spec_version, query_spec_json, position, created_at, updated_at) VALUES (?1, ?2, ?3, 2, ?4, ?5, ?6, ?6)",
            params![id, display_name, normalized_name, json, position, now],
        ).map_err(map_saved_view_write_error)?;
        tx.commit()?;
        Ok(LibrarySavedViewDto {
            id,
            display_name,
            query: spec,
            query_fingerprint: fingerprint,
            position,
            created_at: now,
            updated_at: now,
            revision: 1,
            invalid_references: Vec::new(),
        })
    }

    pub fn update_library_saved_view(
        &self,
        request: UpdateLibrarySavedViewRequest,
    ) -> Result<LibrarySavedViewDto, DbError> {
        let id = validate_file_id(&request.id)?;
        let display_name = validate_saved_view_name(&request.display_name)?;
        let (spec, json, fingerprint) = request.query.canonical()?;
        let normalized_name = normalize_tag_name(&display_name);
        let now = current_unix_seconds();
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let current: Option<(String, i64)> = tx.query_row(
            "SELECT query_spec_json, created_at FROM library_saved_views WHERE id = ?1 AND revision = ?2",
            params![id, request.expected_revision],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional()?;
        let (existing, created_at) = current
            .ok_or_else(|| DbError::Validation("library_saved_view_stale_or_missing".into()))?;
        let stored: serde_json::Value = serde_json::from_str(&existing)?;
        if stored.pointer("/scope/globalSearch").is_some() != spec.is_global() {
            return Err(DbError::Validation(
                "library_saved_view_kind_mismatch".into(),
            ));
        }
        let updated = tx.execute(
            "UPDATE library_saved_views SET display_name = ?1, normalized_name = ?2, query_spec_version = 2, query_spec_json = ?3, position = ?4, updated_at = ?5, revision = revision + 1 WHERE id = ?6 AND revision = ?7",
            params![display_name, normalized_name, json, request.position.max(0), now, id, request.expected_revision],
        ).map_err(map_saved_view_write_error)?;
        if updated != 1 {
            return Err(DbError::Validation(
                "library_saved_view_stale_or_missing".to_string(),
            ));
        }
        tx.commit()?;
        Ok(LibrarySavedViewDto {
            id,
            display_name,
            query: spec,
            query_fingerprint: fingerprint,
            position: request.position.max(0),
            created_at,
            updated_at: now,
            revision: request.expected_revision + 1,
            invalid_references: Vec::new(),
        })
    }

    pub fn delete_library_saved_view(
        &self,
        request: DeleteLibrarySavedViewRequest,
    ) -> Result<bool, DbError> {
        let id = validate_file_id(&request.id)?;
        let conn = self.conn()?;
        let changed = conn.execute(
            "DELETE FROM library_saved_views WHERE id = ?1 AND revision = ?2",
            params![id, request.expected_revision],
        )?;
        if changed != 1 {
            return Err(DbError::Validation(
                "library_saved_view_stale_or_missing".to_string(),
            ));
        }
        Ok(true)
    }
}

fn saved_view_from_row(
    conn: &Connection,
    row: &Row<'_>,
) -> Result<Option<LibrarySavedViewDto>, DbError> {
    let id: String = row.get(0)?;
    let display_name: String = row.get(1)?;
    let json: String = row.get(2)?;
    // Inspect the stored discriminator, not the row id. A downgraded writer
    // may have replaced the entire query with an ordinary Library V2 view.
    let Ok(mut stored) = serde_json::from_str::<serde_json::Value>(&json) else {
        return Ok(None);
    };
    let (spec, fingerprint, invalid_references) = if stored.pointer("/scope/globalSearch").is_some()
    {
        let scope = &mut stored["scope"];
        if scope["kind"] != "current_scan" || scope["scanSessionId"] != GLOBAL_SCOPE {
            return Ok(None);
        }
        let Ok(global_search) = serde_json::from_value(scope["globalSearch"].take()) else {
            return Ok(None);
        };
        (
            SavedQuery::Global { global_search },
            blake3::hash(json.as_bytes()).to_hex().to_string(),
            vec![],
        )
    } else {
        let Ok(query) = serde_json::from_value(stored) else {
            return Ok(None);
        };
        let (spec, _, fingerprint) = match canonicalize_file_query_spec(query) {
            Ok(value) => value,
            Err(DbError::Validation(_) | DbError::Json(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let invalid = saved_view_invalid_references(conn, &spec)?;
        (SavedQuery::Library(Box::new(spec)), fingerprint, invalid)
    };
    Ok(Some(LibrarySavedViewDto {
        id,
        display_name,
        query: spec,
        query_fingerprint: fingerprint,
        position: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
        revision: row.get(6)?,
        invalid_references,
    }))
}

fn saved_view_invalid_references(
    conn: &Connection,
    spec: &FileQuerySpecV2,
) -> Result<Vec<String>, DbError> {
    let mut invalid = Vec::new();
    match &spec.scope {
        FileLibraryScopeV2::Roots { scan_root_ids } => {
            for id in scan_root_ids {
                let available: Option<i64> = conn
                    .query_row(
                        "SELECT 1 FROM scan_roots
                     WHERE source_kind = 'file_library' AND id = ?1
                       AND enabled = 1 AND health_status = 'healthy'
                       AND needs_reconciliation = 0
                       AND watcher_rule_recovery_required = 0
                       AND watcher_revision = watcher_applied_revision",
                        params![id],
                        |row| row.get(0),
                    )
                    .optional()?;
                if available.is_none() {
                    invalid.push(format!("root:{id}"));
                }
            }
        }
        FileLibraryScopeV2::CurrentScan { scan_session_id } => {
            let exists: Option<i64> = conn
                .query_row(
                    "SELECT 1 FROM scan_sessions WHERE id = ?1",
                    params![scan_session_id],
                    |row| row.get(0),
                )
                .optional()?;
            if exists.is_none() {
                invalid.push(format!("session:{scan_session_id}"));
            }
        }
        FileLibraryScopeV2::AllEnabledRoots => {}
    }
    for id in spec
        .filters
        .tags_all_of
        .iter()
        .chain(spec.filters.tags_any_of.iter())
        .chain(spec.filters.tags_none_of.iter())
    {
        if !tag_exists(conn, id)? {
            invalid.push(format!("tag:{id}"));
        }
    }
    invalid.sort();
    invalid.dedup();
    Ok(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_saved_views_do_not_mask_valid_rows_or_mutate_the_original_data() {
        let path = std::env::temp_dir().join(format!("view-mix-{}.sqlite3", uuid::Uuid::new_v4()));
        let db = Database::open(&path).unwrap();
        let query: SavedQuery = serde_json::from_value(serde_json::json!({
            "globalSearch":{"text":"report*", "filters":{"mode":"wildcard"}}
        }))
        .unwrap();
        let view = db
            .create_library_saved_view(CreateLibrarySavedViewRequest {
                display_name: "Reports".into(),
                query,
                position: Some(1),
            })
            .unwrap();
        let bad = r#"{"scope":{"kind":"unsupported"}} "#;
        db.conn().unwrap().execute(
            "INSERT INTO library_saved_views(id,display_name,normalized_name,query_spec_version,query_spec_json,position,created_at,updated_at) VALUES ('future','Future','future',2,?1,0,1,1)",[bad]
        ).unwrap();
        let rows = db.list_library_saved_views().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, view.id);
        let stored: String = db
            .conn()
            .unwrap()
            .query_row(
                "SELECT query_spec_json FROM library_saved_views WHERE id='future'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stored, bad);
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn global_definition_round_trips_and_v2_rollback_sees_only_missing_session() {
        let path = std::env::temp_dir().join(format!("smart-{}.sqlite3", uuid::Uuid::new_v4()));
        let db = Database::open(&path).unwrap();
        let query: SavedQuery = serde_json::from_value(serde_json::json!({
            "globalSearch":{"text":"report*", "filters":{
                "mode":"wildcard", "sourceId":"source-a", "minSize":1024,
                "extension":"pdf", "path":"Documents", "modifiedFrom":1720000000
            }}
        }))
        .unwrap();
        let view = db
            .create_library_saved_view(CreateLibrarySavedViewRequest {
                display_name: "Reports".into(),
                query: query.clone(),
                position: Some(0),
            })
            .unwrap();
        drop(db);
        let db = Database::open(&path).unwrap();
        let saved = db.list_library_saved_views().unwrap().pop().unwrap();
        assert_eq!(saved.query, query);
        assert_eq!(saved.query_fingerprint, view.query_fingerprint);
        let conn = db.conn().unwrap();
        let json: String = conn
            .query_row(
                "SELECT query_spec_json FROM library_saved_views WHERE id=?1",
                params![view.id],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!json.contains("modifiedWithinDays"));
        let legacy: FileQuerySpecV2 = serde_json::from_str(&json).unwrap();
        let (legacy, _, _) = canonicalize_file_query_spec(legacy).unwrap();
        assert_eq!(
            saved_view_invalid_references(&conn, &legacy).unwrap(),
            vec![format!("session:{GLOBAL_SCOPE}")]
        );
        drop(conn);
        assert!(db
            .update_library_saved_view(UpdateLibrarySavedViewRequest {
                id: view.id.clone(),
                display_name: "Reports".into(),
                query: SavedQuery::Library(Box::new(legacy)),
                position: 0,
                expected_revision: 1
            })
            .is_err());
        assert!(db
            .delete_library_saved_view(DeleteLibrarySavedViewRequest {
                id: view.id,
                expected_revision: 1
            })
            .unwrap());
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn rolling_definitions_store_days_without_a_resolved_timestamp() {
        for days in [7, 30] {
            let query: SavedQuery = serde_json::from_value(serde_json::json!({
                "globalSearch":{"text":"","filters":{},"modifiedWithinDays":days}
            }))
            .unwrap();
            let (_, json, _) = query.canonical().unwrap();
            let stored: serde_json::Value = serde_json::from_str(&json).unwrap();
            let definition = &stored["scope"]["globalSearch"];
            assert_eq!(definition["modifiedWithinDays"], days);
            assert!(definition["filters"]["modifiedFrom"].is_null());
            assert!(definition["filters"]["modifiedTo"].is_null());
        }
    }

    #[test]
    fn rejects_result_state_and_malformed_definitions() {
        for key in ["cursor", "results", "offset", "requestId"] {
            let mut value = serde_json::json!({"globalSearch":{"text":"report","filters":{}}});
            value["globalSearch"][key] = serde_json::json!(1);
            assert!(serde_json::from_value::<SavedQuery>(value).is_err());
        }
        for value in [
            serde_json::json!({"globalSearch":{"text":"x","modifiedWithinDays":8,"filters":{}}}),
            serde_json::json!({"globalSearch":{"text":"x","modifiedWithinDays":7,"filters":{"modifiedTo":123}}}),
            serde_json::json!({"globalSearch":{"text":"(","filters":{"mode":"regex"}}}),
            serde_json::json!({"globalSearch":{"text":" ","filters":{"mode":"terms"}}}),
            serde_json::json!({"globalSearch":{"text":"x","filters":{"sourceId":""}}}),
        ] {
            let query: SavedQuery = serde_json::from_value(value).unwrap();
            assert!(query.canonical().is_err());
        }
    }
}
