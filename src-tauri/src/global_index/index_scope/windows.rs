//! Matching hints for the native observer. These do not grant source access.
use std::{
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    path::{Component, Path, Prefix},
};
use windows_sys::Win32::Globalization::{CompareStringOrdinal, CSTR_EQUAL};

fn same_spelling(left: &OsStr, right: &OsStr) -> bool {
    if left.eq_ignore_ascii_case(right) {
        return true;
    }
    if left.is_ascii() && right.is_ascii() {
        return false;
    }
    let left: Vec<_> = left.encode_wide().collect();
    let right: Vec<_> = right.encode_wide().collect();
    // Both lengths are derived from live buffers. The comparison is ordinal,
    // independent of the user's language and of Unicode expansion rules.
    unsafe {
        CompareStringOrdinal(
            left.as_ptr(),
            left.len() as i32,
            right.as_ptr(),
            right.len() as i32,
            1,
        ) == CSTR_EQUAL
    }
}

fn same_prefix(left: Prefix<'_>, right: Prefix<'_>) -> bool {
    use Prefix::{Disk, VerbatimDisk, VerbatimUNC, UNC};
    match (left, right) {
        (Disk(a) | VerbatimDisk(a), Disk(b) | VerbatimDisk(b)) => a.eq_ignore_ascii_case(&b),
        (UNC(a, x) | VerbatimUNC(a, x), UNC(b, y) | VerbatimUNC(b, y)) => {
            same_spelling(a, b) && same_spelling(x, y)
        }
        _ => false,
    }
}

/// Return the candidate ancestor with the same complete components. The
/// caller checks its identity before treating it as the same directory.
pub(crate) fn matching_ancestor<'a>(path: &'a Path, boundary: &Path) -> Option<&'a Path> {
    let mut components = path.components();
    for expected in boundary.components() {
        let matches = match (components.next()?, expected) {
            (Component::Prefix(a), Component::Prefix(b)) => same_prefix(a.kind(), b.kind()),
            (Component::RootDir, Component::RootDir) => true,
            (Component::Normal(a), Component::Normal(b)) => same_spelling(a, b),
            _ => false,
        };
        if !matches {
            return None;
        }
    }
    path.ancestors().nth(components.count())
}

/// NTFS metadata and deleted items can be inaccessible to the desktop
/// account. Stop at the drive root before probing descendants. Neither a UNC
/// share nor a folder elsewhere with the same name is a volume boundary.
pub(crate) fn reserved_tree(path: &Path, root: &Path, directory: bool) -> bool {
    if !root.is_absolute()
        || root.parent().is_some()
        || !matches!(root.components().next(), Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
    {
        return false;
    }
    let Some(ancestor) = matching_ancestor(path, root) else {
        return false;
    };
    let Ok(relative) = path.strip_prefix(ancestor) else {
        return false;
    };
    let mut parts = relative.components();
    let Some(Component::Normal(first)) = parts.next() else {
        return false;
    };
    (directory || parts.next().is_some())
        && ["$Recycle.Bin", "System Volume Information", "$Extend"]
            .iter()
            .any(|name| {
                first
                    .as_encoded_bytes()
                    .eq_ignore_ascii_case(name.as_bytes())
            })
}
