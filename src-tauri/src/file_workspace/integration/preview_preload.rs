//! Best-effort read-ahead for one loaded neighbor. Only the OS page cache
//! benefits. No decoded content, path, asset or lease is kept for a later turn.
use super::{types::PreviewPreloadRequest, FileWorkspaceRuntime};
use crate::file_workspace::{
    preview::{BoundedContentReadRequest, PreviewContentReadAccess, PreviewOperationContext},
    BrowseEntryRef, PreviewSourceRef,
};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const WINDOW: u64 = 128 * 1024;

#[cfg(windows)]
fn local_volume(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    use windows_sys::Win32::{
        Storage::FileSystem::GetDriveTypeW, System::WindowsProgramming::DRIVE_FIXED,
    };
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    // SAFETY: root is a live NUL-terminated UTF-16 drive root.
    unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_FIXED }
}

#[cfg(target_os = "macos")]
fn local_volume(path: &Path) -> bool {
    crate::platform::macos::volume::inspect(path).is_local == Some(true)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn local_volume(_: &Path) -> bool {
    false
}

fn supported(path: &Path) -> bool {
    let types = "doc docx docm xls xlsx xlsm ppt pptx pptm pdf odt ods odp epub rtf txt csv tsv md html htm jpg jpeg png webp gif bmp tif tiff heic heif avif";
    path.is_absolute()
        && path
            .file_name()
            .is_some_and(|n| !n.to_string_lossy().starts_with('.'))
        && path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|ext| {
                types
                    .split_ascii_whitespace()
                    .any(|s| s.eq_ignore_ascii_case(ext))
            })
        && local_volume(path)
}

impl FileWorkspaceRuntime {
    pub(crate) fn preload_preview_neighbor(
        &self,
        request: PreviewPreloadRequest,
    ) -> Result<bool, String> {
        self.ensure_live()?;
        Ok(self.read_preview_neighbor(request).is_some())
    }

    fn read_preview_neighbor(&self, request: PreviewPreloadRequest) -> Option<()> {
        use PreviewSourceRef::{Ephemeral, Managed};
        let deadline = Instant::now() + Duration::from_millis(200);
        let session = self
            .inner
            .preview_sessions
            .lock()
            .ok()?
            .get(&request.preview_id)?
            .clone();
        let (current, cancel) =
            session.claim_neighbor_read(&request.request_id, &request.source_version)?;
        match (&current, &request.source) {
            (
                Ephemeral {
                    browse_session_id,
                    entry_id,
                },
                Ephemeral {
                    browse_session_id: other,
                    entry_id: next,
                },
            ) if browse_session_id == other && entry_id != next => {
                for id in [entry_id, next] {
                    self.inner
                        .browse
                        .resolve_current_entry(&BrowseEntryRef::Ephemeral {
                            browse_session_id: browse_session_id.clone(),
                            entry_id: id.clone(),
                        })
                        .ok()?;
                }
            }
            (Managed { file_id }, Managed { file_id: other }) if file_id != other => {}
            _ => return None,
        }
        if cancel.is_cancelled() || Instant::now() >= deadline {
            return None;
        }
        let (version, size) = self.inner.read_gate.preview_neighbor(
            &current,
            &request.source_version,
            &request.source,
            supported,
        )?;
        let context = PreviewOperationContext::for_backend_content_read(
            request.preview_id,
            request.request_id,
            version.clone(),
            cancel,
            deadline,
        );
        // ZIP-based Office files and PDFs need their directory/trailer too.
        for offset_bytes in [0, size.saturating_sub(WINDOW).max(WINDOW)] {
            if offset_bytes >= size {
                break;
            }
            self.inner
                .preview_read
                .read_source_bounded(
                    &request.source,
                    &version,
                    BoundedContentReadRequest {
                        offset_bytes,
                        max_bytes: (size - offset_bytes).min(WINDOW) as u32,
                    },
                    &context,
                )
                .ok()?;
        }
        context.ensure_active().ok()
    }
}
