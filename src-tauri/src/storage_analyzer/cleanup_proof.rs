//! Bind an approved cleanup decision to its selected object and descendants.
//! This is namespace evidence only. It never opens file contents or hydrates a
//! provider item. The transfer engine separately verifies the claimed object.
use super::*;
use crate::fs_safety::{
    identity::{DirectoryEntryNameBudget, DIRECTORY_IDENTITY_DEPTH_LIMIT},
    physical::capture_managed_observation,
};

pub(super) fn database_name(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|ext| ext.to_str()) else {
        return false;
    };
    let lower = extension.to_ascii_lowercase();
    is_database_extension(&lower)
        || ["-shm", "-wal", "-journal"].iter().any(|suffix| {
            lower
                .strip_suffix(suffix)
                .is_some_and(is_database_extension)
        })
}

pub(crate) fn directory_proof(path: &Path) -> Option<String> {
    let mut digest = blake3::Hasher::new();
    let mut budget = DirectoryEntryNameBudget::default();
    visit(path, 0, None, &mut budget, &mut digest)?;
    Some(digest.finalize().to_hex().to_string())
}

fn visit(
    path: &Path,
    depth: usize,
    volume: Option<&str>,
    budget: &mut DirectoryEntryNameBudget,
    digest: &mut blake3::Hasher,
) -> Option<()> {
    let (meta, identity) = capture_managed_observation(path).ok()?;
    let dev = identity.platform_volume_id.as_deref()?;
    if dev.is_empty()
        || dev == "0"
        || volume.is_some_and(|expected| expected != dev)
        || (meta.is_file() && (identity.link_count != Some(1) || database_name(path)))
        || (depth == 0 && !meta.is_dir())
    {
        return None;
    }
    #[cfg(target_os = "macos")]
    if crate::platform::macos::package::is_package(path)
        || !crate::platform::macos::file_semantics::inspect(path)
            .content_availability
            .is_local()
    {
        return None;
    }
    let key = identity.physical_key.as_deref()?;
    digest.update(&(key.len() as u64).to_le_bytes());
    digest.update(key.as_bytes());
    digest.update(&[u8::from(meta.is_dir())]);
    digest.update(&identity.size.to_le_bytes());
    digest.update(&identity.modified_ns?.to_le_bytes());
    digest.update(&identity.created_ns.unwrap_or_default().to_le_bytes());
    if meta.is_dir() {
        if depth >= DIRECTORY_IDENTITY_DEPTH_LIMIT {
            return None;
        }
        let mut names = Vec::new();
        let mut reserved = 0usize;
        for entry in fs::read_dir(path).ok()? {
            let name = entry.ok()?.file_name();
            reserved = reserved.checked_add(budget.reserve(name.len())?)?;
            names.try_reserve(1).ok()?;
            names.push(name);
        }
        names.sort_unstable();
        digest.update(&(names.len() as u64).to_le_bytes());
        for name in names {
            let bytes = name.as_encoded_bytes();
            digest.update(&(bytes.len() as u64).to_le_bytes());
            digest.update(bytes);
            visit(&path.join(name), depth + 1, Some(dev), budget, digest)?;
        }
        budget.release(reserved);
        if capture_managed_observation(path).ok()?.1 != identity {
            return None;
        }
    }
    Some(())
}

pub(super) fn matches_selection(
    finding: &AnalysisFindingDto,
    fingerprint: &crate::file_ops::FileIdentityFingerprint,
) -> bool {
    let snapshot = &finding.identity_snapshot;
    let physical = &snapshot["physical"];
    let Some(file) = physical["platformFileId"].as_str() else {
        return false;
    };
    let Some(volume) = physical["platformVolumeId"].as_str() else {
        return false;
    };
    !file.is_empty()
        && file != "0"
        && !volume.is_empty()
        && volume != "0"
        && fingerprint.platform_file_id.as_deref() == Some(file)
        && fingerprint.platform_volume_id.as_deref() == Some(volume)
        && physical["modifiedNs"]
            .as_i64()
            .is_some_and(|ns| Some(i128::from(ns)) == fingerprint.modified_ns)
        && (snapshot["subtree"].is_string()
            || snapshot["logicalSize"]
                .as_u64()
                .or_else(|| snapshot["size"].as_u64())
                == Some(fingerprint.size))
}
