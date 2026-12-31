//! A case-insensitive lookup is not evidence that two names are the same
//! directory entry. Keep this exception local to Rename and its inverse.
use std::path::Path;

#[cfg(not(windows))]
pub(crate) fn case_alias(_: &Path, _: &Path) -> bool {
    false
}

#[cfg(windows)]
pub(crate) fn case_alias(existing: &Path, proposed: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    let (Some(original), Some(name)) = (existing.file_name(), proposed.file_name()) else {
        return false;
    };
    // Only ordinary case changes. Never treat two hard links, short names,
    // trailing dots, or different paths to a directory as renames in place.
    if original == name
        || !original.eq_ignore_ascii_case(name)
        || !existing.is_absolute()
        || !proposed.is_absolute()
    {
        return false;
    }
    let resolve = |path: &Path| {
        let meta = path.symlink_metadata().ok()?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || !(meta.is_file() || meta.is_dir())
        {
            return None;
        }
        let real = path.canonicalize().ok()?;
        if real.file_name()? != original {
            return None;
        }
        let id = super::identity::capture_namespace_identity_only(path, None).ok()?;
        Some((real, id.platform_volume_id?, id.platform_file_id?))
    };
    let Some(source) = resolve(existing) else {
        return false;
    };
    // Parent spellings can differ only in the Windows long-path prefix.
    let (Some(a), Some(b)) = (existing.parent(), proposed.parent()) else {
        return false;
    };
    let raw = |p: &Path| {
        let text = p.to_str()?;
        let extended = crate::path_identity::normalize_extended_windows_path_text(text).ok()?;
        Some(extended.unwrap_or_else(|| crate::path_identity::normalize_path(p)))
    };
    let (Some(a), Some(b)) = (raw(a), raw(b)) else {
        return false;
    };
    a == b && resolve(proposed).as_ref() == Some(&source)
}
