//! Shared Fylura profile boundaries for normal startup and explicit uninstall.
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(crate) const APP_IDENTIFIER: &str = "com.startlan.fylura";
pub(crate) const DATABASE_NAME: &str = "fylura.sqlite3";

pub(crate) fn redirected(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    metadata.file_type().is_symlink()
}

fn inspect(path: &Path, directory: bool) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(m) if !redirected(&m) && (if directory { m.is_dir() } else { m.is_file() }) => Ok(true),
        Ok(_) => Err(format!(
            "Unexpected or redirected Fylura database path: {path:?}"
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("Cannot inspect Fylura database path {path:?}: {e}")),
    }
}

/// Never initialize SQLite over an orphaned journal or follow a redirected file.
pub(crate) fn database_path(data_root: &Path, dir: &Path) -> Result<PathBuf, String> {
    let expected = data_root.join(APP_IDENTIFIER);
    #[cfg(windows)]
    let matches = dir.as_os_str().eq_ignore_ascii_case(expected.as_os_str());
    #[cfg(not(windows))]
    let matches = dir == expected;
    if !data_root.is_absolute() || !matches {
        return Err(format!(
            "Unexpected Fylura application data directory: {dir:?}"
        ));
    }
    inspect(dir, true)?;
    let database = dir.join(DATABASE_NAME);
    let exists = inspect(&database, false)?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = dir.join(format!("{DATABASE_NAME}{suffix}"));
        if inspect(&sidecar, false)? && !exists {
            return Err(format!("Fylura SQLite sidecar has no primary database: {sidecar:?}. All files were preserved."));
        }
    }
    Ok(database)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_only_inspects_the_current_profile_and_preserves_existing_bytes() {
        let root =
            crate::path_filter::managed_test_temp_dir().join(uuid::Uuid::new_v4().to_string());
        let dir = root.join(APP_IDENTIFIER);
        let old = root.join("com.startlan.zencanvas");
        fs::create_dir_all(&old).unwrap();
        let original = old.join("zen-canvas.sqlite3");
        fs::write(&original, b"dev").unwrap();
        assert!(database_path(&root, &old).is_err());
        let db = database_path(&root, &dir).unwrap();
        assert!(!dir.exists());
        fs::create_dir(&dir).unwrap();
        for suffix in ["-wal", "-shm", "-journal"] {
            let sidecar = dir.join(format!("{DATABASE_NAME}{suffix}"));
            fs::write(&sidecar, b"pending").unwrap();
            assert!(database_path(&root, &dir).is_err());
            assert_eq!(fs::read(&sidecar).unwrap(), b"pending");
            assert!(!db.exists());
            fs::remove_file(sidecar).unwrap();
        }
        fs::create_dir(&db).unwrap();
        assert!(database_path(&root, &dir).is_err());
        fs::remove_dir(&db).unwrap();
        fs::write(&db, b"current").unwrap();
        let wal = dir.join("fylura.sqlite3-wal");
        fs::write(&wal, b"wal").unwrap();
        assert_eq!(database_path(&root, &dir).unwrap(), db);
        assert_eq!(fs::read(&db).unwrap(), b"current");
        assert_eq!(fs::read(&wal).unwrap(), b"wal");
        assert_eq!(fs::read(original).unwrap(), b"dev");
        fs::remove_file(&wal).unwrap();
        fs::create_dir(wal).unwrap();
        assert!(database_path(&root, &dir).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
