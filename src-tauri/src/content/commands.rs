use super::*;

#[tauri::command]
pub fn get_content_scope_policy<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    root_id: String,
) -> Result<ContentScopePolicyDto, String> {
    require_main_window(&window)?;
    db.get_content_scope_policy(&root_id)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn get_content_catalog_revision<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
) -> Result<i64, String> {
    require_main_window(&window)?;
    db.get_content_catalog_revision()
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn set_content_scope_policy<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    request: SetContentScopePolicyRequest,
) -> Result<ContentScopePolicyDto, String> {
    require_main_window(&window)?;
    let db = db.inner().clone();
    tauri::async_runtime::spawn_blocking(move || db.set_content_scope_policy(request))
        .await
        .map_err(|_| "set_content_scope_policy_task_failed".to_string())?
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn preview_content<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    request: ContentPreviewRequest,
) -> Result<ContentPreviewDto, String> {
    require_main_window(&window)?;
    let db = db.inner().clone();
    tauri::async_runtime::spawn_blocking(move || db.preview_content(request))
        .await
        .map_err(|_| "content_preview_task_failed".to_string())?
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn start_content_run<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    manager: State<'_, ContentRunManager>,
    request: StartContentRunRequest,
) -> Result<ContentRunDto, String> {
    require_main_window(&window)?;
    let db = db.inner().clone();
    let manager = manager.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        db.start_content_run_with_manager(request, &manager)
    })
    .await
    .map_err(|_| "content_run_task_failed".to_string())?
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn get_content_run<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    run_id: String,
) -> Result<ContentRunDto, String> {
    require_main_window(&window)?;
    db.get_content_run(&run_id)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn list_content_runs<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    request: ContentRunPageRequest,
) -> Result<Vec<ContentRunDto>, String> {
    require_main_window(&window)?;
    db.list_content_runs(request)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn get_active_content_run_for_file<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    file_id: String,
) -> Result<Option<ActiveContentRunForFileDto>, String> {
    require_main_window(&window)?;
    db.get_active_content_run_for_file(&file_id)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn cancel_content_run<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    manager: State<'_, ContentRunManager>,
    request: ContentRunIdRequest,
) -> Result<ContentRunDto, String> {
    require_main_window(&window)?;
    let run_id = request.run_id.clone();
    let run = db
        .cancel_content_run(request)
        .map_err(|error| error.to_string())?;
    manager.cancel(&run_id);
    Ok(run)
}

#[tauri::command]
pub fn query_content_run_items<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    request: ContentRunItemPageRequest,
) -> Result<ContentRunItemPageDto, String> {
    require_main_window(&window)?;
    db.query_content_run_items(request)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn get_content_artifact<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    file_id: String,
) -> Result<Option<ContentArtifactDto>, String> {
    require_main_window(&window)?;
    db.get_readable_content_artifact(&file_id)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn cancel_content_query<R: Runtime>(
    window: WebviewWindow<R>,
    manager: State<'_, ContentRunManager>,
    query_id: String,
) -> Result<(), String> {
    require_main_window(&window)?;
    manager.cancel(&query_session(&query_id)?);
    Ok(())
}

fn query_session(id: &str) -> Result<String, String> {
    let uuid = uuid::Uuid::parse_str(id).map_err(|_| "content_query_invalid")?;
    Ok(format!("live-search-{uuid}"))
}

#[tauri::command]
pub async fn query_content_artifacts<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    manager: State<'_, ContentRunManager>,
    request: ContentArtifactPageRequest,
    query_id: Option<String>,
) -> Result<ContentArtifactPageDto, String> {
    require_main_window(&window)?;
    let session = query_session(&query_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string()))?;
    let owner = manager
        .register(&session)
        .map_err(|_| "content_query_busy")?;
    let db = db.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let token = owner.token();
        let work = WorkRequest::new(
            session.clone(),
            WorkClass::Interactive,
            ResourceHints {
                cpu: 1,
                io: 1,
                open_handles: 1,
                ..ResourceHints::empty()
            },
        )
        .with_session_id(session)
        .with_cancellation(token.clone());
        let admission_deadline = Instant::now() + Duration::from_secs(15);
        let _lease = WorkScheduler::global()
            .acquire_until(work, Some(admission_deadline))
            .map_err(|_| {
                if token.is_cancelled() {
                    "content_query_cancelled"
                } else if Instant::now() >= admission_deadline {
                    "content_query_timeout"
                } else {
                    "content_query_unavailable"
                }
                .to_string()
            })?;
        let result = db.search_page(request, &token);
        drop(owner);
        if token.is_cancelled() {
            return Err("content_query_cancelled".into());
        }
        result.map_err(|e| match e {
            DbError::Validation(code)
                if matches!(
                    code.as_str(),
                    "content_catalog_revision_conflict"
                        | "content_library_revision_conflict"
                        | "content_cursor_stale"
                        | "content_access_changed"
                        | "content_scope_unavailable"
                        | "content_query_timeout"
                        | "content_query_cancelled"
                ) =>
            {
                code
            }
            _ => "content_query_unavailable".into(),
        })
    })
    .await
    .map_err(|_| "content_query_unavailable".to_string())?
}

#[tauri::command]
pub async fn rebuild_content_artifact<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    request: ContentArtifactMutationRequest,
) -> Result<ContentArtifactDto, String> {
    require_main_window(&window)?;
    let db = db.inner().clone();
    tauri::async_runtime::spawn_blocking(move || db.rebuild_content_artifact(request))
        .await
        .map_err(|_| "content_rebuild_task_failed".to_string())?
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn delete_content_artifact<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    request: ContentArtifactMutationRequest,
) -> Result<bool, String> {
    require_main_window(&window)?;
    let db = db.inner().clone();
    tauri::async_runtime::spawn_blocking(move || db.delete_content_artifact(request))
        .await
        .map_err(|_| "delete_content_artifact_task_failed".to_string())?
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn purge_content_scope<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    request: PurgeContentScopeRequest,
) -> Result<i64, String> {
    require_main_window(&window)?;
    let db = db.inner().clone();
    tauri::async_runtime::spawn_blocking(move || db.purge_content_scope(request))
        .await
        .map_err(|_| "purge_content_scope_task_failed".to_string())?
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn understand_content_artifacts<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    manager: State<'_, ContentRunManager>,
    request: UnderstandContentArtifactsRequest,
) -> Result<ContentUnderstandingResultDto, String> {
    require_main_window(&window)?;
    let db = db.inner().clone();
    let manager = manager.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        db.understand_content_artifacts_with_manager(request, &manager)
    })
    .await
    .map_err(|_| "content_understanding_task_failed".to_string())?
    .map_err(|error| error.to_string())
}
