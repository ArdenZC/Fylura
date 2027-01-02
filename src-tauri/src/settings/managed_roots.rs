//! Physical grant evidence stays inside the existing settings row. It is
//! neither exposed to nor accepted from the renderer.
use super::{stored_scan_root_path, AppSettings, DbError, APP_SETTINGS_KEY};
use crate::path_identity::normalize_text_for_compare as key;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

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
    encode_with_home(settings, previous, dirs::home_dir().as_deref())
}

fn encode_with_home(
    settings: &AppSettings,
    previous: Option<&str>,
    home: Option<&Path>,
) -> Result<String, DbError> {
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
        let wanted = key(path);
        let mut previous_roots = roots(&old)
            .filter(|v| stored_scan_root_path(v, home).is_some_and(|p| key(&p) == wanted));
        // Legacy paths have no proof. Changing a label, id or unrelated
        // preference must never confer access to a replacement directory.
        let proof = match (previous_roots.next(), previous_roots.next()) {
            // Normalizing duplicate entries must not turn an ambiguous grant into a valid one.
            (_, Some(_)) => None,
            (Some(v), None) if v["enabled"] != false || entry["enabled"] != true => {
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
    root_is_verified_with_home(conn, path, require_setting, dirs::home_dir)
}

fn root_is_verified_with_home(
    conn: &Connection,
    path: &str,
    require_setting: bool,
    lookup_home: impl FnOnce() -> Option<PathBuf>,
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
    let home = roots(&settings)
        .any(Value::is_string)
        .then(lookup_home)
        .flatten();
    let mut found = false;
    for root in roots(&settings) {
        let Some(configured) = stored_scan_root_path(root, home.as_deref()) else {
            continue;
        };
        if key(&configured) != wanted {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::scan_roots_from_values;
    use std::fs;

    #[test]
    fn legacy_relative_root_requires_explicit_reenable_after_unrelated_save() {
        let home =
            crate::path_filter::managed_test_temp_dir().join(uuid::Uuid::new_v4().to_string());
        let desktop = home.join("Desktop");
        fs::create_dir_all(&desktop).unwrap();
        let path = desktop.to_str().unwrap();
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE app_settings(key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        let store = |raw: &str| {
            conn.execute(
                "INSERT OR REPLACE INTO app_settings(key,value) VALUES (?1,?2)",
                [APP_SETTINGS_KEY, raw],
            )
            .unwrap();
        };
        let verified = |require_setting| {
            root_is_verified_with_home(&conn, path, require_setting, || Some(home.clone())).unwrap()
        };
        let folders = vec![json!(" "), json!(" Desktop ")];
        let legacy = json!({"defaultScanFolders": folders}).to_string();
        store(&legacy);
        let mut settings = AppSettings {
            default_scan_folders: scan_roots_from_values(folders, Some(&home)),
            launch_at_login: true,
            ..AppSettings::default()
        };
        assert_eq!(settings.default_scan_folders.len(), 1);
        assert_eq!(key(&settings.default_scan_folders[0].path), key(path));
        assert!(
            !verified(false),
            "legacy configuration is not an ad-hoc request"
        );
        assert!(!verified(true));
        let saved = encode_with_home(&settings, Some(&legacy), Some(&home)).unwrap();
        store(&saved);
        assert!(!verified(false));
        assert!(!verified(true));

        settings.default_scan_folders[0].enabled = false;
        let disabled = encode_with_home(&settings, Some(&saved), Some(&home)).unwrap();
        store(&disabled);
        assert!(!verified(false));
        settings.default_scan_folders[0].enabled = true;
        let enabled = encode_with_home(&settings, Some(&disabled), Some(&home)).unwrap();
        store(&enabled);
        assert!(verified(true));

        // A legacy alias of a verified entry is ambiguous until explicitly re-enabled.
        let mut mixed: Value = serde_json::from_str(&enabled).unwrap();
        mixed["defaultScanFolders"]
            .as_array_mut()
            .unwrap()
            .push(json!("Desktop"));
        let mixed = mixed.to_string();
        store(&mixed);
        assert!(!verified(false));
        store(&encode_with_home(&settings, Some(&mixed), Some(&home)).unwrap());
        assert!(!verified(true));
        fs::remove_dir(&desktop).unwrap();
        fs::remove_dir(&home).unwrap();
    }
}
