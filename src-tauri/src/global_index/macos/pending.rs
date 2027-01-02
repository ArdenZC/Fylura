//! Bounded Spotlight updates. Only one coordinator drains a source at a time.
//! Watchers may enqueue new changes while a batch is being written.
use crate::global_index::{
    coordinator::GlobalIndexError,
    models::{normalize_path, GlobalEntryInput},
};
use std::collections::{HashMap, HashSet};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

pub(crate) const MAX_PENDING_SPOTLIGHT_ENTRIES: usize = 4096;

// A removal hint is not an inventory. If a path was not retained the
// callback requests reconciliation instead of guessing which row to retire.
const MAX_KNOWN_ENTRIES: usize = 131_072;
const MAX_KNOWN_TEXT_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Default)]
pub(super) struct KnownEntries {
    entry_id_by_path: HashMap<Arc<str>, Arc<str>>,
    path_by_entry_id: HashMap<Arc<str>, Arc<str>>,
    text_bytes: usize,
}

impl KnownEntries {
    pub(super) fn upsert(&mut self, entry: &GlobalEntryInput) {
        self.insert(
            normalize_path(&entry.path),
            entry.entry_id(),
            MAX_KNOWN_ENTRIES,
            MAX_KNOWN_TEXT_BYTES,
        );
    }

    fn insert(&mut self, path: String, id: String, rows: usize, bytes: usize) {
        if let Some(previous) = self.entry_id_by_path.get(path.as_str()).cloned() {
            if previous.as_ref() == id {
                return;
            }
            self.forget_entry_id(&previous);
        }
        // Invalidate both former bindings even when the new spelling is
        // too long to cache. A delayed removal must never target a rename.
        self.forget_entry_id(&id);
        let next = self
            .text_bytes
            .saturating_add(path.len())
            .saturating_add(id.len());
        if next > bytes || self.entry_id_by_path.len() >= rows {
            return;
        }
        let path: Arc<str> = path.into();
        let id: Arc<str> = id.into();
        self.entry_id_by_path.insert(path.clone(), id.clone());
        self.path_by_entry_id.insert(id, path);
        self.text_bytes = next;
    }

    pub(super) fn current_entry_id_for_path(&self, path: &str) -> Option<String> {
        self.entry_id_by_path
            .get(normalize_path(path).as_str())
            .map(ToString::to_string)
    }

    pub(super) fn forget_entry_id(&mut self, entry_id: &str) {
        if let Some(path) = self.path_by_entry_id.remove(entry_id) {
            self.entry_id_by_path.remove(&path);
            self.text_bytes -= path.len() + entry_id.len();
        }
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    #[cfg(test)]
    fn path_for_entry_id(&self, entry_id: &str) -> Option<&str> {
        self.path_by_entry_id.get(entry_id).map(AsRef::as_ref)
    }

    #[cfg(test)]
    pub(super) fn counts(&self) -> (usize, usize) {
        (self.entry_id_by_path.len(), self.path_by_entry_id.len())
    }
}

// Bound native enumeration before allocating callback vectors. The queue
// independently accounts for distinct identities across callbacks.
pub(super) fn reserve_callback_items(remaining: &mut usize, count: usize) -> bool {
    match remaining.checked_sub(count) {
        Some(left) => {
            *remaining = left;
            true
        }
        None => false,
    }
}

#[derive(Default)]
pub(crate) struct PendingUpdates {
    pub upserts: HashMap<String, GlobalEntryInput>,
    pub stale_entry_ids: HashSet<String>,
    pub full_reconcile: bool,
    pub last_event_id: Option<u64>,
    pub last_error: Option<String>,
}

pub(super) enum PendingChange<'a> {
    Reconcile,
    Stale(&'a str),
    Upsert(&'a [GlobalEntryInput]),
    Checkpoint(u64),
}

impl PendingUpdates {
    pub(crate) fn append_incremental(
        &mut self,
        entries: Vec<GlobalEntryInput>,
        stale_entry_ids: Vec<String>,
        full_reconcile: bool,
    ) {
        if full_reconcile {
            self.full_reconcile = true;
        }
        if self.full_reconcile {
            self.upserts.clear();
            self.stale_entry_ids.clear();
            return;
        }
        // A rename can report the old path as removed and the new path
        // as added in one Spotlight callback. Only that callback's live
        // identity wins. A removal in a later callback must still win.
        // The live set cannot exceed the admission limit below. A callback
        // may contain far more removals, so consume those without copying.
        let mut live = HashSet::new();
        for entry in entries {
            let entry_id = entry.entry_id();
            if !self.upserts.contains_key(&entry_id)
                && !self.stale_entry_ids.contains(&entry_id)
                && self.unique_pending_identities() >= MAX_PENDING_SPOTLIGHT_ENTRIES
            {
                self.clear_incremental_and_reconcile();
                return;
            }
            self.stale_entry_ids.remove(&entry_id);
            if !stale_entry_ids.is_empty() {
                live.insert(entry_id.clone());
            }
            self.upserts.insert(entry_id, entry);
        }
        for entry_id in stale_entry_ids {
            if live.contains(&entry_id) {
                continue;
            }
            if !self.upserts.contains_key(&entry_id)
                && !self.stale_entry_ids.contains(&entry_id)
                && self.unique_pending_identities() >= MAX_PENDING_SPOTLIGHT_ENTRIES
            {
                self.clear_incremental_and_reconcile();
                return;
            }
            self.upserts.remove(&entry_id);
            self.stale_entry_ids.insert(entry_id);
        }
    }

    pub(super) fn unique_pending_identities(&self) -> usize {
        self.upserts
            .len()
            .saturating_add(self.stale_entry_ids.len())
    }

    fn clear_incremental_and_reconcile(&mut self) {
        self.upserts.clear();
        self.stale_entry_ids.clear();
        self.full_reconcile = true;
    }

    fn take_upserts(&mut self) -> Vec<GlobalEntryInput> {
        let mut entries = std::mem::take(&mut self.upserts)
            .into_values()
            .collect::<Vec<_>>();
        entries.sort_by_cached_key(|entry| entry.entry_id());
        entries
    }

    pub(super) fn take(queue: &Mutex<Self>) -> Result<Self, String> {
        let mut pending = queue
            .lock()
            .map_err(|_| "macOS native index update lock poisoned".to_string())?;
        // Reporting a watcher error must not consume its data or checkpoint.
        if let Some(error) = pending.last_error.take() {
            return Err(error);
        }
        Ok(std::mem::take(&mut *pending))
    }

    pub(super) fn apply(
        mut self,
        queue: &Mutex<Self>,
        baseline_established: &AtomicBool,
        stopped: &AtomicBool,
        mut write: impl FnMut(PendingChange<'_>) -> Result<(), GlobalIndexError>,
    ) -> Result<(), GlobalIndexError> {
        // On process restart there is no in-memory queue. The provider always
        // starts with no baseline and re-queries Spotlight before advancing
        // the durable FSEvents cursor.
        let reconcile = self.full_reconcile || !baseline_established.load(Ordering::Acquire);
        let mut entries = Vec::new();
        let mut written = 0;
        let result = (|| {
            if reconcile {
                baseline_established.store(false, Ordering::Release);
                write(PendingChange::Reconcile)?;
            } else {
                let ids = std::mem::take(&mut self.stale_entry_ids);
                let mut ids = ids.into_iter();
                while let Some(id) = ids.next() {
                    if let Err(error) = write(PendingChange::Stale(&id)) {
                        self.stale_entry_ids.insert(id);
                        self.stale_entry_ids.extend(ids);
                        return Err(error);
                    }
                }
                entries = self.take_upserts();
                for batch in entries.chunks(512) {
                    write(PendingChange::Upsert(batch))?;
                    written += batch.len();
                }
            }
            if let Some(id) = self.last_event_id {
                write(PendingChange::Checkpoint(id))?;
            }
            Ok(())
        })();

        if result.is_err() {
            // Nothing was acknowledged beyond the successful batch boundary.
            // Reapply newer watcher events last so a newer delete, rename or
            // overflow wins. Never resurrect work for a stopped source.
            if reconcile {
                self.clear_incremental_and_reconcile();
            } else {
                self.upserts.extend(
                    entries
                        .into_iter()
                        .skip(written)
                        .map(|row| (row.entry_id(), row)),
                );
            }
            let mut newer = queue
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !stopped.load(Ordering::Acquire) {
                self.last_event_id = newer.last_event_id.or(self.last_event_id);
                self.last_error = newer.last_error.take();
                self.append_incremental(
                    newer.upserts.drain().map(|(_, row)| row).collect(),
                    newer.stale_entry_ids.drain().collect(),
                    newer.full_reconcile,
                );
                *newer = self;
            }
        } else if reconcile && !stopped.load(Ordering::Acquire) {
            baseline_established.store(true, Ordering::Release);
        }
        result
    }
}

#[cfg(test)]
pub(super) fn input(index: usize) -> GlobalEntryInput {
    GlobalEntryInput {
        volume_id: "volume".to_string(),
        platform_file_id: format!("mac:dev:1:ino:{index}"),
        parent_platform_file_id: "mac:dev:1:ino:1".to_string(),
        name: format!("file-{index}.txt"),
        path: format!("/tmp/file-{index}.txt"),
        extension: "txt".to_string(),
        is_directory: false,
        size: 1,
        created_at_fs: None,
        modified_at_fs: None,
        file_attributes: 0,
        is_hidden: false,
        is_system: false,
        source_provider: crate::global_index::models::PROVIDER_MACOS_SPOTLIGHT.to_string(),
        last_seen_at: index as i64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::DbError;
    use rusqlite::Connection;

    #[test]
    fn hard_links_have_independent_path_rows_and_one_physical_identity() {
        let mut known = KnownEntries::default();
        let mut one = input(7);
        one.file_attributes |= crate::global_index::models::MACOS_FILE_ATTRIBUTE_HARD_LINK;
        let mut two = one.clone();
        two.path = "/tmp/second.txt".into();
        two.name = "second.txt".into();
        assert_eq!(one.platform_file_id, two.platform_file_id);
        assert_ne!(one.entry_id(), two.entry_id());
        known.upsert(&one);
        known.upsert(&two);
        let mut queue = PendingUpdates::default();
        queue.append_incremental(vec![one.clone(), two.clone()], vec![], false);
        assert_eq!(queue.upserts.len(), 2);
        let removed = known.current_entry_id_for_path(&one.path).unwrap();
        queue.append_incremental(vec![], vec![removed.clone()], false);
        known.forget_entry_id(&removed);
        assert_eq!(
            known.current_entry_id_for_path(&two.path),
            Some(two.entry_id())
        );
        assert_eq!(queue.upserts.len(), 1);
        assert!(queue.upserts.contains_key(&two.entry_id()));
    }

    #[test]
    fn known_entries_is_bidirectional_and_delayed_old_remove_is_ignored() {
        let mut known = KnownEntries::default();
        let old = input(11);
        let mut renamed = old.clone();
        renamed.path = "/tmp/renamed-file.txt".to_string();

        known.upsert(&old);
        assert_eq!(
            known.current_entry_id_for_path(&old.path),
            Some(old.entry_id())
        );
        assert_eq!(
            known.path_for_entry_id(&old.entry_id()),
            Some(old.path.as_str())
        );

        known.upsert(&renamed);
        assert_eq!(known.current_entry_id_for_path(&old.path), None);
        assert_eq!(
            known.current_entry_id_for_path(&renamed.path),
            Some(renamed.entry_id())
        );
        assert_eq!(
            known.path_for_entry_id(&renamed.entry_id()),
            Some(renamed.path.as_str())
        );

        // A delayed remove for the old path must resolve through the old path
        // first. The physical identity is still current at the renamed path,
        // so forgetting that identity directly would incorrectly delete the
        // live entry.
        if let Some(entry_id) = known.current_entry_id_for_path(&old.path) {
            known.forget_entry_id(&entry_id);
        }
        assert_eq!(
            known.current_entry_id_for_path(&renamed.path),
            Some(renamed.entry_id())
        );
        known.forget_entry_id(&renamed.entry_id());
        assert_eq!(known.current_entry_id_for_path(&renamed.path), None);
    }

    #[test]
    fn known_entries_removes_previous_identity_when_a_path_is_reused() {
        let mut known = KnownEntries::default();
        let first = input(21);
        let mut second = input(22);
        second.path = first.path.clone();

        known.upsert(&first);
        known.upsert(&second);

        assert_eq!(
            known.current_entry_id_for_path(&first.path),
            Some(second.entry_id())
        );
        assert_eq!(known.path_for_entry_id(&first.entry_id()), None);
        assert_eq!(
            known.path_for_entry_id(&second.entry_id()),
            Some(second.path.as_str())
        );
    }

    #[test]
    fn known_entries_multiple_renames_leave_only_the_current_path() {
        let mut known = KnownEntries::default();
        let mut entry = input(31);
        let paths = [
            "/tmp/rename-a.txt",
            "/tmp/rename-b.txt",
            "/tmp/rename-c.txt",
            "/tmp/rename-d.txt",
        ];
        let mut previous = entry.path.clone();
        for path in paths {
            entry.path = path.to_string();
            known.upsert(&entry);
            assert_eq!(known.current_entry_id_for_path(&previous), None);
            assert_eq!(
                known.current_entry_id_for_path(&entry.path),
                Some(entry.entry_id())
            );
            previous = entry.path.clone();
        }
        known.forget_entry_id(&entry.entry_id());
        for path in paths {
            assert_eq!(known.current_entry_id_for_path(path), None);
        }
    }

    #[test]
    fn oversized_rename_drops_the_old_hint_and_cache_clear_releases_buckets() {
        let mut known = KnownEntries::default();
        known.insert("/a".into(), "1".into(), 1, 4);
        known.insert("/b".into(), "2".into(), 1, 4);
        assert_eq!(known.counts(), (1, 1));
        assert_eq!(known.current_entry_id_for_path("/b"), None);
        known.insert("/long".into(), "1".into(), 1, 4);
        assert_eq!(known.current_entry_id_for_path("/a"), None);
        assert_eq!(known.text_bytes, 0);
        known.insert("/b".into(), "2".into(), 1, 4);
        known.clear();
        assert_eq!(known.counts(), (0, 0));
        assert_eq!(known.entry_id_by_path.capacity(), 0);
        assert_eq!(known.path_by_entry_id.capacity(), 0);
        assert_eq!(known.text_bytes, 0);
    }

    #[test]
    fn added_changed_removed_share_one_callback_budget() {
        let mut remaining = MAX_PENDING_SPOTLIGHT_ENTRIES;
        assert!(reserve_callback_items(&mut remaining, 2047));
        assert!(reserve_callback_items(&mut remaining, 2049));
        assert!(!reserve_callback_items(&mut remaining, 1));
        assert!(!reserve_callback_items(&mut remaining, usize::MAX));
    }

    #[test]
    fn spotlight_large_removal_callback_counts_distinct_objects_and_precedes_later_deletes() {
        let mut pending = PendingUpdates::default();
        let item = input(17);
        let id = item.entry_id();
        pending.append_incremental(
            vec![item],
            vec![id.clone(); MAX_PENDING_SPOTLIGHT_ENTRIES * 2],
            false,
        );
        assert!(!pending.full_reconcile);
        assert!(pending.upserts.contains_key(&id));
        pending.append_incremental(Vec::new(), vec![id.clone()], false);
        assert!(pending.stale_entry_ids.contains(&id));
        pending.append_incremental(
            Vec::new(),
            (0..MAX_PENDING_SPOTLIGHT_ENTRIES)
                .map(|n| format!("removed-{n}"))
                .collect(),
            false,
        );
        assert!(pending.full_reconcile);
        assert_eq!(pending.unique_pending_identities(), 0);
    }

    #[test]
    fn simultaneous_rename_keeps_the_live_path_but_later_delete_wins() {
        let mut pending = PendingUpdates::default();
        let mut renamed = input(7);
        let id = renamed.entry_id();
        renamed.path = "/tmp/new-name.txt".to_owned();
        pending.append_incremental(vec![renamed.clone()], vec![id.clone()], false);
        assert_eq!(pending.upserts[&id].path, renamed.path);
        assert!(pending.stale_entry_ids.is_empty());
        pending.append_incremental(vec![], vec![id.clone()], false);
        assert!(pending.upserts.is_empty());
        assert!(pending.stale_entry_ids.contains(&id));
    }

    #[test]
    fn failed_second_batch_replays_remaining_rows_or_reconciles_on_restart() {
        for restart in [false, true] {
            let mut db = Connection::open_in_memory().unwrap();
            db.execute_batch(
                "CREATE TABLE entries(id TEXT PRIMARY KEY);
                 CREATE TRIGGER fail_second_batch BEFORE INSERT ON entries
                 WHEN (SELECT COUNT(*) FROM entries) >= 512
                 BEGIN SELECT RAISE(ABORT, 'injected second batch error'); END;",
            )
            .unwrap();
            let rows = (0..1025).map(input).collect::<Vec<_>>();
            let queue = Mutex::new(PendingUpdates::default());
            queue
                .lock()
                .unwrap()
                .append_incremental(rows.clone(), vec![], false);
            queue.lock().unwrap().last_event_id = Some(42);
            let baseline = AtomicBool::new(true);
            let stopped = AtomicBool::new(false);
            let mut checkpoint = 41;
            let mut persist = |db: &mut Connection, change: PendingChange<'_>| {
                let batch = match change {
                    PendingChange::Upsert(batch) => batch,
                    PendingChange::Reconcile => {
                        db.execute("DELETE FROM entries", [])
                            .map_err(DbError::from)?;
                        rows.as_slice()
                    }
                    PendingChange::Stale(_) => unreachable!(),
                    PendingChange::Checkpoint(id) => {
                        checkpoint = id;
                        return Ok(());
                    }
                };
                let tx = db.transaction().map_err(DbError::from)?;
                for row in batch {
                    tx.execute("INSERT INTO entries VALUES (?)", [row.entry_id()])
                        .map_err(DbError::from)?;
                }
                tx.commit().map_err(DbError::from)?;
                Ok(())
            };
            let failed = PendingUpdates::take(&queue).unwrap().apply(
                &queue,
                &baseline,
                &stopped,
                |change| {
                    assert!(
                        queue.try_lock().is_ok(),
                        "writers cannot hold the watcher lock"
                    );
                    assert!(matches!(change, PendingChange::Upsert(_)));
                    persist(&mut db, change)
                },
            );
            assert!(matches!(
                failed,
                Err(GlobalIndexError::Database(DbError::Sqlite(_)))
            ));
            assert_eq!(queue.lock().unwrap().upserts.len(), 513);
            assert_eq!(queue.lock().unwrap().last_event_id, Some(42));
            db.execute_batch("DROP TRIGGER fail_second_batch").unwrap();
            if restart {
                // No in-memory state survives a process restart. A subsequent
                // event can only advance the cursor after a fresh inventory.
                *queue.lock().unwrap() = PendingUpdates {
                    last_event_id: Some(43),
                    ..PendingUpdates::default()
                };
                baseline.store(false, Ordering::Release);
            }
            let mut reconciled = false;
            PendingUpdates::take(&queue)
                .unwrap()
                .apply(&queue, &baseline, &stopped, |change| {
                    reconciled |= matches!(change, PendingChange::Reconcile);
                    persist(&mut db, change)
                })
                .unwrap();
            assert_eq!(reconciled, restart);
            assert_eq!(checkpoint, if restart { 43 } else { 42 });
            assert!(baseline.load(Ordering::Acquire));
            let actual = db
                .prepare("SELECT id FROM entries")
                .unwrap()
                .query_map([], |row| row.get::<_, String>(0))
                .unwrap()
                .collect::<Result<HashSet<_>, _>>()
                .unwrap();
            assert_eq!(
                actual,
                rows.iter().map(GlobalEntryInput::entry_id).collect()
            );
        }
    }

    #[test]
    fn watcher_error_and_failed_delete_preserve_newer_updates_and_checkpoint() {
        let queue = Mutex::new(PendingUpdates::default());
        let baseline = AtomicBool::new(true);
        let stopped = AtomicBool::new(false);
        {
            let mut pending = queue.lock().unwrap();
            pending.append_incremental(vec![input(1)], vec![input(2).entry_id()], false);
            pending.last_error = Some("watcher unavailable".into());
            pending.last_event_id = Some(12);
        }
        assert!(PendingUpdates::take(&queue).is_err());
        PendingUpdates::take(&queue)
            .unwrap()
            .apply(&queue, &baseline, &stopped, |change| {
                let PendingChange::Stale(id) = change else {
                    panic!("expected deletion")
                };
                assert_eq!(id, input(2).entry_id());
                let mut newer = queue.lock().unwrap();
                newer.append_incremental(vec![input(2)], vec![input(1).entry_id()], false);
                newer.last_event_id = Some(13);
                Err(GlobalIndexError::DatabaseBusy("injected".into()))
            })
            .unwrap_err();
        let retry = PendingUpdates::take(&queue).unwrap();
        assert!(retry.upserts.contains_key(&input(2).entry_id()));
        assert!(retry.stale_entry_ids.contains(&input(1).entry_id()));
        assert_eq!(retry.unique_pending_identities(), 2);
        retry
            .apply(&queue, &baseline, &stopped, |change| {
                if let PendingChange::Checkpoint(id) = change {
                    assert_eq!(id, 13);
                    return Err(GlobalIndexError::Paused);
                }
                Ok(())
            })
            .unwrap_err();
        let retry = PendingUpdates::take(&queue).unwrap();
        assert_eq!(retry.last_event_id, Some(13));
        assert_eq!(retry.unique_pending_identities(), 0);
    }

    #[test]
    fn failed_full_reconcile_survives_until_success_but_not_source_revocation() {
        let queue = Mutex::new(PendingUpdates::default());
        let stopped = AtomicBool::new(false);
        let baseline = AtomicBool::new(true);
        queue.lock().unwrap().full_reconcile = true;
        for revoke in [false, true] {
            PendingUpdates::take(&queue)
                .unwrap()
                .apply(&queue, &baseline, &stopped, |change| {
                    assert!(matches!(change, PendingChange::Reconcile));
                    stopped.store(revoke, Ordering::Release);
                    Err(GlobalIndexError::Paused)
                })
                .unwrap_err();
            assert_eq!(queue.lock().unwrap().full_reconcile, !revoke);
            assert!(!baseline.load(Ordering::Acquire));
        }
    }
}
