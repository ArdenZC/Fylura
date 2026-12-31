//! Shared read-only destination evidence for Operation Preview and Organization Plan.
use crate::path_identity::reservation_key;
pub(super) type Reservation = (Option<(String, String)>, std::path::PathBuf);

// This is a risk projection, never execution authority. Bind the nearest
// existing parent to the dry-run fingerprint so a same-path replacement or
// creation of a previously missing ancestor requires another preview.
pub(super) fn destination_evidence(source: &str, target: &str) -> (bool, String, Reservation) {
    use std::path::Path;
    let id = crate::fs_safety::physical::capture_source_object_identity(Path::new(source)).ok();
    for_source_volume(
        source,
        target,
        id.as_ref().and_then(|i| i.platform_volume_id.as_deref()),
    )
}

fn for_source_volume(
    source: &str,
    target: &str,
    volume: Option<&str>,
) -> (bool, String, Reservation) {
    use std::path::Path;
    let unknown = || {
        (
            true,
            "parent-unverified".to_owned(),
            (None, reservation_key(Path::new(target))),
        )
    };
    let Some(volume) = volume else {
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

#[cfg(windows)]
pub(super) fn windows_preview(
    kind: &str,
    source: &std::path::Path,
    target: &std::path::Path,
) -> (Option<&'static str>, crate::db::MaterializationRequirement) {
    use crate::db::MaterializationRequirement as Requirement;
    use crate::fs_safety::physical::{capture_library_observation, PhysicalIdentityError};
    // Observe through one metadata handle. A name or placeholder flag by
    // itself never grants byte access. Execution revalidates independently.
    let (volume, requirement) = match capture_library_observation(source) {
        Ok((_, identity)) => (identity.platform_volume_id, Requirement::None),
        Err(PhysicalIdentityError::Io(error)) if error.kind() == std::io::ErrorKind::WouldBlock => {
            (None, Requirement::ExplicitDownloadRequired)
        }
        Err(PhysicalIdentityError::UnsupportedLink) => {
            let remote = source.symlink_metadata().is_ok_and(|m| {
                crate::platform::windows::cloud_metadata::cloud_entry_locality(source, m.is_dir())
                    == Some(false)
            });
            (
                None,
                if remote {
                    Requirement::ExplicitDownloadRequired
                } else {
                    Requirement::Unknown
                },
            )
        }
        Err(_) => (None, Requirement::Unknown),
    };
    let might_copy = matches!(
        kind,
        "move" | "move_rename" | "replace" | "move_to_trash" | "copy" | "duplicate"
    ) && for_source_volume(
        &source.to_string_lossy(),
        &target.to_string_lossy(),
        volume.as_deref(),
    )
    .0;
    (
        might_copy.then_some("cross_volume_copy_verify"),
        requirement,
    )
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::db::MaterializationRequirement;
    #[test]
    fn existing_ancestor_and_volume_boundaries_are_observations_only() {
        let dir = std::env::temp_dir().join(format!("preview-volume-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, b"test").unwrap();
        let target = dir.join("missing").join("b.txt");
        let src = file.to_str().unwrap();
        let dst = target.to_str().unwrap();
        assert_eq!(
            windows_preview("move", &file, &target),
            (None, MaterializationRequirement::None)
        );
        assert!(for_source_volume(src, dst, Some("different-volume")).0);
        assert!(for_source_volume(src, dst, None).0);
        assert_eq!(
            windows_preview("move", &target, &file).1,
            MaterializationRequirement::Unknown
        );
        assert!(!dir.join("missing").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
