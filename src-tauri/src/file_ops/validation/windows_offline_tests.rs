use super::{validate_cleanup_trash_source, validate_namespace_entry_path, validate_source_path};
use crate::file_ops::manual_transfer::directory_tree_snapshot;
use crate::fs_safety::{capture_identity, capture_namespace_identity_only};
use std::{fs, os::windows::ffi::OsStrExt, path::PathBuf};
use windows_sys::Win32::Storage::FileSystem::{
    SetFileAttributesW, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_OFFLINE,
};

// A temporary local entry with the OFFLINE bit exercises the real Windows
// metadata path without using a provider or any user-owned files.
struct OfflineEntry {
    root: PathBuf,
    path: PathBuf,
    wide: Vec<u16>,
}

impl OfflineEntry {
    fn new(directory: bool) -> Self {
        let root = std::env::temp_dir().join(format!("fylura-offline-{}", uuid::Uuid::new_v4()));
        let path = root.join("entry");
        fs::create_dir(&root).unwrap();
        if directory {
            fs::create_dir(&path).unwrap();
        } else {
            fs::write(&path, b"local fixture").unwrap();
        }
        let wide = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let fixture = Self { root, path, wide };
        assert_ne!(
            unsafe { SetFileAttributesW(fixture.wide.as_ptr(), FILE_ATTRIBUTE_OFFLINE) },
            0
        );
        fixture
    }
}

impl Drop for OfflineEntry {
    fn drop(&mut self) {
        unsafe { SetFileAttributesW(self.wide.as_ptr(), FILE_ATTRIBUTE_NORMAL) };
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn offline_sources_stop_move_rename_and_trash_but_keep_namespace_evidence() {
    let fixture = OfflineEntry::new(false);
    let path = &fixture.path;
    let identity = capture_namespace_identity_only(path, None).unwrap();
    assert!(identity.platform_file_id.is_some());
    assert!(identity.full_hash.is_none());
    for validation in [
        validate_source_path(path),
        validate_namespace_entry_path(path),
        validate_cleanup_trash_source(path, None),
    ] {
        assert_eq!(validation.unwrap_err(), "cloud_file_requires_download");
    }
    assert_eq!(
        directory_tree_snapshot(&fixture.root).unwrap_err(),
        "cloud_file_requires_download"
    );
    assert!(capture_identity(path, None)
        .unwrap_err()
        .to_string()
        .contains("cloud_file_requires_download"));
    assert_eq!(
        capture_namespace_identity_only(path, None).unwrap(),
        identity
    );
}

#[test]
fn offline_subdirectory_stops_transfer_and_content_hash_tree_walks() {
    let fixture = OfflineEntry::new(true);
    for path in [&fixture.path, &fixture.root] {
        assert_eq!(
            directory_tree_snapshot(path).unwrap_err(),
            "cloud_file_requires_download"
        );
        assert!(capture_identity(path, None)
            .unwrap_err()
            .to_string()
            .contains("cloud_file_requires_download"));
    }
}
