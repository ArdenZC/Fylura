//! Physical grant evidence stays inside the existing settings row. It is
//! neither exposed to nor accepted from the renderer.
use super::{AppSettings, DbError, APP_SETTINGS_KEY};
use crate::path_identity::normalize_text_for_compare as key;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use std::path::Path;

fn identity(path: &str) -> Option<Value> {
    let path = Path::new(path);
    if !path.is_absolute() {
        return None;
    }
    let (meta, id) = crate::fs_safety::physical::capture_library_observation(path).ok()?;
    if !meta.is_dir() {
        return None;
    }
    Some(
        json!({"volume":id.platform_volume_id?, "object":id.platform_file_id?, "birth":id.created_ns?}),
    )
}

fn roots(settings: &Value) -> impl Iterator<Item = &Value> {
    settings["defaultScanFolders"]
        .as_array()
        .into_iter()
        .flatten()
}

pub(super) fn encode(settings: &AppSettings, previous: Option<&str>) -> Result<String, DbError> {
    let old: Value = previous
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or_default();
    let mut output = serde_json::to_value(settings)?;
    for entry in output["defaultScanFolders"]
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        let Some(path) = entry["path"].as_str() else {
            continue;
        };
        let prev = roots(&old).find(|v| {
            v.as_str()
                .or_else(|| v["path"].as_str())
                .is_some_and(|p| key(p) == key(path))
        });
        // Legacy paths have no proof. Changing a label, id or unrelated
        // preference must never confer access to a replacement directory.
        let proof = match prev {
            Some(v) if v["enabled"] != false || entry["enabled"] != true => {
                v.get("physicalRoot").cloned()
            }
            _ if entry["enabled"] == true => identity(path),
            _ => None,
        };
        if let Some(proof) = proof {
            entry["physicalRoot"] = proof;
        }
    }
    Ok(serde_json::to_string(&output)?)
}

// Ad-hoc scan requests have a separate, explicit admission path. A configured
// grant, including a legacy string entry, always requires positive evidence.
pub(crate) fn root_is_verified(
    conn: &Connection,
    path: &str,
    require_setting: bool,
) -> Result<bool, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM app_settings WHERE key=?1",
            [APP_SETTINGS_KEY],
            |row| row.get(0),
        )
        .optional()?;
    let settings: Value = raw
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or_default();
    let wanted = key(path);
    let mut found = false;
    for root in roots(&settings) {
        let Some(configured) = root.as_str().or_else(|| root["path"].as_str()) else {
            continue;
        };
        if key(configured) != wanted {
            continue;
        }
        if found
            || root["enabled"] != true
            || !identity(path).is_some_and(|id| root["physicalRoot"] == id)
        {
            return Ok(false);
        }
        found = true;
    }
    Ok(found || !require_setting)
}

pub(crate) fn check_managed_root(conn: &Connection, path: &str) -> Result<(), DbError> {
    if root_is_verified(conn, path, false)? {
        Ok(())
    } else {
        Err(DbError::Validation("managed_root_reverification_required: verify the folder, then disable and re-enable it in settings.".into()))
    }
}
