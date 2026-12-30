//! Windows storage observations do not confer cleanup or content access.
use crate::platform::windows::cloud_metadata;
use std::{fs, os::windows::fs::MetadataExt, path::Path};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SPARSE_FILE,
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
    if attributes & FILE_ATTRIBUTE_SPARSE_FILE != 0 {
        return Observation::MeasureOnly;
    }
    Observation::Ordinary
}

pub(super) fn observation(path: &Path, metadata: &fs::Metadata) -> Observation {
    classify(metadata.file_attributes(), || {
        cloud_metadata::local_cloud_entry(path, metadata.is_dir())
    })
}

// A path-based ranking deliberately counts aliases. A cleanup estimate
// must not promise those bytes while any other hard link might survive.
// Reuse the metadata-only observation used by the watcher, never hash data.
pub(super) fn exclusive_file(path: &Path, observed: &fs::Metadata) -> bool {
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
        let analysis = super::super::analyze_storage_roots(vec![root.clone()], Vec::new()).unwrap();
        let usage = analysis.usage.unwrap();
        assert_eq!((usage.logical_bytes, usage.file_count), (14, 2));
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
        let stats = scan_path_stats(&cloud, &mut context, &mut |_| Ok(()), true);
        assert_eq!(stats.size, 7);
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
        maybe_record_candidate(&root.join("node_modules"), true, parent, &mut context);
        assert!(context.candidates.is_empty());
        scan_path_stats(&cache, &mut context, &mut |_| Ok(()), false);
        assert!(!context.candidates.is_empty());
        fs::remove_dir_all(root).unwrap();
    }
}
