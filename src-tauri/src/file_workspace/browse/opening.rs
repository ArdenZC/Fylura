//! Reserve an open before probing the filesystem. A slow share must not hold the
//! process-wide session table or win a race with a more recent navigation.
use super::*;
use std::sync::atomic::AtomicBool;

#[derive(Debug)]
pub(super) struct PendingOpen {
    pub(super) request_id: String,
    pub(super) path_ref_id: String,
    cancelled: AtomicBool,
}

impl PendingOpen {
    pub(super) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    fn check(&self, session: &BrowseSessionState) -> Result<(), BrowseError> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(BrowseError::Cancelled);
        }
        // Request IDs belong to callers and may be reused. Only the exact
        // reservation is allowed to publish or clear the pending slot.
        if !session
            .opening
            .as_deref()
            .is_some_and(|pending| std::ptr::eq(self, pending))
        {
            return Err(BrowseError::StalePublication);
        }
        Ok(())
    }
}

impl BrowseService {
    pub(super) fn open_enumeration(
        &self,
        session_id: &str,
        request_id: String,
        path_ref: &BrowsePathRef,
        query: BrowseQuerySpecV1,
    ) -> Result<Arc<EnumerationState>, BrowseError> {
        let pending = Arc::new(PendingOpen {
            request_id,
            path_ref_id: path_ref.id.clone(),
            cancelled: AtomicBool::new(false),
        });

        #[cfg(all(test, feature = "performance-test-tauri"))]
        stage_trace::mark(1);
        let (path, expected, snapshot) = {
            let mut sessions = self
                .sessions
                .lock()
                .map_err(|_| BrowseError::StateUnavailable)?;
            #[cfg(all(test, feature = "performance-test-tauri"))]
            stage_trace::mark(2);
            let session = sessions
                .get_mut(session_id)
                .ok_or(BrowseError::SessionNotFound)?;
            let stored = session
                .paths
                .get(&path_ref.id)
                .ok_or(BrowseError::InvalidPathRef)?;
            session.opening = Some(Arc::clone(&pending));
            (
                stored.path.clone(),
                stored.identity.clone(),
                session.selection_snapshot.take(),
            )
        };
        #[cfg(all(test, feature = "performance-test-tauri"))]
        stage_trace::mark(9);
        // Dropping a selection can stop a native watcher.
        drop(snapshot);
        let opened = self.open_directory(session_id, &pending, &path, expected.as_ref());

        #[cfg(all(test, feature = "performance-test-tauri"))]
        stage_trace::mark(1);
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| BrowseError::StateUnavailable)?;
        #[cfg(all(test, feature = "performance-test-tauri"))]
        stage_trace::mark(2);
        let session = sessions.get_mut(session_id).ok_or(BrowseError::Cancelled)?;
        pending.check(session)?;
        session.opening = None;
        // A failed open leaves the previous enumeration and its cursor usable.
        let stored = session
            .paths
            .get_mut(&path_ref.id)
            .ok_or(BrowseError::InvalidPathRef)?;
        let source = opened?;
        stored.pinned = true;

        #[cfg(all(test, feature = "performance-test-tauri"))]
        stage_trace::mark(3);
        let previous = session.active.take();
        if let Some(previous) = &previous {
            invalidate_entries_for_enumeration(session, &previous.identity.enumeration_id);
            previous.cancel(CancelReason::Superseded);
        }
        let snapshot = session.selection_snapshot.take();

        #[cfg(all(test, feature = "performance-test-tauri"))]
        stage_trace::mark(4);
        let enumeration = Arc::new(EnumerationState::new_with_query(
            BrowseEnumerationRef {
                session_id: session_id.to_string(),
                request_id: pending.request_id.clone(),
                enumeration_id: opaque_id(),
            },
            source,
            query,
        ));
        session.active = Some(Arc::clone(&enumeration));
        drop(sessions);
        #[cfg(all(test, feature = "performance-test-tauri"))]
        stage_trace::mark(9);
        drop((previous, snapshot));
        Ok(enumeration)
    }

    fn open_directory(
        &self,
        session_id: &str,
        pending: &PendingOpen,
        path: &Path,
        expected: Option<&PhysicalFileIdentity>,
    ) -> Result<ReadDir, BrowseError> {
        self.verify_session_root(session_id)?;
        validate_directory_path(path)?;
        let expected = expected.ok_or(BrowseError::DirectoryUnavailable)?;
        {
            let sessions = self
                .sessions
                .lock()
                .map_err(|_| BrowseError::StateUnavailable)?;
            pending.check(sessions.get(session_id).ok_or(BrowseError::Cancelled)?)?;
        }
        #[cfg(test)]
        {
            let gate = self.test_open_gate.lock().expect("open gate").take();
            if let Some(gate) = gate {
                gate.pause();
            }
        }
        let source = fs::read_dir(path).map_err(map_directory_error)?;
        let actual = capture_browse_identity(path).map_err(map_browse_identity_error)?;
        if !same_directory_object(expected, &actual) {
            return Err(BrowseError::DirectoryUnavailable);
        }
        Ok(source)
    }
}
