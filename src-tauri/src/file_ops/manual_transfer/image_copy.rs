//! A temporary edit is an input to one confirmed create_file operation. Only
//! the backend can resolve a parent, read the original and publish a PNG.
use super::*;
use crate::file_workspace::{
    preview_image, PreviewPublicationToken, PreviewRepresentation, PreviewSessionState,
    PreviewSourceRef,
};
use crate::fs_safety::{self, AtomicMoveError};

#[derive(Deserialize)]
#[serde(untagged)]
pub enum TransferPreviewIntent {
    Manual(Box<TransferPreviewRequest>),
    Image(ImageIntent),
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ImageIntent {
    image_copy: ImageCopy,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ImageCopy {
    preview_id: String,
    request_id: String,
    source_version: String,
    asset_token: String,
    name: String,
    edit: preview_image::RasterEdit,
}
impl TransferPreviewIntent {
    pub(crate) fn prepare(self, rt: &FileWorkspaceRuntime) -> Result<TransferPreview, String> {
        match self {
            Self::Manual(request) => rt.preview_transfer(*request),
            Self::Image(intent) => prepare(rt, intent.image_copy),
        }
    }
}

const STALE: &str = "image_source_changed";
pub(crate) type Binding<'a> = (&'a FileWorkspaceRuntime, &'a Plan);
pub(crate) struct Plan {
    pub(crate) operation_id: String,
    source: PreviewSourceRef,
    source_path: PathBuf,
    original: [u32; 2],
    request: ImageCopy,
    token: PreviewPublicationToken,
    digest: blake3::Hash,
}

fn prepare(rt: &FileWorkspaceRuntime, request: ImageCopy) -> Result<TransferPreview, String> {
    rt.ensure_live()?;
    if request.name.len() > 255
        || !request.name.to_ascii_lowercase().ends_with(".png")
        || request.name.contains(['/', '\\', ':'])
    {
        return Err("image_name_invalid".into());
    }
    validate_safe_file_name(&request.name)?;
    let session = rt
        .inner
        .preview_sessions
        .lock()
        .map_err(|_| STALE)?
        .get(&request.preview_id)
        .cloned()
        .ok_or(STALE)?;
    let token = session.current_publication().ok_or(STALE)?;
    let snap = session.snapshot();
    if snap.state != PreviewSessionState::Ready
        || snap.request_id != request.request_id
        || snap.source_version.as_deref() != Some(&request.source_version)
        || token.request_id() != request.request_id
        || token.source_version() != Some(&request.source_version)
        || snap.active_provider_id.as_deref() != Some(preview_image::IMAGE_PROVIDER_ID)
    {
        return Err(STALE.into());
    }
    let PreviewRepresentation::Image {
        asset_token,
        original_size: Some(original),
        source_digest: Some(digest),
        ..
    } = snap.representation.ok_or(STALE)?.representation
    else {
        return Err(STALE.into());
    };
    if asset_token != request.asset_token {
        return Err(STALE.into());
    }
    request.edit.validate(original)?;
    let source = snap.source;
    let source_path = rt.inner.preview_resolver.image_source_path(&source)?;
    let operation = create_file_operation(source_path.parent().ok_or(STALE)?, &request.name)?;
    if path_entry_exists(Path::new(&operation.target_path))? {
        return Err("transfer_target_exists".into());
    }
    if blake3::hash(&preview_image::read_original(rt, &token, &source)?) != digest {
        return Err(STALE.into());
    }
    let plan = Plan {
        operation_id: operation.id.clone(),
        source,
        source_path,
        original,
        request,
        token,
        digest,
    };
    plan.check(rt)?;
    let id = new_job_id("transfer-preview");
    let destination_directory = operation.source_path.clone();
    let row = TransferRow {
        ticket_id: "image_copy".into(),
        preview: Some(preview_dto(&operation)),
        error: None,
        skipped: false,
    };
    let mut state = rt
        .inner
        .transfers
        .lock()
        .map_err(|_| "transfer_state_unavailable")?;
    state.previews.retain(|id, entry| {
        entry.image_copy.as_ref().is_none_or(|other| {
            super::super::transfer_control::admitted(id)
                || (other.token.is_current() && other.request.preview_id != plan.request.preview_id)
        })
    });
    if state.previews.len() >= 4 {
        return Err("transfer_queue_full".into());
    }
    state.previews.insert(
        id.clone(),
        TransferPlan {
            image_copy: Some(Arc::new(plan)),
            tree_step: None,
            sync_binding: None,
            ticket_ids: vec![],
            operations: vec![operation],
            trees: vec![],
            merge_directories: vec![],
        },
    );
    Ok(TransferPreview {
        expands_hard_links: false,
        id,
        destination_directory,
        rows: vec![row],
    })
}

impl Plan {
    pub(super) fn check(&self, rt: &FileWorkspaceRuntime) -> Result<(), String> {
        rt.ensure_live()?;
        if !self.token.is_current()
            || rt
                .inner
                .read_gate
                .current_source_version(&self.source)
                .map_err(|_| STALE)?
                != self.request.source_version
            || rt.inner.preview_resolver.image_source_path(&self.source)? != self.source_path
        {
            return Err(STALE.into());
        }
        Ok(())
    }
    pub(super) fn execute(
        &self,
        rt: &FileWorkspaceRuntime,
        op: &OperationPreviewRequest,
        ctx: OperationExecutionContext<'_>,
    ) -> Result<FileOperationResult, FileMutationError> {
        self.check(rt)?;
        let expected = ctx
            .expected_identity
            .ok_or(AtomicMoveError::SourceChanged)?;
        let parent = VerifiedDirectory::open_existing(Path::new(&op.source_path))
            .map_err(|e| e.to_string())?;
        let live = fs_safety::capture_namespace_identity_only(parent.path(), ctx.cancel_flag)
            .map_err(|e| e.to_string())?;
        if op.id != self.operation_id
            || !fs_safety::identity_matches(expected, &live)
            || op.new_name != self.request.name
        {
            return Err(AtomicMoveError::SourceChanged.into());
        }
        let bytes = preview_image::read_original(rt, &self.token, &self.source)?;
        if blake3::hash(&bytes) != self.digest {
            return Err(AtomicMoveError::SourceChanged.into());
        }
        let png = self
            .request
            .edit
            .encode(rt, &self.token, &bytes, self.original)?;
        self.check(rt)?;
        fs_safety::image_copy::publish_image_copy(
            &self.source_path,
            &parent,
            std::ffi::OsStr::new(&op.new_name),
            &png,
            ctx.cancel_flag,
            || self.check(rt).is_ok(),
        )?;
        if let Some(observer) = ctx.actual_path_observer {
            observer(parent.path(), Path::new(&op.target_path), None)
                .map_err(|_| AtomicMoveError::TargetCommittedDurabilityUnknown)?;
        }
        if let Some(observer) = ctx.phase_observer {
            observer(fs_safety::FileOperationEvent::Phase(
                "target_committed".into(),
            ))
            .map_err(|_| AtomicMoveError::TargetCommittedDurabilityUnknown)?;
        }
        Ok(FileOperationResult {
            operation: "create_file".into(),
            source_path: op.source_path.clone(),
            target_path: op.target_path.clone(),
        })
    }
}

#[cfg(test)]
pub(crate) fn confirm_fixture(
    rt: &FileWorkspaceRuntime,
    id: String,
    confirmed: bool,
) -> Result<(), String> {
    let plan = rt
        .inner
        .transfers
        .lock()
        .unwrap()
        .previews
        .get(&id)
        .and_then(|p| p.image_copy.clone())
        .ok_or("missing image draft")?;
    let (request, _) = rt.take_transfer_with_sources(TransferExecuteRequest {
        preview_id: id,
        confirmed,
    })?;
    let result = execute_moves_with_precondition(
        &rt.inner.database,
        request,
        Arc::new(AtomicBool::new(false)),
        &NoopOperationProgressEmitter,
        None,
        None,
        Some(OperationPrecondition::ImageCopy(rt, &plan)),
    )?;
    assert_eq!(result.logs.len(), 1);
    assert_eq!(result.logs[0].operation_type, "create_file");
    assert_eq!(
        result.logs[0].status, "success",
        "{:?}",
        result.logs[0].error_message
    );
    Ok(())
}
