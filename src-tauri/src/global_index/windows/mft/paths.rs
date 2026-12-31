use super::{
    is_ntfs_root_reference, join_windows_path, mft_integrity_error, GlobalIndexError, MftRecord,
    FILE_ATTRIBUTE_DIRECTORY,
};
use std::{
    collections::{HashMap, VecDeque},
    sync::atomic::{AtomicBool, Ordering},
};

// Count and allocation budgets are independent. The estimate includes owned
// strings and headroom for hash buckets, spare vector capacity and queue slots.
// Never evict unresolved facts and then advance the journal over the gap.
const PENDING_LIMIT: usize = 262_144;
const PENDING_BYTES: usize = 96 * 1024 * 1024;
const DIRECTORY_LIMIT: usize = 1_500_000;
const DIRECTORY_BYTES: usize = 256 * 1024 * 1024;

fn pending_cost(r: &MftRecord) -> usize {
    3 * std::mem::size_of::<MftRecord>()
        + r.file_reference.capacity()
        + 2 * r.parent_reference.capacity()
        + r.name.capacity()
        + 128
}

pub(super) struct MftPathResolver {
    root: String,
    directory_paths: HashMap<String, String>,
    pending_by_parent: HashMap<String, Vec<MftRecord>>,
    pub(super) pending_records: usize,
    pending_bytes: usize,
    directory_bytes: usize,
}

impl MftPathResolver {
    pub(super) fn new(root: &str) -> Self {
        Self {
            root: root.to_owned(),
            directory_paths: HashMap::new(),
            pending_by_parent: HashMap::new(),
            pending_records: 0,
            pending_bytes: 0,
            directory_bytes: 0,
        }
    }

    #[cfg(test)]
    pub(super) fn push(&mut self, record: MftRecord) -> Vec<(MftRecord, String)> {
        let mut resolved = Vec::new();
        self.resolve(record, &AtomicBool::new(false), |r, p| {
            resolved.push((r, p));
            Ok(())
        })
        .unwrap();
        resolved
    }
    pub(super) fn resolve(
        &mut self,
        record: MftRecord,
        cancel: &AtomicBool,
        mut emit: impl FnMut(MftRecord, String) -> Result<(), GlobalIndexError>,
    ) -> Result<(), GlobalIndexError> {
        // Most rows have a known parent. Allocate a work queue only if
        // this row actually releases deferred descendants.
        let mut first = Some(record);
        let mut queue = VecDeque::new();
        while let Some(record) = first.take().or_else(|| queue.pop_front()) {
            if cancel.load(Ordering::Acquire) {
                return Err(GlobalIndexError::Paused);
            }
            if record.name.is_empty() {
                continue;
            }
            let is_directory = record.attributes & FILE_ATTRIBUTE_DIRECTORY != 0;
            let is_root_directory = is_directory
                && (is_ntfs_root_reference(&record.file_reference)
                    || record.name == "."
                    || record.parent_reference == record.file_reference);
            let path = if is_root_directory {
                Some(self.root.clone())
            } else if is_ntfs_root_reference(&record.parent_reference) {
                Some(join_windows_path(&self.root, &record.name))
            } else {
                self.directory_paths
                    .get(&record.parent_reference)
                    .map(|parent| join_windows_path(parent, &record.name))
            };
            let Some(path) = path else {
                let cost = pending_cost(&record);
                if self.pending_records >= PENDING_LIMIT
                    || self.pending_bytes.saturating_add(cost) > PENDING_BYTES
                {
                    return Err(mft_integrity_error("MFT unresolved parent budget exceeded"));
                }
                self.pending_bytes += cost;
                self.pending_by_parent
                    .entry(record.parent_reference.clone())
                    .or_default()
                    .push(record);
                self.pending_records = self.pending_records.saturating_add(1);
                continue;
            };

            if !is_directory {
                emit(record, path)?;
                continue;
            }
            let file_reference = record.file_reference.clone();
            if let Some(known) = self.directory_paths.get(&file_reference) {
                if *known != path {
                    return Err(mft_integrity_error(
                        "MFT conflicting directory parent or spelling",
                    ));
                }
            } else {
                let cost = 128 + file_reference.len() + path.len();
                if self.directory_paths.len() >= DIRECTORY_LIMIT
                    || self.directory_bytes.saturating_add(cost) > DIRECTORY_BYTES
                {
                    return Err(mft_integrity_error("MFT directory path budget exceeded"));
                }
                self.directory_bytes += cost;
                self.directory_paths
                    .insert(file_reference.clone(), path.clone());
            }
            emit(record, path)?;
            if let Some(children) = self.pending_by_parent.remove(&file_reference) {
                self.pending_records = self.pending_records.saturating_sub(children.len());
                for child in children {
                    if cancel.load(Ordering::Acquire) {
                        return Err(GlobalIndexError::Paused);
                    }
                    self.pending_bytes -= pending_cost(&child);
                    queue.push_back(child);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(parent: &str, name: &str) -> MftRecord {
        MftRecord {
            file_reference: name.into(),
            parent_reference: parent.into(),
            name: name.into(),
            timestamp: None,
            reason: 0,
            attributes: FILE_ATTRIBUTE_DIRECTORY,
        }
    }
    #[test]
    fn conflicting_directory_spellings_cannot_redirect_subsequent_children() {
        let mut paths = MftPathResolver::new("C:\\");
        let mut folder = entry("0000000000000005", "10");
        folder.name = "Data".into();
        assert_eq!(paths.push(folder.clone()).len(), 1);
        folder.name = "DATA".into();
        assert!(matches!(
            paths.resolve(folder, &AtomicBool::new(false), |_, _| panic!()),
            Err(GlobalIndexError::RebuildRequired(_))
        ));
    }
    #[test]
    fn rejects_over_budget_before_emission_or_checkpoint() {
        for which in 0..3 {
            let mut paths = MftPathResolver::new("C:\\");
            match which {
                0 => paths.pending_records = PENDING_LIMIT,
                1 => paths.pending_bytes = PENDING_BYTES,
                _ => paths.directory_bytes = DIRECTORY_BYTES,
            }
            let parent = if which == 2 {
                "0000000000000005"
            } else {
                "missing"
            };
            assert!(matches!(
                paths.resolve(
                    entry(parent, "10"),
                    &AtomicBool::new(false),
                    |_, _| panic!()
                ),
                Err(GlobalIndexError::RebuildRequired(_))
            ));
        }
    }
    #[test]
    #[ignore = "explicit synthetic 100k cancellation checkpoint measurement"]
    fn profile_100k_mft_release_cancel() {
        let mut paths = MftPathResolver::new("C:\\");
        let cancel = AtomicBool::new(false);
        for i in 0..100_000 {
            let mut child = entry("10", &format!("file{i}"));
            child.attributes = 0;
            paths.resolve(child, &cancel, |_, _| panic!()).unwrap();
        }
        let budget = paths.pending_bytes;
        let mut signalled = None;
        let mut count = 0;
        let result = paths.resolve(entry("0000000000000005", "10"), &cancel, |_, _| {
            count += 1;
            if count == 128 {
                signalled = Some(std::time::Instant::now());
                cancel.store(true, Ordering::Release);
            }
            Ok(())
        });
        let delay = signalled.unwrap().elapsed().as_nanos();
        assert!(matches!(result, Err(GlobalIndexError::Paused)));
        assert_eq!(count, 128);
        println!("mft pending_estimate_bytes={budget} emitted={count} cancel_return_ns={delay}");
    }

    #[test]
    fn releasing_children_refunds_budget_and_observes_cancel_during_fanout() {
        for cancel_now in [true, false] {
            let mut paths = MftPathResolver::new("C:\\");
            for name in ["20", "21", "22"] {
                paths.push(entry("10", name));
            }
            assert!(paths.pending_bytes > 0);
            let cancel = AtomicBool::new(false);
            let mut emitted = 0;
            let result = paths.resolve(entry("0000000000000005", "10"), &cancel, |_, _| {
                emitted += 1;
                cancel.store(cancel_now, Ordering::Release);
                Ok(())
            });
            if cancel_now {
                assert!(matches!(result, Err(GlobalIndexError::Paused)));
                assert_eq!(emitted, 1);
            } else {
                result.unwrap();
                assert_eq!(emitted, 4);
                assert_eq!((paths.pending_bytes, paths.pending_records), (0, 0));
            }
        }
    }
}
