//! Explicit, current-user-only application-data cleanup used by native
//! uninstall helpers. Safe Trash contains user files and is always retained.

#[cfg(any(test, not(windows)))]
use std::fs;
use std::path::Path;

#[cfg(any(
    test,
    all(
        any(target_os = "windows", target_os = "macos"),
        not(feature = "native-qa")
    )
))]
use std::path::PathBuf;

#[cfg(not(windows))]
use crate::app_data::redirected;
#[cfg(any(test, target_os = "macos", all(windows, not(feature = "native-qa"))))]
use crate::app_data::APP_IDENTIFIER;
use crate::app_data::DATABASE_NAME;
#[cfg(target_os = "macos")]
mod macos_cleanup;
#[cfg(target_os = "macos")]
use macos_cleanup::Plan;
#[cfg(windows)]
mod windows_cleanup;
#[cfg(windows)]
mod windows_owner;
#[cfg(windows)]
pub use windows_owner::verify_interactive_owner;

const SAFE_TRASH_NAMES: &[&str] = &["safe-trash", ".fylura-trash", ".zen-canvas-trash"];

#[derive(Debug, Clone, PartialEq, Eq)]
struct CleanupResult {
    preserved_safe_trash_roots: usize,
}

fn safe_trash_name(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy();
    SAFE_TRASH_NAMES
        .iter()
        .any(|candidate| name.eq_ignore_ascii_case(candidate))
}

fn database_entry_name(name: &std::ffi::OsStr) -> bool {
    ["", "-wal", "-shm", "-journal"].iter().any(|suffix| {
        name.eq_ignore_ascii_case(std::ffi::OsStr::new(&format!("{DATABASE_NAME}{suffix}")))
    })
}

#[cfg(all(target_os = "macos", test))]
fn clean_owned_root(root: &Path) -> Result<CleanupResult, String> {
    Plan::prepare(root, true)?.finish()
}

#[cfg(target_os = "macos")]
fn clean_application_data_roots(
    data_root: &Path,
    cache_root: &Path,
    credentials: &impl crate::ai::settings::CredentialStore,
) -> Result<(CleanupResult, CleanupResult), String> {
    let data = Plan::prepare_data_root(data_root)?;
    let cache = Plan::prepare(cache_root, true)?;
    crate::ai::settings::cleanup_profile_ids(credentials)?;
    data.verify()?;
    let cache_result = cache
        .finish()
        .map_err(|e| format!("cache cleanup incomplete, data and credentials preserved: {e}"))?;
    data.verify()
        .map_err(|e| format!("cache cleaned, data and credentials preserved: {e}"))?;
    crate::ai::settings::clear_current_ai_credentials(credentials)
        .map_err(|e|format!("cache cleaned, credentials incomplete, database preserved. Retry explicit cleanup: {e}"))?;
    let data_result=data.finish().map_err(|e|format!("credentials and cache cleaned, data cleanup incomplete. Inspect the remaining app data before retrying: {e}"))?;
    Ok((data_result, cache_result))
}

#[cfg(all(windows, test))]
fn clean_owned_root(root: &Path) -> Result<CleanupResult, String> {
    windows_cleanup::Cleanup::prepare(root, true)?.finish()
}

#[cfg(not(any(windows, target_os = "macos")))]
fn clean_owned_root(root: &Path) -> Result<CleanupResult, String> {
    let metadata = match fs::symlink_metadata(root) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(CleanupResult {
                preserved_safe_trash_roots: 0,
            });
        }
        Err(_) => return Err("could not inspect a Fylura data directory".to_string()),
    };
    if !metadata.is_dir() || redirected(&metadata) {
        return Err(
            "a Fylura data directory is not a real directory; it was preserved".to_string(),
        );
    }

    let mut preserved = 0;
    clean_directory_contents(root, &mut preserved, false)?;
    if preserved == 0 {
        fs::remove_dir(root).map_err(|_| "could not remove a Fylura data directory".to_string())?;
    }
    verify_only_safe_trash_remains(root)?;
    Ok(CleanupResult {
        preserved_safe_trash_roots: preserved,
    })
}

#[cfg(not(any(windows, target_os = "macos")))]
fn validate_owned_root(root: &Path) -> Result<(), String> {
    match fs::symlink_metadata(root) {
        Ok(metadata) if metadata.is_dir() && !redirected(&metadata) => Ok(()),
        Ok(_) => {
            Err("a Fylura data directory is not a real directory; it was preserved".to_string())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("could not inspect a Fylura data directory".to_string()),
    }
}

// Never start keyring removal if a known SQLite file is locked, read-only,
// redirected, or inaccessible. Probe without modifying the files or reading
// their contents, including when the current database is corrupt.
#[cfg(not(any(windows, target_os = "macos")))]
fn reserve_database_cleanup(data_root: &Path) -> Result<(), String> {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let path = data_root.join(format!("{DATABASE_NAME}{suffix}"));
        let metadata = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err("could not inspect the Fylura database".into()),
        };
        if !metadata.is_file() || redirected(&metadata) || metadata.permissions().readonly() {
            return Err(
                "Fylura database is not a writable regular file; cleanup was stopped".into(),
            );
        }
    }
    Ok(())
}

#[cfg(windows)]
fn clean_application_data_roots(
    data_root: &Path,
    cache_root: &Path,
    credentials: &impl crate::ai::settings::CredentialStore,
) -> Result<(CleanupResult, CleanupResult), String> {
    let mut data = windows_cleanup::Cleanup::prepare(data_root, true)?;
    let cache = windows_cleanup::Cleanup::prepare(cache_root, false)?;
    crate::ai::settings::cleanup_profile_ids(credentials)?;
    data.revalidate()?;
    let cache_result = cache.finish()?;
    data.remove_non_database()?;
    crate::ai::settings::clear_current_ai_credentials(credentials)?;
    Ok((data.finish()?, cache_result))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn clean_application_data_roots(
    data_root: &Path,
    cache_root: &Path,
    credentials: &impl crate::ai::settings::CredentialStore,
) -> Result<(CleanupResult, CleanupResult), String> {
    validate_owned_root(data_root)?;
    validate_owned_root(cache_root)?;
    reserve_database_cleanup(data_root)?;
    // Reject an unreadable or ambiguous credential inventory before deleting
    // any profile data. Enumerate again at removal rather than trusting it.
    crate::ai::settings::cleanup_profile_ids(credentials)?;
    // Keep SQLite until credential cleanup succeeds.
    let cache_result = clean_owned_root(cache_root)?;
    if data_root
        .try_exists()
        .map_err(|_| "cannot inspect Fylura data")?
    {
        clean_directory_contents(data_root, &mut 0, true)?;
    }
    crate::ai::settings::clear_current_ai_credentials(credentials)?;
    let data_result = clean_owned_root(data_root)?;
    Ok((data_result, cache_result))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn clean_directory_contents(
    directory: &Path,
    preserved: &mut usize,
    keep_db: bool,
) -> Result<(), String> {
    let entries = fs::read_dir(directory)
        .map_err(|_| "could not inspect a Fylura data directory".to_string())?;
    for entry in entries {
        let entry = entry.map_err(|_| "could not inspect a Fylura data item".to_string())?;
        let path = entry.path();
        let name = entry.file_name();
        if keep_db && database_entry_name(&name) {
            continue;
        }
        if safe_trash_name(&name) {
            *preserved += 1;
            continue;
        }
        let metadata = fs::symlink_metadata(&path)
            .map_err(|_| "could not inspect a Fylura data item".to_string())?;
        if metadata.is_dir() && !redirected(&metadata) {
            clean_directory_contents(&path, preserved, false)?;
            match fs::remove_dir(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::DirectoryNotEmpty => {}
                Err(_) => return Err("could not remove a Fylura data item".to_string()),
            }
        } else {
            fs::remove_file(&path)
                .map_err(|_| "could not remove a Fylura data item".to_string())?;
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn verify_only_safe_trash_remains(root: &Path) -> Result<(), String> {
    let metadata = match fs::symlink_metadata(root) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err("could not verify Fylura data cleanup".to_string()),
    };
    if !metadata.is_dir() || redirected(&metadata) {
        return Err("could not verify Fylura data cleanup".to_string());
    }
    let entries =
        fs::read_dir(root).map_err(|_| "could not verify Fylura data cleanup".to_string())?;
    for entry in entries {
        let entry = entry.map_err(|_| "could not verify Fylura data cleanup".to_string())?;
        let path = entry.path();
        let name = entry.file_name();
        if safe_trash_name(&name) {
            continue;
        }
        let metadata = fs::symlink_metadata(&path)
            .map_err(|_| "could not verify Fylura data cleanup".to_string())?;
        if metadata.is_dir() && !redirected(&metadata) {
            verify_only_safe_trash_remains(&path)?;
        } else {
            return Err("Fylura data cleanup left an unexpected item".to_string());
        }
    }
    Ok(())
}

#[cfg(all(
    any(target_os = "windows", target_os = "macos"),
    not(feature = "native-qa")
))]
fn application_data_roots() -> Result<(PathBuf, PathBuf), String> {
    let data_root = dirs::data_dir()
        .filter(|path| path.is_absolute())
        .ok_or_else(|| "Fylura user data directory is unavailable".to_string())?;
    let cache_root = dirs::cache_dir()
        .filter(|path| path.is_absolute())
        .ok_or_else(|| "Fylura cache directory is unavailable".to_string())?;
    Ok((
        data_root.join(APP_IDENTIFIER),
        cache_root.join(APP_IDENTIFIER),
    ))
}

#[cfg(all(
    any(target_os = "windows", target_os = "macos"),
    not(feature = "native-qa")
))]
pub fn clean_current_user_data() -> Result<String, String> {
    use crate::ai::settings::SystemCredentialStore;

    #[cfg(windows)]
    verify_interactive_owner()?;
    cleanup_checkpoint("locate-app-data");
    let (data_root, cache_root) = application_data_roots()?;
    #[cfg(target_os = "macos")]
    let extra = MacExtras::prepare()?;
    cleanup_checkpoint("enumerate-and-remove-ai-credentials");
    let (data_result, cache_result) =
        clean_application_data_roots(&data_root, &cache_root, &SystemCredentialStore)?;

    #[cfg(target_os = "macos")]
    cleanup_checkpoint("remove-preferences-and-login-item");
    #[cfg(target_os = "macos")]
    let logs_result = extra.finish()?;
    #[cfg(not(target_os = "macos"))]
    let logs_result = CleanupResult {
        preserved_safe_trash_roots: 0,
    };

    #[cfg(target_os = "macos")]
    let removed_scopes = "database/cache/logs/preferences/login-item=removed";
    #[cfg(target_os = "windows")]
    let removed_scopes = "database/cache/logs=removed";
    cleanup_checkpoint("complete");
    Ok(format!(
        "Fylura data cleanup verified; credentials=removed; {removed_scopes}; Safe Trash roots preserved={}",
        data_result.preserved_safe_trash_roots
            + cache_result.preserved_safe_trash_roots
            + logs_result.preserved_safe_trash_roots
    ))
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn cleanup_checkpoint(phase: &str) {
    if std::env::var_os("FYLURA_CLEANUP_DIAGNOSTICS").is_some() {
        eprintln!("Fylura cleanup phase: {phase}");
    }
}

#[cfg(any(test, target_os = "macos"))]
fn finish_extras(
    mut run: impl FnMut(usize) -> Result<CleanupResult, String>,
) -> Result<CleanupResult, String> {
    let scopes = [
        "Fylura.plist login item",
        "bundle login item",
        "preferences",
        "logs",
    ];
    let mut result = CleanupResult {
        preserved_safe_trash_roots: 0,
    };
    for (index, label) in scopes.iter().enumerate() {
        let step=run(index).map_err(|e|format!(
            "Partial cleanup. Database, cache and credentials cleared. Completed or absent [{}]. Could not finish {label} ({e}). Not attempted [{}]. Check retained items and retry explicit cleanup.",
            scopes[..index].join(", "),scopes[index+1..].join(", ")
        ))?;
        result.preserved_safe_trash_roots += step.preserved_safe_trash_roots;
    }
    Ok(result)
}

#[cfg(target_os = "macos")]
struct MacExtras([Plan; 4]);

#[cfg(target_os = "macos")]
impl MacExtras {
    fn prepare() -> Result<Self, String> {
        let library = dirs::home_dir()
            .ok_or("Fylura home directory unavailable")?
            .join("Library");
        Ok(Self([
            Plan::prepare(&library.join("LaunchAgents/Fylura.plist"), false)?,
            Plan::prepare(
                &library.join("LaunchAgents/com.startlan.fylura.plist"),
                false,
            )?,
            Plan::prepare(
                &library.join("Preferences/com.startlan.fylura.plist"),
                false,
            )?,
            Plan::prepare(&library.join("Logs").join(APP_IDENTIFIER), true)?,
        ]))
    }
    fn finish(self) -> Result<CleanupResult, String> {
        let mut plans = self.0.into_iter();
        finish_extras(|index| {
            let plan = plans.next().expect("one bound plan per scope");
            if let Some(name) = ["Fylura.plist", "com.startlan.fylura.plist"].get(index) {
                return remove_current_macos_launch_agent(plan, name);
            }
            plan.finish()
        })
    }
}

#[cfg(all(test, target_os = "macos"))]
fn remove_exact_regular_file(path: &Path, _item: &str) -> Result<(), String> {
    Plan::prepare(path, false)?.finish().map(|_| ())
}

#[cfg(all(test, not(target_os = "macos")))]
fn remove_exact_regular_file(path: &Path, item: &str) -> Result<(), String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(format!("could not inspect {item}")),
    };
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(format!("{item} was not a regular file and was preserved"));
    }
    fs::remove_file(path).map_err(|_| format!("could not remove {item}"))?;
    if path.exists() {
        return Err(format!("{item} remains after cleanup"));
    }
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
fn is_owned_macos_launch_agent(name: &str, document: &plist::Value, executable: &Path) -> bool {
    let Some(dictionary) = document.as_dictionary() else {
        return false;
    };
    let label = dictionary.get("Label").and_then(plist::Value::as_string);
    let expected_label = match name {
        "Fylura.plist" => "Fylura",
        "com.startlan.fylura.plist" => "com.startlan.fylura",
        _ => return false,
    };
    let Some(arguments) = dictionary
        .get("ProgramArguments")
        .and_then(plist::Value::as_array)
    else {
        return false;
    };
    let Some(argv0) = arguments.first().and_then(plist::Value::as_string) else {
        return false;
    };
    // launchd uses Program, when present, independently of argv[0]. A
    // bundle-relative executable cannot be verified against this path.
    let matches_executable = |path: &str| {
        Path::new(path).is_absolute()
            && fs::canonicalize(path).is_ok_and(|candidate| candidate == executable)
    };
    label == Some(expected_label)
        && !dictionary.contains_key("BundleProgram")
        && matches_executable(argv0)
        && match dictionary.get("Program") {
            Some(program) => program.as_string().is_some_and(matches_executable),
            None => true,
        }
}

#[cfg(target_os = "macos")]
fn remove_current_macos_launch_agent(plan: Plan, name: &str) -> Result<CleanupResult, String> {
    use std::process::Command;
    let Some(document) = plan.login_item()? else {
        return plan.finish();
    };
    let current_executable = std::env::current_exe()
        .map_err(|_| "could not verify the Fylura login item executable".to_string())?;
    let current_executable = fs::canonicalize(&current_executable)
        .map_err(|_| "could not verify the Fylura login item executable".to_string())?;
    if !is_owned_macos_launch_agent(name, &document, &current_executable) {
        return Err("Fylura login item was not recognized and was preserved".to_string());
    }

    let label = document
        .as_dictionary()
        .and_then(|dictionary| dictionary.get("Label"))
        .and_then(plist::Value::as_string)
        .ok_or_else(|| "Fylura login item was not recognized and was preserved".to_string())?;
    cleanup_checkpoint("inspect-login-item-state");
    let loaded = Command::new("/bin/launchctl")
        .arg("list")
        .output()
        .map_err(|_| "could not inspect the Fylura login item state".to_string())?;
    if !loaded.status.success() {
        return Err("could not determine whether the Fylura login item is loaded".to_string());
    }
    let is_loaded = String::from_utf8_lossy(&loaded.stdout)
        .lines()
        .any(|line| line.split_whitespace().last() == Some(label));
    if is_loaded {
        cleanup_checkpoint("stop-login-item");
        let uid = unsafe { libc::geteuid() };
        plan.verify()?;
        let bootout = Command::new("/bin/launchctl")
            .args(["bootout", &format!("gui/{uid}/{label}")])
            .output()
            .map_err(|_| "could not stop the Fylura login item".to_string())?;
        if !bootout.status.success() {
            return Err("could not stop the Fylura login item; it was preserved".to_string());
        }
        let still_loaded = Command::new("/bin/launchctl")
            .arg("list")
            .output()
            .map_err(|_| "could not verify the Fylura login item stopped".to_string())?;
        if !still_loaded.status.success() {
            return Err(
                "could not verify the Fylura login item stopped; its file was preserved"
                    .to_string(),
            );
        }
        if String::from_utf8_lossy(&still_loaded.stdout)
            .lines()
            .any(|line| line.split_whitespace().last() == Some(label))
        {
            return Err("Fylura login item is still loaded; its file was preserved".to_string());
        }
    }
    cleanup_checkpoint("remove-login-item-file");
    plan.finish()
        .map_err(|e| format!("login item stopped or inactive, plist deletion incomplete: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    };

    #[derive(Default)]
    struct TestCredentials {
        main: Mutex<Option<String>>,
        profiles: Mutex<std::collections::HashMap<String, String>>,
        foreign_profiles: Mutex<std::collections::HashMap<String, String>>,
        fail_enumeration: AtomicBool,
        #[cfg(windows)]
        during_inventory: Mutex<Option<Box<dyn FnOnce() + Send>>>,
        fail_delete_profile: Mutex<Option<String>>,
    }

    impl crate::ai::settings::CredentialStore for TestCredentials {
        fn set(&self, value: &str) -> Result<(), String> {
            *self.main.lock().unwrap() = Some(value.to_string());
            Ok(())
        }
        fn get(&self) -> Result<Option<String>, String> {
            Ok(self.main.lock().unwrap().clone())
        }
        fn delete(&self) -> Result<(), String> {
            *self.main.lock().unwrap() = None;
            Ok(())
        }
        fn set_profile(&self, profile_id: &str, value: &str) -> Result<(), String> {
            self.profiles
                .lock()
                .unwrap()
                .insert(profile_id.to_string(), value.to_string());
            Ok(())
        }
        fn get_profile(&self, profile_id: &str) -> Result<Option<String>, String> {
            Ok(self.profiles.lock().unwrap().get(profile_id).cloned())
        }
        fn delete_profile(&self, profile_id: &str) -> Result<(), String> {
            if self.fail_delete_profile.lock().unwrap().as_deref() == Some(profile_id) {
                return Err("simulated credential removal failure".to_string());
            }
            self.profiles.lock().unwrap().remove(profile_id);
            Ok(())
        }

        fn list_profile_credential_ids(&self) -> Result<Vec<String>, String> {
            #[cfg(windows)]
            if let Some(attempt) = self.during_inventory.lock().unwrap().take() {
                attempt();
            }
            if self.fail_enumeration.load(Ordering::SeqCst) {
                return Err("simulated credential store access failure".to_string());
            }
            let mut ids = self
                .profiles
                .lock()
                .unwrap()
                .keys()
                .cloned()
                .collect::<Vec<_>>();
            ids.sort();
            Ok(ids)
        }
    }

    #[test]
    fn each_mac_extra_failure_reports_completed_and_unattempted_scopes() {
        for failure in 0..4 {
            let mut attempted = Vec::new();
            let error = finish_extras(|index| {
                attempted.push(index);
                if failure == index {
                    return Err("injected".into());
                }
                Ok(CleanupResult {
                    preserved_safe_trash_roots: 0,
                })
            })
            .unwrap_err();
            assert_eq!(attempted, (0..=failure).collect::<Vec<_>>());
            assert!(error.contains("credentials cleared") && error.contains("injected"));
            assert!(error.contains("Not attempted") && error.contains("retry explicit cleanup"));
        }
    }

    pub(super) fn test_root(label: &str) -> PathBuf {
        crate::path_filter::managed_test_temp_dir().join(format!(
            "fylura-uninstall-{label}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ))
    }

    #[test]
    fn explicit_cleanup_removes_only_current_app_data_and_preserves_safe_trash() {
        let profile = test_root("profile");
        let data_root = profile.join("Application Support").join(APP_IDENTIFIER);
        let cache_root = profile.join("Caches").join(APP_IDENTIFIER);
        let unrelated = profile.join("Documents").join("keep.txt");
        fs::create_dir_all(data_root.join("safe-trash").join("batch")).unwrap();
        fs::create_dir_all(cache_root.join("logs")).unwrap();
        fs::create_dir_all(unrelated.parent().unwrap()).unwrap();
        fs::write(data_root.join(DATABASE_NAME), b"database sentinel").unwrap();
        fs::write(
            data_root
                .join("safe-trash")
                .join("batch")
                .join("real-file.txt"),
            b"user file",
        )
        .unwrap();
        fs::write(cache_root.join("logs").join("app.log"), b"log sentinel").unwrap();
        fs::write(&unrelated, b"unrelated sentinel").unwrap();

        #[cfg(windows)]
        windows_owner::own_fixture(&data_root, &cache_root);
        let result = clean_owned_root(&data_root).unwrap();
        assert_eq!(result.preserved_safe_trash_roots, 1);
        clean_owned_root(&cache_root).unwrap();

        assert!(!data_root.join(DATABASE_NAME).exists());
        assert!(data_root
            .join("safe-trash")
            .join("batch")
            .join("real-file.txt")
            .exists());
        assert!(!cache_root.exists());
        assert_eq!(fs::read(unrelated).unwrap(), b"unrelated sentinel");
        let _ = fs::remove_dir_all(profile);
    }

    #[test]
    fn cleanup_refuses_a_symlinked_app_data_root() {
        let parent = test_root("symlink");
        let target = parent.join("target");
        let root = parent.join(APP_IDENTIFIER);
        fs::create_dir_all(&target).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &root).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(&target, &root).unwrap();

        assert!(clean_owned_root(&root).is_err());
        assert!(target.is_dir());
        let _ = fs::remove_dir_all(parent);
    }

    #[test]
    fn cleanup_enumerates_multiple_credentials_even_when_database_cannot_supply_ids() {
        use crate::ai::settings::CredentialStore;
        let root = test_root("credentials");
        let data_root = root.join("Application Support").join(APP_IDENTIFIER);
        let cache_root = root.join("Caches").join(APP_IDENTIFIER);
        fs::create_dir_all(&data_root).unwrap();
        fs::create_dir_all(&cache_root).unwrap();
        let database = data_root.join(DATABASE_NAME);
        let conn = rusqlite::Connection::open(&database).unwrap();
        conn.execute(
            "CREATE TABLE app_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)",
            rusqlite::params![
                crate::ai::settings::AI_SETTINGS_KEY,
                r#"{"customProfiles":[{"id":"alpha"},{"id":"beta"}]}"#,
            ],
        )
        .unwrap();
        drop(conn);

        let credentials = TestCredentials::default();
        credentials.set("main-key").unwrap();
        credentials.set_profile("alpha", "alpha-key").unwrap();
        credentials.set_profile("beta", "beta-key").unwrap();
        credentials.foreign_profiles.lock().unwrap().insert(
            "other-service-profile".to_string(),
            "foreign-key".to_string(),
        );
        let other_user = TestCredentials::default();
        other_user.set_profile("alpha", "other-user-key").unwrap();

        #[cfg(windows)]
        windows_owner::own_fixture(&data_root, &cache_root);
        clean_application_data_roots(&data_root, &cache_root, &credentials).unwrap();
        assert!(credentials.get().unwrap().is_none());
        assert!(credentials.get_profile("alpha").unwrap().is_none());
        assert!(credentials.get_profile("beta").unwrap().is_none());
        assert_eq!(
            credentials
                .foreign_profiles
                .lock()
                .unwrap()
                .get("other-service-profile"),
            Some(&"foreign-key".to_string())
        );
        assert_eq!(
            other_user.get_profile("alpha").unwrap().as_deref(),
            Some("other-user-key")
        );
        assert!(!database.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cleanup_finds_orphan_profile_credential_without_database() {
        use crate::ai::settings::CredentialStore;

        let root = test_root("missing-database");
        let data_root = root.join("Application Support").join(APP_IDENTIFIER);
        let cache_root = root.join("Caches").join(APP_IDENTIFIER);
        fs::create_dir_all(&data_root).unwrap();
        fs::create_dir_all(&cache_root).unwrap();
        let credentials = TestCredentials::default();
        credentials.set_profile("orphan", "orphan-key").unwrap();

        #[cfg(windows)]
        windows_owner::own_fixture(&data_root, &cache_root);
        clean_application_data_roots(&data_root, &cache_root, &credentials).unwrap();
        assert!(credentials.get_profile("orphan").unwrap().is_none());
        assert!(!data_root.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cleanup_finds_credentials_for_profile_removed_from_settings() {
        use crate::ai::settings::CredentialStore;

        let root = test_root("removed-profile");
        let data_root = root.join("Application Support").join(APP_IDENTIFIER);
        let cache_root = root.join("Caches").join(APP_IDENTIFIER);
        fs::create_dir_all(&data_root).unwrap();
        fs::create_dir_all(&cache_root).unwrap();
        let database = data_root.join(DATABASE_NAME);
        let conn = rusqlite::Connection::open(&database).unwrap();
        conn.execute(
            "CREATE TABLE app_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)",
            rusqlite::params![
                crate::ai::settings::AI_SETTINGS_KEY,
                r#"{"customProfiles":[]}"#,
            ],
        )
        .unwrap();
        drop(conn);
        let credentials = TestCredentials::default();
        credentials.set_profile("deleted", "orphan-key").unwrap();

        #[cfg(windows)]
        windows_owner::own_fixture(&data_root, &cache_root);
        clean_application_data_roots(&data_root, &cache_root, &credentials).unwrap();
        assert!(credentials.get_profile("deleted").unwrap().is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cleanup_discovers_credentials_when_database_is_corrupt() {
        use crate::ai::settings::CredentialStore;

        let root = test_root("corrupt-database");
        let data_root = root.join("Application Support").join(APP_IDENTIFIER);
        let cache_root = root.join("Caches").join(APP_IDENTIFIER);
        fs::create_dir_all(&data_root).unwrap();
        fs::create_dir_all(&cache_root).unwrap();
        fs::write(data_root.join(DATABASE_NAME), b"not a sqlite database").unwrap();
        let credentials = TestCredentials::default();
        credentials.set_profile("orphan", "orphan-key").unwrap();

        #[cfg(windows)]
        windows_owner::own_fixture(&data_root, &cache_root);
        clean_application_data_roots(&data_root, &cache_root, &credentials).unwrap();
        assert!(credentials.get_profile("orphan").unwrap().is_none());
        assert!(!data_root.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cleanup_preserves_credentials_when_database_path_is_unreadable() {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            check_unusable_database_entry(suffix);
        }
    }

    fn check_unusable_database_entry(suffix: &str) {
        use crate::ai::settings::CredentialStore;

        let root = test_root("unreadable-database");
        let data_root = root.join("Application Support").join(APP_IDENTIFIER);
        let cache_root = root.join("Caches").join(APP_IDENTIFIER);
        let unusable = data_root.join(format!("{DATABASE_NAME}{suffix}"));
        fs::create_dir_all(&unusable).unwrap();
        fs::write(unusable.join("preserve"), b"original").unwrap();
        fs::create_dir_all(&cache_root).unwrap();
        fs::write(cache_root.join("snapshot"), b"cache").unwrap();
        let credentials = TestCredentials::default();
        credentials.set("main-key").unwrap();
        credentials.set_profile("orphan", "orphan-key").unwrap();

        #[cfg(windows)]
        windows_owner::own_fixture(&data_root, &cache_root);
        let error = clean_application_data_roots(&data_root, &cache_root, &credentials)
            .expect_err("a database directory cannot be inspected as a regular file");
        assert!(error.contains("database"));
        assert!(unusable.is_dir());
        assert_eq!(fs::read(unusable.join("preserve")).unwrap(), b"original");
        assert_eq!(fs::read(cache_root.join("snapshot")).unwrap(), b"cache");
        assert_eq!(credentials.get().unwrap().as_deref(), Some("main-key"));
        assert_eq!(
            credentials.get_profile("orphan").unwrap().as_deref(),
            Some("orphan-key")
        );
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(windows)]
    #[test]
    fn locked_database_or_sidecar_preserves_credentials_and_other_data() {
        use crate::ai::settings::CredentialStore;
        use std::os::windows::fs::OpenOptionsExt;
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let root = test_root(&format!("locked-database{suffix}"));
            let data_root = root.join("data").join(APP_IDENTIFIER);
            let cache_root = root.join("cache").join(APP_IDENTIFIER);
            fs::create_dir_all(&data_root).unwrap();
            fs::create_dir_all(&cache_root).unwrap();
            let database = data_root.join(DATABASE_NAME);
            let locked = data_root.join(format!("{DATABASE_NAME}{suffix}"));
            fs::write(&database, b"db").unwrap();
            fs::write(&locked, b"held").unwrap();
            fs::write(cache_root.join("snapshot"), b"preserve").unwrap();
            windows_owner::own_fixture(&data_root, &cache_root);
            let handle = fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&locked)
                .unwrap();
            let credentials = TestCredentials::default();
            credentials.set("main-key").unwrap();
            credentials.set_profile("orphan", "orphan-key").unwrap();
            let error = clean_application_data_roots(&data_root, &cache_root, &credentials)
                .expect_err("locked database must prevent credential cleanup");
            assert!(error.contains("database"));
            assert!(database.exists());
            assert!(cache_root.join("snapshot").exists());
            assert_eq!(credentials.get().unwrap().as_deref(), Some("main-key"));
            assert_eq!(
                credentials.get_profile("orphan").unwrap().as_deref(),
                Some("orphan-key")
            );
            drop(handle);
            clean_application_data_roots(&data_root, &cache_root, &credentials).unwrap();
            assert!(credentials.get().unwrap().is_none());
            assert!(credentials.get_profile("orphan").unwrap().is_none());
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[cfg(windows)]
    #[test]
    fn pinned_cleanup_refuses_a_late_redirect_and_preserves_both_trees_and_keys() {
        use crate::ai::settings::CredentialStore;
        let profile = test_root("pinned");
        let data = profile.join("data");
        let cache = profile.join("cache");
        let outside = profile.join("unrelated");
        let nested = data.join("nested");
        for folder in [&data, &cache, &outside, &nested, &data.join("safe-trash")] {
            fs::create_dir_all(folder).unwrap();
        }
        let sentinels = [
            data.join(DATABASE_NAME),
            data.join("safe-trash/user.txt"),
            cache.join("cache.txt"),
            nested.join("item"),
            outside.join("keep.txt"),
        ];
        for file in &sentinels {
            fs::write(file, b"sentinel").unwrap();
        }
        windows_owner::own_fixture(&data, &cache);
        let creds = TestCredentials::default();
        creds.set("mock").unwrap();
        let held = [
            data.clone(),
            cache.clone(),
            nested.clone(),
            data.join(DATABASE_NAME),
        ];
        let link = nested.join("redirect");
        let late_link = link.clone();
        *creds.during_inventory.lock().unwrap() = Some(Box::new(move || {
            for path in held {
                assert!(fs::rename(&path, path.with_extension("moved")).is_err());
            }
            std::os::windows::fs::symlink_dir(&outside, &late_link).unwrap();
        }));
        assert!(clean_application_data_roots(&data, &cache, &creds).is_err());
        assert!(link.is_symlink());
        // Also reject a redirect already present when preflight starts.
        assert!(clean_application_data_roots(&data, &cache, &creds).is_err());
        for file in &sentinels {
            assert_eq!(fs::read(file).unwrap(), b"sentinel");
        }
        assert_eq!(creds.get().unwrap().as_deref(), Some("mock"));
        fs::remove_dir(link).unwrap();
        fs::remove_dir_all(profile).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn newly_appearing_profile_is_not_adopted_after_preflight() {
        use crate::ai::settings::CredentialStore;
        let profile = test_root("appearing");
        let data = profile.join("data");
        let cache = profile.join("cache");
        fs::create_dir_all(&profile).unwrap();
        let creds = TestCredentials::default();
        creds.set("mock").unwrap();
        let late = data.clone();
        *creds.during_inventory.lock().unwrap() = Some(Box::new(move || {
            fs::create_dir(&late).unwrap();
            fs::write(late.join(DATABASE_NAME), b"new").unwrap();
        }));
        assert!(clean_application_data_roots(&data, &cache, &creds).is_err());
        assert_eq!(fs::read(data.join(DATABASE_NAME)).unwrap(), b"new");
        assert_eq!(creds.get().unwrap().as_deref(), Some("mock"));
        fs::remove_dir_all(profile).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn cleanup_rejects_redirected_ancestor_and_hardlinked_database() {
        use crate::ai::settings::CredentialStore;
        let profile = test_root("aliases");
        let actual = profile.join("actual");
        let data = actual.join("data");
        let cache = profile.join("cache");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&cache).unwrap();
        let file = data.join(DATABASE_NAME);
        fs::write(&file, b"fixture").unwrap();
        windows_owner::own_fixture(&data, &cache);
        let creds = TestCredentials::default();
        creds.set("mock").unwrap();
        let redirect = profile.join("alias");
        std::os::windows::fs::symlink_dir(&actual, &redirect).unwrap();
        assert!(clean_application_data_roots(&redirect.join("data"), &cache, &creds).is_err());
        fs::remove_dir(redirect).unwrap();
        fs::hard_link(&file, profile.join("other")).unwrap();
        assert!(clean_application_data_roots(&data, &cache, &creds).is_err());
        assert_eq!(fs::read(file).unwrap(), b"fixture");
        assert_eq!(creds.get().unwrap().as_deref(), Some("mock"));
        fs::remove_dir_all(profile).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn junction_during_inventory_and_hardlinked_database_preserve_sentinels() {
        use crate::ai::settings::CredentialStore;
        let profile = test_root("junction-inventory");
        let data = profile.join("data");
        let cache = profile.join("cache");
        let other = profile.join("other");
        for dir in [&data, &cache, &other, &data.join("safe-trash")] {
            fs::create_dir_all(dir).unwrap();
        }
        let file = data.join(DATABASE_NAME);
        let keep = other.join("keep.txt");
        let trash = data.join("safe-trash").join("user.txt");
        for path in [&file, &keep, &trash] {
            fs::write(path, b"sentinel").unwrap();
        }
        windows_owner::own_fixture(&data, &cache);
        let creds = TestCredentials::default();
        creds.set("mock").unwrap();
        let link = data.join("alias");
        let late = link.clone();
        *creds.during_inventory.lock().unwrap() = Some(Box::new(move || {
            assert!(std::process::Command::new("cmd.exe")
                .args(["/D", "/C", "mklink", "/J"])
                .arg(&late)
                .arg(&other)
                .output()
                .unwrap()
                .status
                .success());
        }));
        assert!(clean_application_data_roots(&data, &cache, &creds).is_err());
        assert!(link.join("keep.txt").exists());
        assert!(clean_application_data_roots(&data, &cache, &creds).is_err());
        fs::remove_dir(&link).unwrap();
        fs::hard_link(&file, profile.join("db-alias")).unwrap();
        assert!(clean_application_data_roots(&data, &cache, &creds).is_err());
        for path in [&file, &keep, &trash] {
            assert_eq!(fs::read(path).unwrap(), b"sentinel");
        }
        assert_eq!(creds.get().unwrap().as_deref(), Some("mock"));
        fs::remove_dir_all(profile).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn locked_cache_prevents_database_and_key_removal() {
        use crate::ai::settings::CredentialStore;
        use std::os::windows::fs::OpenOptionsExt;
        let profile = test_root("locked-cache");
        let data = profile.join("data");
        let cache = profile.join("cache");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&cache).unwrap();
        fs::write(data.join(DATABASE_NAME), b"sentinel").unwrap();
        windows_owner::own_fixture(&data, &cache);
        let lock = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(cache.join("busy"))
            .unwrap();
        let creds = TestCredentials::default();
        creds.set("fixture").unwrap();
        assert!(clean_application_data_roots(&data, &cache, &creds).is_err());
        assert_eq!(fs::read(data.join(DATABASE_NAME)).unwrap(), b"sentinel");
        assert_eq!(creds.get().unwrap().as_deref(), Some("fixture"));
        drop(lock);
        windows_owner::own_fixture(&data, &cache);
        clean_application_data_roots(&data, &cache, &creds).unwrap();
        assert!(creds.get().unwrap().is_none());
        fs::remove_dir(profile).unwrap();
    }

    #[test]
    fn cleanup_store_access_failure_keeps_database_and_credentials() {
        use crate::ai::settings::CredentialStore;

        let root = test_root("credential-store-failure");
        let data_root = root.join("Application Support").join(APP_IDENTIFIER);
        let cache_root = root.join("Caches").join(APP_IDENTIFIER);
        fs::create_dir_all(&data_root).unwrap();
        fs::create_dir_all(&cache_root).unwrap();
        let database = data_root.join(DATABASE_NAME);
        fs::write(&database, b"database sentinel").unwrap();
        let credentials = TestCredentials::default();
        credentials.set("main-key").unwrap();
        credentials.set_profile("alpha", "profile-key").unwrap();
        fs::write(cache_root.join("before"), b"preserve").unwrap();
        credentials.fail_enumeration.store(true, Ordering::SeqCst);

        #[cfg(windows)]
        windows_owner::own_fixture(&data_root, &cache_root);
        let error = clean_application_data_roots(&data_root, &cache_root, &credentials)
            .expect_err("credential enumeration failure must be incomplete");
        assert!(error.contains("cleanup incomplete"));
        assert_eq!(fs::read(cache_root.join("before")).unwrap(), b"preserve");
        assert!(database.exists());
        assert_eq!(credentials.get().unwrap().as_deref(), Some("main-key"));
        assert_eq!(
            credentials.get_profile("alpha").unwrap().as_deref(),
            Some("profile-key")
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn interrupted_credential_cleanup_is_retryable_and_preserves_foreign_scopes() {
        use crate::ai::settings::CredentialStore;

        let root = test_root("credential-retry");
        let data_root = root.join("Application Support").join(APP_IDENTIFIER);
        let cache_root = root.join("Caches").join(APP_IDENTIFIER);
        fs::create_dir_all(&data_root).unwrap();
        fs::create_dir_all(&cache_root).unwrap();
        let database = data_root.join(DATABASE_NAME);
        fs::write(&database, b"database sentinel").unwrap();
        let credentials = TestCredentials::default();
        credentials.set("main-key").unwrap();
        credentials.set_profile("alpha", "alpha-key").unwrap();
        credentials.set_profile("beta", "beta-key").unwrap();
        *credentials.fail_delete_profile.lock().unwrap() = Some("alpha".to_string());

        #[cfg(windows)]
        windows_owner::own_fixture(&data_root, &cache_root);
        assert!(clean_application_data_roots(&data_root, &cache_root, &credentials).is_err());
        assert!(database.exists());
        assert!(credentials.get().unwrap().is_none());
        assert_eq!(
            credentials.get_profile("alpha").unwrap().as_deref(),
            Some("alpha-key")
        );
        assert_eq!(
            credentials.get_profile("beta").unwrap().as_deref(),
            Some("beta-key")
        );

        *credentials.fail_delete_profile.lock().unwrap() = None;
        clean_application_data_roots(&data_root, &cache_root, &credentials)
            .expect("the next run enumerates and removes remaining keys");
        assert!(credentials.get_profile("alpha").unwrap().is_none());
        assert!(credentials.get_profile("beta").unwrap().is_none());
        assert!(!data_root.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn invalid_profile_credential_metadata_aborts_before_any_deletion() {
        use crate::ai::settings::CredentialStore;

        let credentials = TestCredentials::default();
        credentials.set("main-key").unwrap();
        credentials.set_profile("../foreign", "key").unwrap();
        let error = crate::ai::settings::clear_current_ai_credentials(&credentials)
            .expect_err("invalid profile identifiers cannot be deleted");
        assert!(error.contains("could not be identified"));
        assert_eq!(credentials.get().unwrap().as_deref(), Some("main-key"));
        assert_eq!(
            credentials.get_profile("../foreign").unwrap().as_deref(),
            Some("key")
        );
    }

    #[test]
    fn macos_cleanup_matches_only_the_current_executable_launch_agent() {
        let executable = fs::canonicalize(std::env::current_exe().unwrap()).unwrap();
        let mut dictionary = plist::Dictionary::new();
        dictionary.insert(
            "Label".to_string(),
            plist::Value::String("Fylura".to_string()),
        );
        dictionary.insert(
            "ProgramArguments".to_string(),
            plist::Value::Array(vec![
                plist::Value::String(executable.to_string_lossy().into_owned()),
                plist::Value::String("--background".to_string()),
            ]),
        );
        let document = plist::Value::Dictionary(dictionary.clone());
        assert!(is_owned_macos_launch_agent(
            "Fylura.plist",
            &document,
            &executable
        ));
        assert!(!is_owned_macos_launch_agent(
            "com.startlan.fylura.plist",
            &document,
            &executable
        ));

        let with_key = |key: &str, value: plist::Value| {
            let mut agent = dictionary.clone();
            agent.insert(key.to_string(), value);
            is_owned_macos_launch_agent(
                "Fylura.plist",
                &plist::Value::Dictionary(agent),
                &executable,
            )
        };
        let current = plist::Value::String(executable.to_string_lossy().into_owned());
        assert!(with_key("Program", current.clone()));
        assert!(!with_key("Program", plist::Value::Boolean(true)));
        assert!(!with_key(
            "Program",
            plist::Value::String("./Fylura".into())
        ));
        assert!(!with_key("BundleProgram", current));

        let root = test_root("foreign-launch-agent");
        fs::create_dir_all(&root).unwrap();
        let other = root.join("foreign");
        fs::write(&other, b"foreign program").unwrap();
        assert!(!with_key(
            "Program",
            plist::Value::String(
                fs::canonicalize(&other)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            ),
        ));
        fs::remove_dir_all(root).unwrap();

        dictionary.insert(
            "Label".to_string(),
            plist::Value::String("Other App".to_string()),
        );
        let foreign_label = plist::Value::Dictionary(dictionary);
        assert!(!is_owned_macos_launch_agent(
            "Fylura.plist",
            &foreign_label,
            &executable
        ));

        let other_executable = executable.with_file_name("other-app");
        let mut foreign = plist::Dictionary::new();
        foreign.insert(
            "Label".to_string(),
            plist::Value::String("Fylura".to_string()),
        );
        foreign.insert(
            "ProgramArguments".to_string(),
            plist::Value::Array(vec![plist::Value::String(
                other_executable.to_string_lossy().into_owned(),
            )]),
        );
        assert!(!is_owned_macos_launch_agent(
            "Fylura.plist",
            &plist::Value::Dictionary(foreign),
            &executable,
        ));
    }

    #[test]
    fn macos_exact_file_cleanup_removes_only_the_requested_regular_file() {
        let root = test_root("macos-exact-file");
        fs::create_dir_all(&root).unwrap();
        let target = root.join("com.startlan.fylura.plist");
        fs::write(&target, b"Fylura plist fixture").unwrap();
        remove_exact_regular_file(&target, "Fylura preferences").unwrap();
        assert!(!target.exists());
        let _ = fs::remove_dir_all(root);
    }
}
