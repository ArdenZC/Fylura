//! Session-only view of one approved Analysis Run. Never drives cleanup.
use serde::Serialize;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const TOP: usize = 24;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RankedEntry {
    pub path: String,
    pub name: String,
    pub parent: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StorageUsage {
    #[serde(skip)]
    pub root: PathBuf,
    pub logical_bytes: u64,
    pub file_count: u64,
    pub skipped: u64,
    pub permission_denied: u64,
    pub directories: Vec<RankedEntry>,
    pub files: Vec<RankedEntry>,
    pub types: BTreeMap<&'static str, u64>,
}

impl StorageUsage {
    pub fn record_error(&mut self, error: &std::io::Error) {
        if error.kind() == std::io::ErrorKind::PermissionDenied {
            self.permission_denied += 1;
        }
    }

    pub fn file(&mut self, path: &Path, bytes: u64) {
        // A directory-entry total, including hard link aliases. Physical allocation
        // and eventual reclaim depend on sharing, sparsity and materialization.
        self.file_count += 1;
        self.logical_bytes = self.logical_bytes.saturating_add(bytes);
        let total = self.types.entry(category(path)).or_default();
        *total = total.saturating_add(bytes);
        rank(&mut self.files, path, bytes);
    }

    pub fn directory(&mut self, path: &Path, previous_bytes: u64) {
        // Sibling subtrees don't overlap. Root-level files remain in the total.
        if path.parent() == Some(self.root.as_path()) {
            rank(
                &mut self.directories,
                path,
                self.logical_bytes - previous_bytes,
            );
        }
    }
}

fn rank(rows: &mut Vec<RankedEntry>, path: &Path, bytes: u64) {
    if rows.len() == TOP && rows[TOP - 1].bytes > bytes {
        return;
    }
    let (Some(text), Some(name), Some(parent)) = (
        path.to_str(),
        path.file_name().and_then(|s| s.to_str()),
        path.parent().and_then(Path::to_str),
    ) else {
        return;
    };
    let index = rows.partition_point(|row| {
        row.bytes > bytes || (row.bytes == bytes && row.path.as_str() < text)
    });
    if index >= TOP {
        return;
    }
    rows.insert(
        index,
        RankedEntry {
            path: text.into(),
            name: name.into(),
            parent: parent.into(),
            bytes,
        },
    );
    rows.truncate(TOP);
}

fn category(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "svg" | "webp" | "heic" | "tiff" | "raw"
        | "avif" => "images",
        "mp4" | "mov" | "mkv" | "avi" | "webm" | "m4v" => "video",
        "mp3" | "wav" | "m4a" | "flac" | "aac" | "ogg" => "audio",
        "zip" | "tar" | "gz" | "7z" | "rar" | "bz2" | "xz" | "iso" => "archives",
        "pdf" | "txt" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "csv" | "md" | "rtf"
        | "pages" => "documents",
        "dmg" | "exe" | "pkg" | "msi" | "msix" => "apps",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sibling_rank_is_bounded_and_all_extensions_count_without_reclaim_inference() {
        let mut usage = StorageUsage {
            root: "root".into(),
            ..StorageUsage::default()
        };
        for i in 1..=40 {
            let folder = PathBuf::from(format!("root/{i}"));
            let start = usage.logical_bytes;
            usage.file(&folder.join("nested/image.JPG"), i);
            usage.directory(&folder.join("nested"), start);
            usage.directory(&folder, start);
        }
        usage.file(Path::new("root/unknown"), 5);
        usage.record_error(&std::io::ErrorKind::PermissionDenied.into());
        assert_eq!(usage.directories.len(), TOP);
        assert_eq!(usage.directories[0].name, "40");
        assert_eq!(usage.files[TOP - 1].bytes, 17);
        assert_eq!(usage.types["images"], 820);
        assert_eq!(usage.types["other"], 5);
        assert_eq!(usage.logical_bytes, 825);
        assert_eq!(usage.permission_denied, 1);
    }
}
