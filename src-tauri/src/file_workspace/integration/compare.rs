//! Disposable equality checks for live Browse rows. Neither hashes nor paths cross IPC.
use super::FileWorkspaceRuntime;
use crate::file_ops::manual_transfer::BasketEntryDto;
use crate::file_workspace::{
    browse::BrowseEntryKind,
    preview::{PreviewOperationContext, PreviewReadAccessError},
    read_gate::{
        MaterializationReadGate, ReadGateConfig, ReadGateSourceResolver, ResolvedContentSource,
        SourceResolutionError, VerifiedCopyBounds,
    },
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
struct Comparisons {
    running: Vec<(String, Arc<AtomicBool>)>,
    cancelled: crate::file_ops::CancelledOwners,
}
static ACTIVE: Mutex<Comparisons> = Mutex::new(Comparisons {
    running: Vec::new(),
    cancelled: crate::file_ops::CancelledOwners::new(),
});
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
        if active.cancelled.contains(&id)
            || active.running.len() >= 2
            || active.running.iter().any(|(key, _)| key == &id)
        {
            return None;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        active.running.push((id.clone(), cancelled.clone()));
        Some(Self { id, cancelled })
    }

    pub(super) fn cancel(id: &str) {
        if let Ok(mut active) = ACTIVE.lock() {
            active.cancelled.record(id);
            if let Some((_, flag)) = active.running.iter().find(|(key, _)| key == id) {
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
            active.running.retain(|(id, _)| id != &self.id);
        }
    }
}

pub(crate) const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

// Private to a single comparison. Only rows re-read from the basket can
// populate the resolver. Its ephemeral refs are never exported to Browse.
struct BasketPair {
    session: String,
    rows: [BasketEntryDto; 2],
}
impl ReadGateSourceResolver for BasketPair {
    fn resolve_source(
        &self,
        source: &PreviewSourceRef,
    ) -> Result<ResolvedContentSource, SourceResolutionError> {
        if let PreviewSourceRef::Ephemeral {
            browse_session_id,
            entry_id,
        } = source
        {
            if browse_session_id == &self.session {
                if let Some(row) = self.rows.iter().find(|row| &row.id == entry_id) {
                    return Ok(ResolvedContentSource::from_backend_path(
                        row.path.clone().into(),
                    ));
                }
            }
        }
        Err(SourceResolutionError::Unavailable)
    }
}

type Pinned = (PreviewSourceRef, String);

impl FileWorkspaceRuntime {
    fn basket_pair(&self, ids: &[String; 2]) -> Option<[BasketEntryDto; 2]> {
        if ids[0] == ids[1] {
            return None;
        }
        let rows = self.selected_basket_rows(ids).ok()?;
        if rows.len() != 2
            || !rows.iter().zip(ids).all(|(row, id)| {
                &row.id == id
                    && !row.is_directory
                    && row.status == "available"
                    && row.expected_object.is_some()
            })
        {
            return None;
        }
        rows.try_into().ok()
    }

    pub(super) fn compare_basket(
        &self,
        ids: &[String; 2],
        stopped: impl Fn() -> bool,
    ) -> Option<bool> {
        if stopped() {
            return None;
        }
        let deadline = Instant::now() + Duration::from_secs(60);
        let pair = Arc::new(BasketPair {
            session: Self::next_id("basket-compare"),
            rows: self.basket_pair(ids)?,
        });
        let gate =
            MaterializationReadGate::new(Arc::clone(&pair), ReadGateConfig::default()).ok()?;
        let pin = |row: &BasketEntryDto| {
            let (volume, object, modified) = row.expected_object.as_ref()?;
            let source = PreviewSourceRef::Ephemeral {
                browse_session_id: pair.session.clone(),
                entry_id: row.id.clone(),
            };
            let version = gate.comparison_version(&source, |identity| {
                identity.platform_volume_id.as_ref() == Some(volume)
                    && identity.platform_file_id.as_ref() == Some(object)
                    && Some(identity.size) == row.size
                    && identity.modified_ns.map(i128::from) == *modified
            })?;
            Some((source, version))
        };
        let pins = [pin(&pair.rows[0])?, pin(&pair.rows[1])?];
        let result = Self::compare_pinned(&gate, &pins, deadline, || {
            stopped() || self.ensure_live().is_err()
        })?;
        let current = self.basket_pair(ids)?;
        (current.iter().zip(&pair.rows).all(|(now, old)| {
            now.path == old.path
                && now.expected_object == old.expected_object
                && now.size == old.size
        }) && !stopped()
            && Instant::now() < deadline)
            .then_some(result)
    }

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
        let pins = [a, b];
        let invalid = || {
            stopped()
                || [left, right]
                    .iter()
                    .any(|entry| self.inner.browse.resolve_entry_generation(entry).is_err())
        };
        let same = Self::compare_pinned(&self.inner.read_gate, &pins, deadline, invalid)?;
        (self.comparison_source(left)? == pins[0]
            && self.comparison_source(right)? == pins[1]
            && !invalid()
            && Instant::now() < deadline)
            .then_some(same)
    }

    fn compare_pinned(
        gate: &MaterializationReadGate,
        pins: &[Pinned; 2],
        deadline: Instant,
        stopped: impl Fn() -> bool,
    ) -> Option<bool> {
        let recheck = || {
            pins.iter()
                .all(|(source, version)| gate.comparison_access_current(source, version))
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
            gate.stream_verified_source_to_writer(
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
                    Ok(())
                },
                &mut digest,
            )
            .ok()?;
            Some(digest.finalize())
        };
        let same = hash(&pins[0])? == hash(&pins[1])?;
        if stopped() || !recheck() || stopped() || Instant::now() >= deadline {
            return None;
        }
        Some(same)
    }
}

#[test]
fn comparison_cancel_before_admission_cannot_be_lost() {
    Comparison::cancel("compare-before-admit");
    assert!(Comparison::start("compare-before-admit".into()).is_none());
}
