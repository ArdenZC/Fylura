//! Windows storage observations do not confer cleanup or content access.
use crate::platform::windows::cloud_metadata;
use std::{fs, os::windows::fs::MetadataExt, path::Path};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SPARSE_FILE,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Observation {
    Ordinary,
    MeasureOnly,
    Skip,
}

fn classify(attributes: u32, local_cloud: impl FnOnce() -> bool) -> Observation {
    if cloud_metadata::needs_download(attributes) {
        return Observation::Skip;
    }
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return if local_cloud() {
            Observation::MeasureOnly
        } else {
            Observation::Skip
        };
    }
    if attributes & (FILE_ATTRIBUTE_SPARSE_FILE | FILE_ATTRIBUTE_COMPRESSED) != 0 {
        return Observation::MeasureOnly;
    }
    Observation::Ordinary
}

pub(super) fn observation(path: &Path, metadata: &fs::Metadata) -> Observation {
    classify(metadata.file_attributes(), || {
        cloud_metadata::local_cloud_entry(path, metadata.is_dir())
    })
}

// Session-only observations. These never enter the cleanup candidate map.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Inspection {
    pub path: String,
    bytes: u64,
    allocated_bytes: Option<u64>,
}

pub(super) fn inspect(
    usage: &mut super::usage::StorageUsage,
    path: &Path,
    bytes: u64,
    metadata: &fs::Metadata,
) {
    if bytes == 0 {
        return;
    }
    let special_allocation = metadata.is_file()
        && metadata.file_attributes() & (FILE_ATTRIBUTE_SPARSE_FILE | FILE_ATTRIBUTE_COMPRESSED)
            != 0;
    if !(special_allocation
        || (metadata.is_dir() && super::is_generated_dir_name(path))
        || (metadata.is_file() && bytes >= super::LARGE_FILE_THRESHOLD))
    {
        return;
    }
    let Some(text) = path.to_str() else {
        return;
    };
    let rows = &mut usage.inspect_only;
    let index =
        rows.partition_point(|r| r.bytes > bytes || (r.bytes == bytes && r.path.as_str() < text));
    if index < 8 {
        rows.insert(
            index,
            Inspection {
                path: text.to_owned(),
                bytes,
                allocated_bytes: if special_allocation {
                    special_file_allocation(path, metadata)
                } else {
                    None
                },
            },
        );
        rows.truncate(8);
    }
}

fn special_file_allocation(path: &Path, observed: &fs::Metadata) -> Option<u64> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FileCompressionInfo, GetFileInformationByHandleEx, FILE_COMPRESSION_INFO,
        FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    };
    if observed.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return None;
    }
    let file = fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let current = file.metadata().ok()?;
    if !current.is_file()
        || current.file_attributes() != observed.file_attributes()
        || current.len() != observed.len()
        || current.last_write_time() != observed.last_write_time()
    {
        return None;
    }
    let mut info = FILE_COMPRESSION_INFO::default();
    // SAFETY: the open handle and correctly sized output remain live for this call.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileCompressionInfo,
            std::ptr::from_mut(&mut info).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    };
    if ok == 0 {
        return None;
    }
    u64::try_from(info.CompressedFileSize).ok()
}

// A path-based ranking deliberately counts aliases. A cleanup estimate
// must not promise those bytes while any other hard link might survive.
// Reuse the metadata-only observation used by the watcher, never hash data.
#[cfg(test)]
thread_local! { static LINK_CHECKS: std::cell::Cell<usize> = const {std::cell::Cell::new(0)}; }

pub(super) fn exclusive_file(path: &Path, observed: &fs::Metadata) -> bool {
    #[cfg(test)]
    LINK_CHECKS.with(|c| c.set(c.get() + 1));
    crate::fs_safety::physical::capture_managed_observation(path).is_ok_and(|(current, id)| {
        current.is_file()
            && current.file_attributes() == observed.file_attributes()
            && current.len() == observed.len()
            && id.link_count == Some(1)
    })
}

// Selecting a nested folder from the usage breakdown must not turn a
// provider-backed tree into ordinary cleanup candidates.
pub(super) fn inherited_mode(root: &Path) -> Option<bool> {
    let mut measure_only = false;
    for ancestor in root
        .ancestors()
        .skip(1)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let metadata = fs::symlink_metadata(ancestor).ok()?;
        match observation(ancestor, &metadata) {
            Observation::Skip => return None,
            Observation::MeasureOnly => measure_only = true,
            Observation::Ordinary => {}
        }
    }
    Some(measure_only)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    };

    #[test]
    fn only_verified_cloud_files_can_contribute_to_usage() {
        use Observation::*;
        for flag in [
            FILE_ATTRIBUTE_OFFLINE,
            FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
            FILE_ATTRIBUTE_RECALL_ON_OPEN,
        ] {
            for attributes in [flag, flag | FILE_ATTRIBUTE_REPARSE_POINT] {
                assert_eq!(classify(attributes, || panic!("offline probe")), Skip);
            }
        }
        assert_eq!(classify(FILE_ATTRIBUTE_REPARSE_POINT, || false), Skip);
        assert_eq!(classify(FILE_ATTRIBUTE_REPARSE_POINT, || true), MeasureOnly);
        assert_eq!(
            classify(FILE_ATTRIBUTE_COMPRESSED, || panic!("compression probe")),
            Observation::MeasureOnly
        );
        assert_eq!(
            classify(FILE_ATTRIBUTE_SPARSE_FILE, || panic!("sparse probe")),
            MeasureOnly
        );
        assert_eq!(classify(0, || panic!("ordinary probe")), Ordinary);
    }

    #[test]
    fn shared_files_are_ranked_by_path_but_not_offered_for_cleanup() {
        let root = std::env::temp_dir().join(format!("fylura-links-{}", uuid::Uuid::new_v4()));
        let cache = root.join("project/node_modules");
        fs::create_dir_all(&cache).unwrap();
        let source = root.join("source.js");
        fs::write(&source, b"content").unwrap();
        assert!(exclusive_file(
            &source,
            &fs::symlink_metadata(&source).unwrap()
        ));
        fs::hard_link(&source, cache.join("alias.js")).unwrap();
        for n in 0..32 {
            fs::write(root.join(format!("note-{n}.txt")), b"1").unwrap();
        }
        LINK_CHECKS.with(|c| c.set(0));
        let analysis = super::super::analyze_storage_roots(vec![root.clone()], Vec::new()).unwrap();
        // Only the alias under the generated output is a potential cleanup member.
        assert_eq!(LINK_CHECKS.with(|c| c.get()), 1);
        let usage = analysis.usage.unwrap();
        assert_eq!((usage.logical_bytes, usage.file_count), (46, 34));
        assert_eq!(analysis.reclaimable_estimate, 0);
        assert!(analysis.candidates.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn read_only_subtree_counts_bytes_without_authorizing_any_cleanup() {
        use super::super::*;
        let root = std::env::temp_dir().join(format!("fylura-usage-{}", uuid::Uuid::new_v4()));
        let cloud = root.join("cloud");
        let cache = cloud.join("project/node_modules");
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("fixture.js"), b"payload").unwrap();
        let mut context = ScanContext {
            usage: Some(usage::StorageUsage {
                root: root.clone(),
                ..Default::default()
            }),
            scan_roots: HashSet::new(),
            root_contexts: Vec::new(),
            excluded_paths: Vec::new(),
            candidates: Vec::new(),
            denied_paths: Vec::new(),
            warnings: Vec::new(),
            progress: StorageCleanupProgress {
                job_id: "usage".into(),
                scanned_entries: 0,
                current_path: None,
                total_size: 0,
            },
            cancel_flag: None,
            cancelled: false,
            last_emit: Instant::now(),
        };
        let stats = scan_path_stats(&cloud, &mut context, &mut |_| Ok(()), true, false);
        assert_eq!(stats.size, 7);
        let rows = &context.usage.as_ref().unwrap().inspect_only;
        assert_eq!(rows.len(), 1);
        assert_eq!(Path::new(&rows[0].path), cache);
        assert_eq!(rows[0].allocated_bytes, None);
        assert!(stats.has_special_entry);
        let usage = context.usage.as_ref().unwrap();
        assert_eq!(
            (usage.logical_bytes, usage.file_count, usage.directory_count),
            (7, 1, 1)
        );
        assert!(context.candidates.is_empty());
        let mut parent = ScanPathStats {
            has_special_entry: false,
            ..Default::default()
        };
        parent.include(stats);
        assert!(candidate_for_stats(&root.join("node_modules"), true, parent, &context).is_none());
        assert!(context.candidates.is_empty());
        scan_path_stats(&cache, &mut context, &mut |_| Ok(()), false, false);
        assert!(!context.candidates.is_empty());
        fs::remove_dir_all(root).unwrap();
    }
}
