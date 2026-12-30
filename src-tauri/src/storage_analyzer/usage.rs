//! Session-only view of one approved Analysis Run. Never drives cleanup.
use serde::Serialize;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BinaryHeap},
    path::{Path, PathBuf},
};

// Keep the smallest retained size (then lexicographically last path) at
// the top. Scan memory is independent of the number of measured entries.
const TOP: usize = 512;
type Ranking = BinaryHeap<(Reverse<u64>, String)>;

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
    #[serde(skip)]
    pub(super) file_rank: Ranking,
    #[serde(skip)]
    pub(super) folder_rank: Ranking,
    #[cfg(windows)]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) inspect_only: Vec<super::windows_usage::Inspection>,
    pub direct_bytes: u64,
    pub directory_count: u64,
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
        if path.parent() == Some(self.root.as_path()) {
            self.direct_bytes = self.direct_bytes.saturating_add(bytes);
        }
        rank(&mut self.file_rank, path, bytes);
    }

    pub fn directory(&mut self, path: &Path, previous_bytes: u64) {
        // Sibling subtrees don't overlap. Root-level files remain in the total.
        if path.parent() == Some(self.root.as_path()) {
            self.directory_count += 1;
            rank(
                &mut self.folder_rank,
                path,
                self.logical_bytes - previous_bytes,
            );
        }
    }

    pub fn finish(&mut self) {
        self.directories = ranked_rows(std::mem::take(&mut self.folder_rank));
        self.files = ranked_rows(std::mem::take(&mut self.file_rank));
    }
}

fn rank(rows: &mut Ranking, path: &Path, bytes: u64) {
    let Some(text) = path.to_str() else { return };
    if rows.len() == TOP {
        if let Some((Reverse(size), last)) = rows.peek() {
            if bytes < *size || (bytes == *size && text >= last.as_str()) {
                return;
            }
        }
        rows.pop();
    }
    rows.push((Reverse(bytes), text.into()));
}

fn ranked_rows(rows: Ranking) -> Vec<RankedEntry> {
    rows.into_sorted_vec()
        .into_iter()
        .filter_map(|(Reverse(bytes), path)| {
            let entry = Path::new(&path);
            Some(RankedEntry {
                name: entry.file_name()?.to_str()?.into(),
                parent: entry.parent()?.to_str()?.into(),
                path,
                bytes,
            })
        })
        .collect()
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
        usage.finish();
        assert_eq!(usage.direct_bytes, 5);
        assert_eq!(usage.directory_count, 40);
        assert_eq!(usage.directories.len(), 40);
        assert_eq!(usage.directories[0].name, "40");
        assert_eq!(usage.files[24].bytes, 16);
        assert_eq!(usage.types["images"], 820);
        assert_eq!(usage.types["other"], 5);
        assert_eq!(usage.logical_bytes, 825);
        assert_eq!(usage.permission_denied, 1);
    }

    #[test]
    fn large_rank_is_stable_bounded_and_includes_unranked_bytes_in_totals() {
        let mut usage = StorageUsage {
            root: "root".into(),
            ..Default::default()
        };
        for i in (0..100_000).rev() {
            usage.file(Path::new(&format!("root/{i:06}.txt")), 1);
        }
        usage.file(Path::new("root/large.bin"), 100);
        assert_eq!(usage.file_rank.len(), TOP);
        usage.finish();
        assert_eq!(usage.files.len(), TOP);
        assert_eq!(usage.files[0].bytes, 100);
        assert_eq!(usage.files[1].name, "000000.txt");
        assert_eq!(usage.files[TOP - 1].name, "000510.txt");
        assert_eq!(usage.file_count, 100_001);
        assert_eq!(usage.logical_bytes, 100_100);
        assert_eq!(usage.direct_bytes, 100_100);
    }
}
