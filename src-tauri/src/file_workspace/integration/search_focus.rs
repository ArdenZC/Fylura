//! A search navigation may use the admission page or immediately replace it
//! with the pane's retained sort. Only that enumeration can continue the lookup.
use super::{
    types::{
        BrowseOpenResponse, BrowsePageDto, BrowseSearchFocus as Focus,
        BrowseStartEnumerationRequest,
    },
    FileWorkspaceRuntime,
};
use crate::{
    file_workspace::browse::{BrowseEntryKind, BrowsePage, BrowseQuerySpecV1},
    fs_safety::{capture_source_object_identity, PhysicalFileIdentity},
    global_index::commands::revalidated_global_entry,
};
use std::path::PathBuf;

pub(super) struct SearchHandoff {
    target: SearchTarget,
    enumeration_id: String,
    admission: bool,
    pending: bool,
}

pub(super) struct SearchTarget {
    pub(super) path: PathBuf,
    id: String,
    native_id: String,
    evidence: PhysicalFileIdentity,
    kind: BrowseEntryKind,
    filtered: bool,
}

impl SearchTarget {
    pub(super) fn capture(runtime: &FileWorkspaceRuntime, id: &str) -> Result<Self, String> {
        let entry = revalidated_global_entry(&runtime.inner.database, id)?;
        let path = PathBuf::from(entry.path);
        let evidence = capture_source_object_identity(&path)
            .map_err(|_| "global_search_result_identity_changed".to_string())?;
        Ok(Self {
            path,
            id: id.to_owned(),
            native_id: entry.platform_file_id,
            evidence,
            kind: if entry.is_directory {
                BrowseEntryKind::Directory
            } else {
                BrowseEntryKind::File
            },
            filtered: false,
        })
    }

    fn revalidate(&self, runtime: &FileWorkspaceRuntime) -> Result<(), String> {
        let current = Self::capture(runtime, &self.id)?;
        if current.path != self.path
            || current.native_id != self.native_id
            || current.evidence.physical_key.is_none()
            || current.evidence != self.evidence
        {
            return Err("global_search_result_identity_changed".into());
        }
        Ok(())
    }

    fn name(&self) -> &str {
        self.path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
    }

    fn locate(
        &self,
        runtime: &FileWorkspaceRuntime,
        page: &BrowsePage,
        admission: bool,
    ) -> Result<Focus, String> {
        // Name is a cheap negative filter only. A positive result always needs
        // current Global Index access, physical identity and a live Browse ref.
        let candidate = page.entries.iter().find(|entry| entry.name == self.name());
        if admission || candidate.is_some() || self.filtered || page.next_cursor.is_none() {
            self.revalidate(runtime)?;
        }
        if self.native_id.starts_with("path:") {
            return Ok(Focus::Unverified);
        }
        if self.filtered {
            return Ok(Focus::Filtered);
        }
        let Some(entry) = candidate else {
            return Ok(if page.next_cursor.is_some() {
                Focus::Pending
            } else {
                Focus::Unavailable
            });
        };
        let resolved = runtime
            .inner
            .browse
            .resolve_current_entry(&entry.entry_ref)
            .map_err(|_| "global_search_result_unavailable".to_string())?;
        if resolved.path != self.path
            || resolved.kind != self.kind
            || capture_source_object_identity(&resolved.path).ok().as_ref() != Some(&self.evidence)
        {
            return Err("global_search_result_identity_changed".into());
        }
        Ok(Focus::Found {
            entry_ref: entry.entry_ref.clone(),
        })
    }
}

impl FileWorkspaceRuntime {
    pub(super) fn admit_search_target(
        &self,
        response: &mut BrowseOpenResponse,
        page: BrowsePage,
        target: SearchTarget,
    ) -> Result<(), String> {
        let focus = target.locate(self, &page, true)?;
        if let Focus::Found { entry_ref } = &focus {
            response.focus_entry_ref = Some(entry_ref.clone());
        }
        response.initial_page = Some(self.publish_search_page(page, target, focus, true));
        Ok(())
    }

    pub(super) fn take_search_restart(
        &self,
        request: &BrowseStartEnumerationRequest,
    ) -> Option<SearchTarget> {
        let mut sessions = self.inner.sessions.lock().ok()?;
        let session = sessions.get_mut(&request.session_id)?;
        let handoff = session.search_handoff.take()?;
        if !handoff.admission
            || request.path_ref != session.info.root_path_ref
            || request.query == BrowseQuerySpecV1::default()
        {
            return None;
        }
        drop(sessions);
        let mut target = handoff.target;
        target.filtered = !request
            .query
            .clone()
            .normalized()
            .ok()?
            .matches_name_and_kind(target.name(), target.kind);
        Some(target)
    }

    pub(super) fn take_search_continuation(&self, page: &BrowsePage) -> Option<SearchTarget> {
        let mut sessions = self.inner.sessions.lock().ok()?;
        let slot = &mut sessions.get_mut(&page.session_id)?.search_handoff;
        if slot.as_ref()?.enumeration_id != page.enumeration_id {
            return None;
        }
        slot.take()
            .filter(|handoff| handoff.pending)
            .map(|handoff| handoff.target)
    }

    pub(super) fn search_page(
        &self,
        page: BrowsePage,
        target: Option<SearchTarget>,
    ) -> BrowsePageDto {
        let Some(target) = target else {
            return BrowsePageDto::from_internal(page);
        };
        // Losing the search result must not discard an otherwise usable page.
        let focus =
            target
                .locate(self, &page, false)
                .unwrap_or_else(|error| match error.as_str() {
                    "global_search_result_identity_changed"
                    | "global_search_result_missing"
                    | "global_search_result_kind_changed" => Focus::Changed,
                    _ => Focus::Unavailable,
                });
        self.publish_search_page(page, target, focus, false)
    }

    fn publish_search_page(
        &self,
        page: BrowsePage,
        target: SearchTarget,
        focus: Focus,
        admission: bool,
    ) -> BrowsePageDto {
        let pending = focus == Focus::Pending;
        if pending || (admission && matches!(focus, Focus::Found { .. })) {
            if let Ok(mut sessions) = self.inner.sessions.lock() {
                if let Some(session) = sessions.get_mut(&page.session_id) {
                    session.search_handoff = Some(SearchHandoff {
                        target,
                        enumeration_id: page.enumeration_id.clone(),
                        admission,
                        pending,
                    });
                }
            }
        }
        let mut result = BrowsePageDto::from_internal(page);
        result.search_focus = Some(focus);
        result
    }
}
