use super::{
    runtime::FileWorkspaceRuntime,
    runtime_owner::FileWorkspaceRuntimeOwner,
    types::{
        encode_preview_asset_ipc_response, encode_thumbnail_ipc_response, BrowseAdmission,
        BrowseCancelRequest, BrowseNextPageRequest, BrowseReleasePageRequest,
        BrowseReleasePathRequest, BrowseRestoreRequest, BrowseRetainPathRequest,
        BrowseSelectionSnapshotReleaseRequest, BrowseSelectionSnapshotRequest,
        BrowseSessionRequest, BrowseStartEnumerationRequest, ChangePendingRequest,
        ChangeRefreshRequest, ChangeStartRequest, LocationBrowseRequest, PreviewAssetRequestDto,
        PreviewCreateRequest, PreviewSessionRequest, PreviewSwitchSourceRequest,
        ReadEligibilityRequest, ThumbnailCancelRequest, ThumbnailRequestDto,
    },
};
use crate::window_auth::require_main_window;
use tauri::{Runtime, State, WebviewWindow};

#[cfg(target_os = "macos")]
use crate::platform::macos::native_preview::NativePreviewAttachError;

#[cfg(target_os = "macos")]
fn attach_native_preview<R: Runtime>(
    window: &WebviewWindow<R>,
    runtime: &FileWorkspaceRuntime,
    snapshot: &super::types::PreviewSnapshotDto,
    presentation: Option<&super::types::PreviewNativePresentation>,
) -> Result<super::types::PreviewSnapshotDto, String> {
    if let Some(presentation) = presentation {
        if let Err(error) = runtime.inner.native_preview_host.attach(
            window,
            std::sync::Arc::clone(&runtime.inner.native_preview_access),
            snapshot,
            presentation,
        ) {
            return match error {
                NativePreviewAttachError::Presentation(error) => {
                    runtime.native_preview_attach_failed(snapshot, presentation, error)
                }
                error => Err(error.into_message()),
            };
        }
    }
    Ok(snapshot.clone())
}

#[cfg(not(target_os = "macos"))]
fn attach_native_preview<R: Runtime>(
    _window: &WebviewWindow<R>,
    _runtime: &FileWorkspaceRuntime,
    _snapshot: &super::types::PreviewSnapshotDto,
    _presentation: Option<&super::types::PreviewNativePresentation>,
) -> Result<super::types::PreviewSnapshotDto, String> {
    Ok(_snapshot.clone())
}

/// Every blocking integration operation crosses this boundary. The async
/// command remains available to sibling cancellation commands while the
/// filesystem, database, watcher join, or shared service wait is in flight.
async fn spawn_runtime<T, F>(
    runtime: FileWorkspaceRuntime,
    operation: &'static str,
    work: F,
) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&FileWorkspaceRuntime) -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || work(&runtime))
        .await
        .map_err(|error| format!("{operation}_task_failed:{error}"))?
}

#[tauri::command]
pub async fn file_workspace_browse_mark_keys<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: super::types::BrowseMarkKeysRequest,
) -> Result<Vec<Option<String>>, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(
        runtime.clone(),
        "workspace_browse_mark_keys",
        move |runtime| runtime.browse_mark_keys(request),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_browse_reveal<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: super::types::BrowseRevealRequest,
) -> Result<(), String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(runtime.clone(), "workspace_browse_reveal", move |runtime| {
        let path = runtime.resolve_browse_reveal_path(request)?;
        crate::file_ops::reveal_in_folder(
            path.to_str()
                .ok_or("workspace_reveal_path_unrepresentable")?
                .to_string(),
        )
    })
    .await
}

#[tauri::command]
pub async fn file_workspace_browse_launch<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: super::types::BrowseLaunchRequest,
) -> Result<(), String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(runtime.clone(), "workspace_browse_launch", move |runtime| {
        runtime.launch_browse_entry(request)
    })
    .await
}

#[tauri::command]
pub async fn file_workspace_browse_shell_menu<R: Runtime>(
    window: WebviewWindow<R>,
    app: tauri::AppHandle<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: super::types::BrowseShellMenuRequest,
) -> Result<super::types::BrowseShellMenuResponse, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    #[cfg(target_os = "windows")]
    {
        use tauri::Manager;
        let owner_hwnd = window
            .hwnd()
            .map_err(|_| "shell_menu_owner_unavailable".to_string())?
            .0 as usize;
        let resource_dir = app.path().resource_dir().ok();
        return spawn_runtime(
            runtime.clone(),
            "workspace_browse_shell_menu",
            move |runtime| {
                runtime.open_windows_shell_menu(request, owner_hwnd, resource_dir.as_deref())
            },
        )
        .await;
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, runtime, request);
        Err("shell_menu_platform_unsupported".into())
    }
}

#[tauri::command]
pub async fn file_workspace_browse_open<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: BrowseAdmission,
) -> Result<super::types::BrowseOpenResponse, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(
        runtime.clone(),
        "workspace_browse_open",
        move |runtime| match request {
            BrowseAdmission::Open(request) => runtime.open_browse(request),
            BrowseAdmission::Branch {
                session_id,
                path_ref,
            } => runtime.branch_browse(&session_id, &path_ref),
        },
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_browse_restore<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: BrowseRestoreRequest,
) -> Result<super::types::BrowseOpenResponse, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(
        runtime.clone(),
        "workspace_browse_restore",
        move |runtime| runtime.restore_browse(request),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_location_browse<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: LocationBrowseRequest,
) -> Result<super::types::BrowseOpenResponse, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(
        runtime.clone(),
        "workspace_location_browse",
        move |runtime| runtime.browse_location(request),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_browse_start_enumeration<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: BrowseStartEnumerationRequest,
) -> Result<super::types::BrowsePageDto, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(
        runtime.clone(),
        "workspace_browse_start_enumeration",
        move |runtime| runtime.start_enumeration(request),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_browse_selection_snapshot_create<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: BrowseSelectionSnapshotRequest,
) -> Result<super::types::BrowseSelectionSnapshotInfoDto, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(
        runtime.clone(),
        "workspace_browse_selection_snapshot_create",
        move |runtime| runtime.create_selection_snapshot(request),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_browse_selection_snapshot_release<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: BrowseSelectionSnapshotReleaseRequest,
) -> Result<(), String> {
    require_main_window(&window)?;
    let Some(runtime) = runtime.current_if_initialized_for_window(&window)? else {
        return Ok(());
    };
    spawn_runtime(
        runtime.clone(),
        "workspace_browse_selection_snapshot_release",
        move |runtime| runtime.release_selection_snapshot(request),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_browse_next_page<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: BrowseNextPageRequest,
) -> Result<super::types::BrowsePageDto, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(
        runtime.clone(),
        "workspace_browse_next_page",
        move |runtime| runtime.next_page(request),
    )
    .await
}

/// This operation only flips BrowseService's cancellation token and therefore
/// stays on the async command lane. It can run while a sibling spawn_blocking
/// page request is still reading/enumerating.
#[tauri::command]
pub async fn file_workspace_browse_cancel_enumeration<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: BrowseCancelRequest,
) -> Result<(), String> {
    require_main_window(&window)?;
    if let Some(runtime) = runtime.current_if_initialized_for_window(&window)? {
        runtime.cancel_enumeration(request)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn file_workspace_browse_release_page<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: BrowseReleasePageRequest,
) -> Result<(), String> {
    require_main_window(&window)?;
    let Some(runtime) = runtime.current_if_initialized_for_window(&window)? else {
        return Ok(());
    };
    spawn_runtime(
        runtime.clone(),
        "workspace_browse_release_page",
        move |runtime| runtime.release_page(request),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_browse_release_path<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: BrowseReleasePathRequest,
) -> Result<(), String> {
    require_main_window(&window)?;
    let Some(runtime) = runtime.current_if_initialized_for_window(&window)? else {
        return Ok(());
    };
    spawn_runtime(
        runtime.clone(),
        "workspace_browse_release_path",
        move |runtime| runtime.release_path(request),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_browse_retain_path<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: BrowseRetainPathRequest,
) -> Result<(), String> {
    require_main_window(&window)?;
    let Some(runtime) = runtime.current_if_initialized_for_window(&window)? else {
        return Ok(());
    };
    spawn_runtime(
        runtime.clone(),
        "workspace_browse_retain_path",
        move |runtime| runtime.retain_path(request),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_browse_dispose<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: BrowseSessionRequest,
) -> Result<(), String> {
    require_main_window(&window)?;
    let Some(runtime) = runtime.current_if_initialized_for_window(&window)? else {
        return Ok(());
    };
    spawn_runtime(
        runtime.clone(),
        "workspace_browse_dispose",
        move |runtime| runtime.dispose_browse(request),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_location_list<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
) -> Result<Vec<crate::file_workspace::LocationDescriptor>, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(runtime.clone(), "workspace_location_list", |runtime| {
        runtime.list_locations()
    })
    .await
}

#[tauri::command]
pub async fn file_workspace_known_locations<R: Runtime>(
    window: WebviewWindow<R>,
) -> Result<Vec<super::KnownLocation>, String> {
    require_main_window(&window)?;
    // Read-only projection of well-known folders and mounted volumes. It
    // creates no Browse session, scan root, index source or stored preference;
    // opening any of these paths still requires user-intent Browse admission.
    tauri::async_runtime::spawn_blocking(super::known_locations::list_known_locations)
        .await
        .map_err(|_| "storage_discovery_unavailable".to_string())
}

#[tauri::command]
pub async fn file_workspace_eject_volume<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    cancel: State<'_, crate::file_ops::OperationCancellationToken>,
    request: super::storage::EjectVolumeRequest,
) -> Result<(), String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    let cancel = cancel.inner().clone();
    spawn_runtime(runtime, "workspace_eject_volume", move |runtime| {
        let _guard = cancel
            .begin()
            .map_err(|_| "storage_eject_busy".to_string())?;
        runtime.eject_volume(request)
    })
    .await
}

#[tauri::command]
pub async fn file_workspace_change_start<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: ChangeStartRequest,
) -> Result<super::types::ChangeStartResponse, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(runtime.clone(), "workspace_change_start", move |runtime| {
        runtime.start_change_monitor(request)
    })
    .await
}

#[tauri::command]
pub async fn file_workspace_change_pending<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: ChangePendingRequest,
) -> Result<Option<super::types::ChangePendingResponse>, String> {
    require_main_window(&window)?;
    match runtime.current_if_initialized_for_window(&window)? {
        Some(runtime) => runtime.pending_change(request),
        None => Ok(None),
    }
}

#[tauri::command]
pub async fn file_workspace_change_refresh<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: ChangeRefreshRequest,
) -> Result<super::types::BrowsePageDto, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(
        runtime.clone(),
        "workspace_change_refresh",
        move |runtime| runtime.refresh_change(request),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_change_dispose<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: ChangePendingRequest,
) -> Result<(), String> {
    require_main_window(&window)?;
    let Some(runtime) = runtime.current_if_initialized_for_window(&window)? else {
        return Ok(());
    };
    spawn_runtime(
        runtime.clone(),
        "workspace_change_dispose",
        move |runtime| runtime.dispose_change_monitor(request),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_cancel_compare<R: Runtime>(
    window: WebviewWindow<R>,
    request: super::types::CancelCompareRequest,
) -> Result<(), String> {
    require_main_window(&window)?;
    super::compare::Comparison::cancel(&request.request_id);
    Ok(())
}

#[tauri::command]
pub async fn file_workspace_compare_content<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: super::types::CompareContentRequest,
) -> Result<&'static str, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    // Admit before spawning to avoid an unbounded queue of blocking reads.
    use super::types::CompareContentRequest::{Basket, Browse};
    let id = match &request {
        Browse { request_id, .. } | Basket { request_id, .. } => request_id,
    };
    let Some(job) = super::compare::Comparison::start(id.clone()) else {
        return Ok("unknown");
    };
    spawn_runtime(
        runtime.clone(),
        "workspace_compare_content",
        move |runtime| {
            let result = match request {
                Browse { left, right, .. } => {
                    runtime.compare_content(&left, &right, || job.stopped())
                }
                Basket {
                    basket_entry_ids, ..
                } => runtime.compare_basket(&basket_entry_ids, || job.stopped()),
            };
            Ok(match result {
                Some(true) => "same",
                Some(false) => "different",
                None => "unknown",
            })
        },
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_read_eligibility<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: ReadEligibilityRequest,
) -> Result<super::types::ReadEligibilityResponse, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(
        runtime.clone(),
        "workspace_read_eligibility",
        move |runtime| runtime.read_eligibility(request),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_thumbnail_request<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: ThumbnailRequestDto,
) -> Result<tauri::ipc::Response, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    let payload = spawn_runtime(
        runtime.clone(),
        "workspace_thumbnail_request",
        move |runtime| {
            let artifact = runtime.request_thumbnail(request)?;
            encode_thumbnail_ipc_response(&artifact)
        },
    )
    .await?;
    Ok(tauri::ipc::Response::new(payload))
}

/// Cancellation is deliberately a short, direct async command so it can run
/// while the sibling thumbnail request is waiting in spawn_blocking.
#[tauri::command]
pub async fn file_workspace_thumbnail_cancel<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: ThumbnailCancelRequest,
) -> Result<bool, String> {
    require_main_window(&window)?;
    match runtime.current_if_initialized_for_window(&window)? {
        Some(runtime) => runtime.cancel_thumbnail(request),
        None => Ok(false),
    }
}

#[tauri::command]
pub async fn file_workspace_preview_create<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: PreviewCreateRequest,
) -> Result<super::types::PreviewSnapshotDto, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(
        runtime.clone(),
        "workspace_preview_create",
        move |runtime| runtime.create_preview(request),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_preview_snapshot<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: PreviewSessionRequest,
) -> Result<super::types::PreviewSnapshotDto, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    let presentation = request.native_presentation.clone();
    let snapshot = runtime.snapshot_preview(request)?;
    attach_native_preview(&window, &runtime, &snapshot, presentation.as_ref())
}

#[tauri::command]
pub async fn file_workspace_preview_start<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: PreviewSessionRequest,
) -> Result<super::types::PreviewSnapshotDto, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    let presentation = request.native_presentation.clone();
    let snapshot = spawn_runtime(runtime.clone(), "workspace_preview_start", move |runtime| {
        runtime.start_preview(request)
    })
    .await?;
    attach_native_preview(&window, &runtime, &snapshot, presentation.as_ref())
}

#[tauri::command]
pub async fn file_workspace_preview_cancel<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: PreviewSessionRequest,
) -> Result<bool, String> {
    require_main_window(&window)?;
    match runtime.current_if_initialized_for_window(&window)? {
        Some(runtime) => runtime.cancel_preview(request),
        None => Ok(false),
    }
}

#[tauri::command]
pub async fn file_workspace_preview_dispose<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: PreviewSessionRequest,
) -> Result<bool, String> {
    require_main_window(&window)?;
    match runtime.current_if_initialized_for_window(&window)? {
        Some(runtime) => runtime.dispose_preview(request),
        None => Ok(false),
    }
}

#[tauri::command]
pub async fn file_workspace_preview_switch_source<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: PreviewSwitchSourceRequest,
) -> Result<super::types::PreviewSnapshotDto, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(
        runtime.clone(),
        "workspace_preview_switch_source",
        move |runtime| runtime.switch_preview_source(request),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_preview_preload<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: super::types::PreviewPreloadRequest,
) -> Result<bool, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(
        runtime.clone(),
        "workspace_preview_preload",
        move |runtime| runtime.preload_preview_neighbor(request),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_preview_open_external<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: super::types::PreviewOpenExternalRequest,
) -> Result<(), String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(
        runtime.clone(),
        "workspace_preview_open_external",
        move |runtime| runtime.launch_preview_external(request),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_preview_asset_request<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: PreviewAssetRequestDto,
) -> Result<tauri::ipc::Response, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    let payload = spawn_runtime(
        runtime.clone(),
        "workspace_preview_asset_request",
        move |runtime| {
            let artifact = runtime.request_preview_asset(request)?;
            encode_preview_asset_ipc_response(&artifact)
        },
    )
    .await?;
    Ok(tauri::ipc::Response::new(payload))
}

#[tauri::command]
pub async fn file_workspace_transfer_capture<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: crate::file_ops::manual_transfer::CaptureIntent,
) -> Result<Vec<crate::file_ops::manual_transfer::TransferTicket>, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(
        runtime.clone(),
        "workspace_transfer_capture",
        move |runtime| runtime.capture_intent(request),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_transfer_capture_selection_page<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: crate::file_ops::manual_transfer::CaptureSelectionPageRequest,
) -> Result<Vec<crate::file_ops::manual_transfer::TransferTicket>, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(
        runtime.clone(),
        "workspace_transfer_capture_selection_page",
        move |runtime| runtime.capture_selection_snapshot_page(request),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_basket_add<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: crate::file_ops::manual_transfer::BasketAddRequest,
) -> Result<usize, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(runtime.clone(), "workspace_basket_add", move |runtime| {
        runtime.basket_add(request)
    })
    .await
}

#[tauri::command]
pub async fn file_workspace_basket_page<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: crate::file_ops::manual_transfer::BasketPageRequest,
) -> Result<crate::file_ops::manual_transfer::BasketPageDto, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(runtime.clone(), "workspace_basket_page", move |runtime| {
        runtime.basket_page(request)
    })
    .await
}

#[tauri::command]
pub async fn file_workspace_basket_capture<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: crate::file_ops::manual_transfer::BasketEntriesRequest,
) -> Result<Vec<crate::file_ops::manual_transfer::TransferTicket>, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(
        runtime.clone(),
        "workspace_basket_capture",
        move |runtime| runtime.basket_capture(request),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_basket_remove<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: crate::file_ops::manual_transfer::BasketEntriesRequest,
) -> Result<usize, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(runtime.clone(), "workspace_basket_remove", move |runtime| {
        runtime.basket_remove(request)
    })
    .await
}

#[tauri::command]
pub async fn file_workspace_basket_clear<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
) -> Result<usize, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(runtime.clone(), "workspace_basket_clear", move |runtime| {
        runtime.basket_clear()
    })
    .await
}

#[tauri::command]
pub async fn file_workspace_basket_reconcile_moves<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: crate::file_ops::manual_transfer::BasketMoveReconcileRequest,
) -> Result<usize, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(
        runtime.clone(),
        "workspace_basket_reconcile_moves",
        move |runtime| runtime.basket_reconcile_moves(request),
    )
    .await
}

#[tauri::command]
#[cfg_attr(
    not(any(target_os = "windows", target_os = "macos")),
    allow(unused_variables)
)]
pub async fn file_workspace_native_drag_out<R: Runtime + 'static>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: crate::file_ops::manual_transfer::NativeDragOutRequest,
) -> Result<(), String> {
    require_main_window(&window)?;
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = request;
        Err("native_drag_out_unsupported".into())
    }
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        let runtime = runtime.acquire_for_window(&window)?;
        let paths = spawn_runtime(runtime, "workspace_native_drag_out", move |runtime| {
            runtime.native_drag_out_paths(&request.ticket_ids)
        })
        .await?;
        let (started_tx, started_rx) = std::sync::mpsc::sync_channel(1);
        let drag_window = window.clone();
        window
            .run_on_main_thread(move || {
                let result = drag::start_drag(
                    &drag_window,
                    drag::DragItem::Files(paths),
                    drag::Image::Raw(include_bytes!("../../../../build/icon.png").to_vec()),
                    |result, _| log::debug!("Native file drag completed: {result:?}"),
                    drag::Options {
                        skip_animatation_on_cancel_or_failure: true,
                        mode: drag::DragMode::Copy,
                    },
                );
                let result = result.map_err(|error| {
                    log::warn!("Native file drag could not start: {error:?}");
                    format!("native_drag_out_start_failed:{error:?}")
                });
                let _ = started_tx.send(result);
            })
            .map_err(|error| format!("native_drag_out_dispatch_failed:{error}"))?;
        tauri::async_runtime::spawn_blocking(move || {
            started_rx
                .recv()
                .map_err(|error| format!("native_drag_out_start_result_unavailable:{error}"))?
        })
        .await
        .map_err(|error| format!("native_drag_out_start_wait_failed:{error}"))??;
        Ok(())
    }
}

#[tauri::command]
pub async fn file_workspace_sync_plan<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: crate::file_ops::manual_transfer::tree_sync::Request,
) -> Result<serde_json::Value, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(runtime.clone(), "workspace_sync_plan", move |runtime| {
        crate::file_ops::manual_transfer::tree_sync::handle(runtime, request)
    })
    .await
}

#[tauri::command]
pub async fn file_workspace_transfer_preview<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: crate::file_ops::manual_transfer::TransferPreviewIntent,
) -> Result<crate::file_ops::manual_transfer::TransferPreview, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(
        runtime.clone(),
        "workspace_transfer_preview",
        move |runtime| request.prepare(runtime),
    )
    .await
}
#[tauri::command]
pub async fn file_workspace_transfer_tasks<R: Runtime>(
    window: WebviewWindow<R>,
) -> Result<Vec<crate::file_ops::transfer_control::Task>, String> {
    require_main_window(&window)?;
    Ok(crate::file_ops::transfer_control::list())
}

#[tauri::command]
pub async fn file_workspace_transfer_control<R: Runtime>(
    window: WebviewWindow<R>,
    request: crate::file_ops::transfer_control::ControlRequest,
) -> Result<crate::file_ops::transfer_control::Status, String> {
    require_main_window(&window)?;
    crate::file_ops::transfer_control::control(request)
}

#[tauri::command]
pub async fn file_workspace_transfer_execute<R: Runtime>(
    window: WebviewWindow<R>,
    app: tauri::AppHandle<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    cancel: State<'_, crate::file_ops::OperationCancellationToken>,
    request: crate::file_ops::manual_transfer::TransferExecuteRequest,
    priority: Option<bool>,
    duplicate_review: Option<crate::dedupe::review::DuplicateReview>,
) -> Result<crate::file_ops::ExecuteMovesResult, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    crate::file_ops::manual_transfer::execute_registered(
        app,
        runtime,
        cancel.inner(),
        request,
        duplicate_review,
        priority.unwrap_or_default(),
    )
    .await
}

#[tauri::command]
pub async fn file_workspace_zip_create<R: Runtime>(
    window: WebviewWindow<R>,
    app: tauri::AppHandle<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    cancel: State<'_, crate::file_ops::OperationCancellationToken>,
    request: crate::file_ops::manual_transfer::ZipCreateRequest,
) -> Result<crate::file_ops::ExecuteMovesResult, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    crate::file_ops::manual_transfer::create_zip_registered(app, runtime, cancel.inner(), request)
        .await
}

#[tauri::command]
pub async fn file_workspace_zip_extract<R: Runtime>(
    window: WebviewWindow<R>,
    app: tauri::AppHandle<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    cancel: State<'_, crate::file_ops::OperationCancellationToken>,
    request: crate::file_ops::manual_transfer::ZipExtractRequest,
) -> Result<crate::file_ops::ExecuteMovesResult, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    crate::file_ops::manual_transfer::extract_zip_registered(app, runtime, cancel.inner(), request)
        .await
}

#[tauri::command]
pub async fn file_workspace_places<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: super::places::PlacesRequest,
) -> Result<Vec<super::places::SavedPlace>, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    spawn_runtime(runtime.clone(), "workspace_places", move |runtime| {
        runtime.places(request)
    })
    .await
}

#[tauri::command]
pub async fn file_workspace_system_clipboard<R: Runtime>(
    window: WebviewWindow<R>,
    runtime: State<'_, FileWorkspaceRuntimeOwner>,
    request: super::system_clipboard::SystemClipboardRequest,
) -> Result<super::system_clipboard::SystemClipboardTransfer, String> {
    require_main_window(&window)?;
    let runtime = runtime.acquire_for_window(&window)?;
    #[cfg(target_os = "windows")]
    let owner = Some(
        window
            .hwnd()
            .map_err(|_| "workspace_clipboard_unavailable")?
            .0 as usize,
    );
    #[cfg(not(target_os = "windows"))]
    let owner = None;
    spawn_runtime(runtime, "workspace_system_clipboard", move |runtime| {
        runtime.system_clipboard(request, owner)
    })
    .await
}
