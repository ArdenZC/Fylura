//! Disposable equality checks for live Browse rows. Neither hashes nor paths cross IPC.
use super::FileWorkspaceRuntime;
use crate::file_workspace::{
    browse::BrowseEntryKind,
    preview::{PreviewOperationContext, PreviewReadAccessError},
    read_gate::VerifiedCopyBounds,
    BrowseEntryRef, EntryRef, PreviewSourceRef,
};
use std::time::{Duration, Instant};

pub(super) const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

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
    ) -> Option<bool> {
        let deadline = Instant::now() + Duration::from_secs(10);
        // Pin both versions before either read. Browse refs can expire on refresh.
        let a = self.comparison_source(left)?;
        let b = self.comparison_source(right)?;
        let hash = |(source, version): &(PreviewSourceRef, String)| {
            let context = PreviewOperationContext::for_backend_content_read(
                "browse-compare",
                Self::next_id("compare"),
                version.clone(),
                Default::default(),
                deadline,
            );
            let mut digest = blake3::Hasher::new();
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
        if self.comparison_source(left)? != a
            || self.comparison_source(right)? != b
            || Instant::now() >= deadline
        {
            return None;
        }
        Some(same)
    }
}
