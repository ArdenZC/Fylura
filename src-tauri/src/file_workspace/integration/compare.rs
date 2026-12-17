//! Disposable equality checks for live Browse rows. Neither hashes nor paths cross IPC.
use super::FileWorkspaceRuntime;
use crate::file_workspace::{
    browse::BrowseEntryKind,
    preview::{PreviewOperationContext, PreviewReadAccessError},
    read_gate::VerifiedCopyBounds,
    BrowseEntryRef, EntryRef, PreviewSourceRef,
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

// Registration happens before spawn_blocking, so queued reads are cancellable too.
// The guard owns one slot through completion, cancellation or panic.
static ACTIVE: Mutex<Vec<(String, Arc<AtomicBool>)>> = Mutex::new(Vec::new());
pub(super) struct Comparison {
    id: String,
    cancelled: Arc<AtomicBool>,
}
impl Comparison {
    pub(super) fn start(id: String) -> Option<Self> {
        if id.is_empty() || id.len() > 64 {
            return None;
        }
        let mut active = ACTIVE.lock().ok()?;
        if active.len() >= 2 || active.iter().any(|(key, _)| key == &id) {
            return None;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        active.push((id.clone(), cancelled.clone()));
        Some(Self { id, cancelled })
    }

    pub(super) fn cancel(id: &str) {
        if let Ok(active) = ACTIVE.lock() {
            if let Some((_, flag)) = active.iter().find(|(key, _)| key == id) {
                flag.store(true, Ordering::Release);
            }
        }
    }

    pub(super) fn stopped(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}
impl Drop for Comparison {
    fn drop(&mut self) {
        if let Ok(mut active) = ACTIVE.lock() {
            active.retain(|(id, _)| id != &self.id);
        }
    }
}

pub(crate) const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

impl FileWorkspaceRuntime {
    fn comparison_source(&self, entry: &BrowseEntryRef) -> Option<(PreviewSourceRef, String)> {
        self.ensure_live().ok()?;
        let row = self.inner.browse.resolve_current_entry(entry).ok()?;
        if row.kind != BrowseEntryKind::File {
            return None;
        }
        let source = PreviewSourceRef::from(EntryRef::from(entry.clone()));
        let version = self.inner.read_gate.current_source_version(&source).ok()?;
        Some((source, version))
    }

    pub(super) fn compare_content(
        &self,
        left: &BrowseEntryRef,
        right: &BrowseEntryRef,
        stopped: impl Fn() -> bool,
    ) -> Option<bool> {
        if stopped() {
            return None;
        }
        let deadline = Instant::now() + Duration::from_secs(60);
        // Pin both versions before either read. Browse refs can expire on refresh.
        let a = self.comparison_source(left)?;
        let b = self.comparison_source(right)?;
        let recheck = || {
            [&a, &b].iter().all(|(source, version)| {
                self.inner
                    .read_gate
                    .comparison_access_current(source, version)
            })
        };
        if !recheck() {
            return None;
        }
        let hash = |(source, version): &(PreviewSourceRef, String)| {
            if stopped() {
                return None;
            }
            let context = PreviewOperationContext::for_backend_content_read(
                "browse-compare",
                Self::next_id("compare"),
                version.clone(),
                Default::default(),
                deadline,
            );
            let mut digest = blake3::Hasher::new();
            let checks = std::cell::Cell::new(0_u32);
            self.inner
                .read_gate
                .stream_verified_source_to_writer(
                    source,
                    version,
                    &context,
                    VerifiedCopyBounds {
                        max_total_bytes: MAX_FILE_BYTES,
                        chunk_bytes: 256 * 1024,
                    },
                    || {
                        if stopped() || Instant::now() >= deadline {
                            return Err(PreviewReadAccessError::LeaseInvalid);
                        }
                        // The gate checks the lease both before and after each
                        // 256 KiB chunk. Refresh both ACLs every ~16 MiB.
                        checks.set(checks.get() + 1);
                        if checks.get().is_multiple_of(128) && !recheck() {
                            return Err(PreviewReadAccessError::LeaseInvalid);
                        }
                        // Disposing, refreshing or cancelling either enumeration revokes
                        // its refs. Check without filesystem calls between chunks.
                        for entry in [left, right] {
                            self.inner
                                .browse
                                .resolve_entry_generation(entry)
                                .map_err(|_| PreviewReadAccessError::LeaseInvalid)?;
                        }
                        Ok(())
                    },
                    &mut digest,
                )
                .ok()?;
            Some(digest.finalize())
        };
        let same = hash(&a)? == hash(&b)?;
        if stopped()
            || self.comparison_source(left)? != a
            || self.comparison_source(right)? != b
            || !recheck()
            || stopped()
            || Instant::now() >= deadline
        {
            return None;
        }
        Some(same)
    }
}
