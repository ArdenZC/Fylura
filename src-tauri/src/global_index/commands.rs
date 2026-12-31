use super::coordinator::{sqlite_contention_kind, GlobalIndexCoordinator, GlobalIndexError};
use super::models::*;
use crate::db::{Database, DbError};
use crate::window_auth::require_main_window;
use std::fs;

use tauri::{Runtime, State, WebviewWindow};

use super::{
    conditions::Matcher,
    pages::{cursor_scope, Plan, Position},
    repository,
};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::Semaphore;

// Restore the pooled connection even on validation errors or cancellation.
struct InterruptGuard<'a>(&'a mut rusqlite::Connection);
impl Drop for InterruptGuard<'_> {
    fn drop(&mut self) {
        let _ = self.0.progress_handler(0, None::<fn() -> bool>);
    }
}

struct Lane {
    generation: AtomicU64,
    permit: Semaphore,
}
impl Lane {
    const fn new() -> Self {
        Self {
            generation: AtomicU64::new(0),
            permit: Semaphore::const_new(1),
        }
    }
}
static MAIN: Lane = Lane::new();
static SEARCH: Lane = Lane::new();

pub(crate) fn cancel_standalone_search() {
    SEARCH.generation.fetch_add(1, Ordering::AcqRel);
}

#[tauri::command]
pub async fn search_global_entries<R: Runtime>(
    window: WebviewWindow<R>,
    lifecycle: State<'_, crate::app_control::SearchWindowLifecycleState>,
    db: State<'_, Database>,
    coordinator: State<'_, GlobalIndexCoordinator>,
    request: GlobalSearchRequest,
) -> Result<GlobalSearchResponse, String> {
    let (request_id, normalized_query, offset) = validate_global_search_request(&request)?;
    let standalone = window.label() == crate::window_auth::SEARCH_WINDOW_LABEL;
    let lane = if standalone { &SEARCH } else { &MAIN };
    let ticket = lane
        .generation
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);
    // Publish the ticket before checking visibility. A concurrent dismissal
    // either supersedes this ticket or is already visible to the check.
    let session = if standalone {
        use crate::app_control::SearchWindowPhase;
        if matches!(
            lifecycle.get().phase,
            SearchWindowPhase::Hidden | SearchWindowPhase::Hiding
        ) {
            return Err("global_search_superseded".into());
        }
        Some(lifecycle.begin_query())
    } else {
        None
    };
    let superseded = move || lane.generation.load(Ordering::Acquire) != ticket;
    let permit = lane
        .permit
        .acquire()
        .await
        .map_err(|_| "global_search_worker_failed")?;
    if superseded() {
        return Err("global_search_superseded".into());
    }
    let db = db.inner().clone();
    let coordinator = coordinator.inner().clone();
    let filters = standalone.then(|| request.filters.clone());
    let mut page = tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        if superseded() {
            return Err("global_search_superseded".into());
        }
        search_page(
            &db,
            || (coordinator.status(), coordinator.provider_status().ok()),
            request_id,
            normalized_query,
            &request,
            offset,
            superseded,
        )
    })
    .await
    .map_err(|_| "global_search_worker_failed".to_string())??;
    if superseded() {
        return Err("global_search_superseded".into());
    }
    if let (Some(session), Some(filters)) = (session, filters) {
        page.continuation_id =
            lifecycle.remember_query(session, page.normalized_query.clone(), filters, superseded);
    }
    Ok(page)
}

fn readable(row: &mut GlobalSearchResult) -> bool {
    #[cfg(windows)]
    if row.source_provider == PROVIDER_WINDOWS_MFT_USN {
        return super::windows::service::visibility::refresh_search_result(row);
    }
    #[cfg(not(windows))]
    let _ = row;
    true
}

fn search_page(
    db: &Database,
    status: impl FnOnce() -> (Result<GlobalIndexStatus, GlobalIndexError>, Option<String>),
    request_id: String,
    normalized_query: String,
    request: &GlobalSearchRequest,
    offset: u32,
    cancelled: impl Fn() -> bool + Copy + Send + 'static,
) -> Result<GlobalSearchResponse, String> {
    let limit = request.limit.clamp(1, super::search::MAX_SEARCH_LIMIT);
    let filters = &request.filters;
    let matcher = Matcher::compile(&normalized_query, filters)?;
    let token = request.cursor.as_deref().filter(|s| s.starts_with("s3-"));
    let entry_revision = db.filename_search.search_revision();
    let transient_revision = db.filename_search.transient_revision();
    let transient = db.global_index_has_transient_catalog();
    let advanced = filters != &SearchFilters::default()
        && !(filters.mode.as_deref() == Some("literal")
            && *filters
                == SearchFilters {
                    mode: Some("literal".into()),
                    ..Default::default()
                });
    // A short literal can exhaust a scan window without a single visible
    // filename. Start with a seek cursor so that is pending, never empty.
    let short_first_page = offset == 0 && super::search::short_literal(&normalized_query);
    let use_seek = advanced || short_first_page || token.is_some() || transient;
    let (snapshot, next_cursor, next_offset, visible, page_filtered) = if use_seek {
        let mut conn = db.conn().map_err(global_index_database_error)?;
        // Never leave a progress handler installed on a pooled connection.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        conn.progress_handler(
            10000,
            Some(move || cancelled() || std::time::Instant::now() > deadline),
        )
        .map_err(|_| "global_search_page_failed")?;
        let guard = InterruptGuard(&mut conn);
        let tx = guard
            .0
            .transaction()
            .map_err(|_| "global_search_page_failed")?;
        let (source_health, source_revision, enabled_rows) =
            repository::load_snapshot_source_health(&tx).map_err(global_index_database_error)?;
        let index_status = repository::with_transient_catalog_progress(
            repository::global_index_status_with_total(&tx, enabled_rows)
                .map_err(global_index_database_error)?,
            &tx,
            &db.filename_search,
        )
        .map_err(global_index_database_error)?;
        let scope =
            cursor_scope(&tx, filters.source_id.as_deref()).map_err(global_index_database_error)?;
        let mut pos = Position::resume(
            token,
            &normalized_query,
            filters,
            &scope,
            transient_revision,
        )?;
        if pos.offset != offset {
            return Err("global_search_cursor_stale".into());
        }
        pos.bind_snapshot(entry_revision, &source_revision, offset);
        let plan = Plan {
            query: &normalized_query,
            filters,
            matcher,
        };
        let active = if transient {
            let policy = super::coverage::load_policy(&tx).map_err(global_index_database_error)?;
            db.filename_search
                .active_transient_catalogs(&tx, policy.revision)
                .map_err(|_| "global_search_page_failed")?
        } else {
            None
        };
        let page = plan.read_combined(
            &tx,
            &mut pos,
            limit as usize,
            |row| {
                readable(row)
                    && (!transient
                        || !db.global_entry_is_transient(&row.id)
                        || revalidated_global_entry_on(db, &tx, &row.id)
                            .is_ok_and(|entry| entry.path == row.path))
            },
            cancelled,
            active.as_ref().map(|a| a as &dyn super::pages::Overlay),
        );

        if cancelled() {
            return Err("global_search_superseded".into());
        }
        let (mut results, more) = page?;
        if active.is_some() {
            super::search::hydrate_transient_managed_flags(&tx, &mut results)
                .map_err(global_index_database_error)?;
        }
        tx.commit().map_err(|_| "global_search_page_failed")?;
        if let Some(previous) = active {
            // Recheck transient access after releasing the read snapshot, on
            // the same lease. Ordinary progress on a busy volume is allowed.
            let policy =
                super::coverage::load_policy(guard.0).map_err(global_index_database_error)?;
            let current = db
                .filename_search
                .active_transient_catalogs(guard.0, policy.revision)
                .map_err(|_| "global_search_page_failed")?;
            if !current
                .as_ref()
                .is_some_and(|active| previous.still_authorized_by(active))
            {
                return Err("global_search_cursor_stale".into());
            }
        }
        pos.visible = pos.visible.saturating_add(results.len() as u32);
        pos.offset = offset.saturating_add(limit);
        let visible = pos.visible;
        let filtered = pos.filtered;
        let next = more.then_some(pos.offset);
        let cursor = more.then(|| pos.save()).transpose()?;
        let snapshot = repository::GlobalSearchSnapshot {
            filename_first: false,
            cursor_scope: scope,
            results,
            source_health,
            source_revision,
            index_status,
        };
        (snapshot, cursor, next, visible, filtered)
    } else {
        // Keep the qualified durable first-page query.
        let mut snapshot = db
            .search_global_entries_snapshot(
                &normalized_query,
                limit.saturating_add(1).min(super::search::MAX_SEARCH_LIMIT),
                offset,
            )
            .map_err(global_index_database_error)?;
        let consumed = (snapshot.results.len() as u32).min(limit);
        let end = offset.saturating_add(consumed);
        let more = snapshot.results.len() > limit as usize
            || (limit == super::search::MAX_SEARCH_LIMIT && consumed == limit);
        snapshot.results.truncate(limit as usize);
        let mut pos = Position::resume(
            None,
            &normalized_query,
            filters,
            &snapshot.cursor_scope,
            transient_revision,
        )?;
        pos.bind_snapshot(entry_revision, &snapshot.source_revision, offset);
        for row in &snapshot.results {
            pos.following_fast_page(row, &normalized_query, snapshot.filename_first);
        }
        snapshot.results = filter_live_transient_search_results(db, snapshot.results);
        snapshot.results.retain_mut(readable);
        let filtered = snapshot.results.len() < consumed as usize;
        let visible = offset.saturating_add(snapshot.results.len() as u32);
        pos.visible = visible;
        pos.filtered = filtered || offset > 0;
        pos.offset = end;
        let cursor = more.then(|| pos.save()).transpose()?;
        (snapshot, cursor, more.then_some(end), visible, filtered)
    };
    if cancelled() {
        return Err("global_search_superseded".into());
    }
    // Check authorization after releasing the page's read snapshot. A write
    // to an unrelated entry can wait for the next page's prefix check.
    let current_scope = {
        let mut conn = db.conn().map_err(global_index_database_error)?;
        let tx = conn
            .transaction()
            .map_err(|_| "global_search_page_failed")?;
        cursor_scope(&tx, filters.source_id.as_deref()).map_err(global_index_database_error)?
    };
    if current_scope != snapshot.cursor_scope
        || transient_revision != db.filename_search.transient_revision()
    {
        return Err("global_search_cursor_stale".into());
    }
    let (coordinator_status_result, provider_status) = status();
    let coordinator_database_busy = coordinator_status_result
        .as_ref()
        .err()
        .is_some_and(|error| sqlite_contention_kind(error).is_some());
    let coordinator_status = coordinator_status_result.as_ref().ok();
    let coordinator_conflict = coordinator_status
        .as_ref()
        .map(|status| !same_global_index_facts(status, &snapshot.index_status))
        .unwrap_or(true);
    let mut index_status = snapshot.index_status;
    if let Some(status) = coordinator_status.filter(|status| {
        matches!(
            status.status.as_str(),
            INDEX_STATUS_DATABASE_BUSY | INDEX_STATUS_SERVICE_BUSY
        )
    }) {
        index_status.status = status.status.clone();
        index_status.last_error = status.last_error.clone();
        index_status.collection_complete = false;
    } else if coordinator_database_busy {
        index_status.status = INDEX_STATUS_DATABASE_BUSY.to_string();
        index_status.last_error = Some("global_index_database_busy".to_string());
        index_status.collection_complete = false;
    }
    index_status.provider_status = provider_status;
    let has_enabled_sources = snapshot.source_health.iter().any(|source| source.enabled);
    if transient {
        index_status.collection_complete = false;
        if index_status.status == INDEX_STATUS_READY {
            index_status.status = INDEX_STATUS_PARTIALLY_SEARCHABLE.to_string();
        }
    }
    // A live visibility check can omit an individual hit without changing
    // the source lifecycle. Never advertise an exact total for such pages.
    let collection_complete =
        index_status.collection_complete && !coordinator_conflict && !page_filtered;
    let result_state = if snapshot.results.is_empty() && next_offset.is_some() {
        "pending"
    } else if has_enabled_sources
        && !coordinator_conflict
        && page_filtered
        && index_status.status == INDEX_STATUS_READY
    {
        "partial"
    } else {
        global_search_result_state(
            snapshot.results.is_empty(),
            collection_complete,
            has_enabled_sources,
            &index_status,
            coordinator_conflict,
        )
    };
    Ok(GlobalSearchResponse {
        continuation_id: None,
        version: 2,
        request_id,
        normalized_query,
        next_offset,
        window_full: false,
        next_cursor,
        exact_total: (collection_complete
            && next_offset.is_none()
            && !transient
            && (offset == 0 || token.is_some()))
        .then_some(visible),
        results: snapshot.results,
        index_status,
        collection_complete,
        result_state: result_state.to_string(),
        source_revision: snapshot.source_revision,
        source_health: snapshot.source_health,
    })
}

/// The disposable MFT projection is a snapshot at the captured USN cursor.
/// Validate only the small result page against live path identity so a file
/// deleted or replaced during enumeration is never displayed; the MFT walk
/// itself still avoids a per-file metadata/handle lookup.
pub(crate) fn filter_live_transient_search_results(
    db: &Database,
    results: Vec<GlobalSearchResult>,
) -> Vec<GlobalSearchResult> {
    if !db.global_index_has_transient_catalog() {
        return results;
    }
    results
        .into_iter()
        .filter(|result| {
            !db.global_entry_is_transient(&result.id)
                || revalidated_global_entry(db, &result.id).is_ok()
        })
        .collect()
}

fn validate_global_search_request(
    request: &GlobalSearchRequest,
) -> Result<(String, String, u32), String> {
    if request.version != 2 {
        return Err("global_search_contract_version_unsupported".to_string());
    }
    let request_id = request.request_id.trim();
    if request_id.is_empty() || request_id.len() > 128 {
        return Err("global_search_request_id_invalid".to_string());
    }
    let normalized_query = request.query.trim().to_string();
    if normalized_query.chars().count() > 512 {
        return Err("global_search_query_too_long".to_string());
    }
    let offset = request
        .cursor
        .as_deref()
        .filter(|s| !s.starts_with("s3-"))
        .map(parse_search_cursor)
        .transpose()?
        .unwrap_or(request.offset);
    Ok((request_id.to_string(), normalized_query, offset))
}

fn same_global_index_facts(left: &GlobalIndexStatus, right: &GlobalIndexStatus) -> bool {
    left.enabled == right.enabled
        && left.status == right.status
        && left.processed_entries == right.processed_entries
        && left.collection_complete == right.collection_complete
        && left.total_entries == right.total_entries
        && left.indexed_volumes == right.indexed_volumes
        && left.ready_volumes == right.ready_volumes
        && left.pending_volumes == right.pending_volumes
        && left.last_sync_at == right.last_sync_at
        && left.last_error == right.last_error
}

fn global_search_result_state(
    results_empty: bool,
    collection_complete: bool,
    has_enabled_sources: bool,
    index_status: &GlobalIndexStatus,
    coordinator_conflict: bool,
) -> &'static str {
    if results_empty && !has_enabled_sources {
        return "no_source";
    }
    if coordinator_conflict {
        return if results_empty { "pending" } else { "partial" };
    }
    if results_empty {
        if collection_complete {
            "empty"
        } else if index_status.status == "partial" && index_status.pending_volumes == 0 {
            "partial"
        } else if matches!(
            index_status.status.as_str(),
            INDEX_STATUS_ERROR
                | INDEX_STATUS_DATABASE_BUSY
                | INDEX_STATUS_SERVICE_BUSY
                | INDEX_STATUS_UNAVAILABLE
                | INDEX_STATUS_PERMISSION_REQUIRED
                | INDEX_STATUS_SPOTLIGHT_UNAVAILABLE
                | INDEX_STATUS_SPOTLIGHT_NOT_INDEXED
                | INDEX_STATUS_SPOTLIGHT_EXTERNAL_NOT_INDEXED
                | INDEX_STATUS_FSEVENTS_UNAVAILABLE
        ) {
            "failed"
        } else {
            "pending"
        }
    } else if collection_complete {
        "complete"
    } else {
        "partial"
    }
}

#[tauri::command]
pub async fn get_global_index_status(
    coordinator: State<'_, GlobalIndexCoordinator>,
) -> Result<GlobalIndexStatus, String> {
    let coordinator = coordinator.inner().clone();
    tauri::async_runtime::spawn_blocking(move || load_global_index_status(&coordinator))
        .await
        .map_err(|_| "global_index_worker_failed".to_string())?
}

/// Collapse only inert unsupported duplicates (e.g. reconnected cloud mounts).
/// Active, indexed or actionable historical identities remain visible. This is
/// a display projection; it never deletes or merges persistent source rows.
pub(crate) fn newest_row_per_mount_path(mut volumes: Vec<GlobalVolume>) -> Vec<GlobalVolume> {
    volumes.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    let mut seen_mount_paths = std::collections::HashSet::new();
    volumes.retain(|volume| {
        let newest = seen_mount_paths.insert(volume.mount_path.clone());
        let inert = !volume.enabled
            && volume.scope_authorization_state == SCOPE_AUTHORIZATION_NOT_AUTHORIZED
            && volume.provider == PROVIDER_WINDOWS_UNSUPPORTED
            && volume.entry_count == 0
            && volume.journal_id.is_none()
            && volume.journal_cursor.is_none()
            && matches!(
                volume.index_status.as_str(),
                INDEX_STATUS_DISCOVERED | INDEX_STATUS_UNAVAILABLE
            );
        newest || !inert
    });
    volumes
}

#[tauri::command]
pub async fn list_global_index_sources(
    db: State<'_, Database>,
) -> Result<Vec<GlobalIndexSource>, String> {
    let volumes = managed_db_task(db.inner().clone(), |db| db.list_global_volumes()).await?;
    Ok(newest_row_per_mount_path(volumes)
        .into_iter()
        .map(|volume| GlobalIndexSource {
            can_pause: volume.index_status == INDEX_STATUS_INDEXING
                || volume.index_status == INDEX_STATUS_SYNCING,
            can_rebuild: true,
            technical_detail: Some(GlobalIndexTechnicalDetail {
                journal_id: volume.journal_id.clone(),
                journal_cursor: volume.journal_cursor.clone(),
                provider: volume.provider.clone(),
                filesystem_type: volume.filesystem_type.clone(),
            }),
            volume,
        })
        .collect())
}

// Preserve control ordering without running joins, provider IPC or SQLite writes on
// the webview thread. Keep the permit in the worker if the caller goes away.
static INDEX_CONTROL: Semaphore = Semaphore::const_new(1);

async fn run_index_control(
    index: GlobalIndexCoordinator,
    command: impl FnOnce(GlobalIndexCoordinator) -> Result<(), GlobalIndexError> + Send + 'static,
) -> Result<(), String> {
    let permit = INDEX_CONTROL
        .acquire()
        .await
        .map_err(|_| "global_index_worker_failed")?;
    tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        command(index).map_err(global_index_error_message)
    })
    .await
    .map_err(|_| "global_index_worker_failed".to_string())?
}

#[tauri::command]
pub async fn start_global_index<R: Runtime>(
    window: WebviewWindow<R>,
    coordinator: State<'_, GlobalIndexCoordinator>,
) -> Result<(), String> {
    require_main_window(&window)?;
    run_index_control(coordinator.inner().clone(), move |index| index.start()).await
}

#[tauri::command]
pub async fn pause_global_index<R: Runtime>(
    window: WebviewWindow<R>,
    coordinator: State<'_, GlobalIndexCoordinator>,
) -> Result<(), String> {
    require_main_window(&window)?;
    run_index_control(coordinator.inner().clone(), move |index| index.pause()).await
}

#[tauri::command]
pub async fn resume_global_index<R: Runtime>(
    window: WebviewWindow<R>,
    coordinator: State<'_, GlobalIndexCoordinator>,
) -> Result<(), String> {
    require_main_window(&window)?;
    run_index_control(coordinator.inner().clone(), move |index| index.resume()).await
}

#[tauri::command]
pub async fn rebuild_global_index_source<R: Runtime>(
    window: WebviewWindow<R>,
    coordinator: State<'_, GlobalIndexCoordinator>,
    source_id: Option<String>,
) -> Result<(), String> {
    require_main_window(&window)?;
    run_index_control(coordinator.inner().clone(), move |index| {
        index.rebuild(source_id)
    })
    .await
}

#[tauri::command]
pub async fn set_global_index_source_enabled<R: Runtime>(
    window: WebviewWindow<R>,
    coordinator: State<'_, GlobalIndexCoordinator>,
    source_id: String,
    enabled: bool,
) -> Result<(), String> {
    require_main_window(&window)?;
    run_index_control(coordinator.inner().clone(), move |index| {
        index.set_source_enabled(&source_id, enabled)
    })
    .await
}

#[tauri::command]
pub async fn authorize_global_index_source<R: Runtime>(
    window: WebviewWindow<R>,
    coordinator: State<'_, GlobalIndexCoordinator>,
    source_id: String,
    confirmed: bool,
) -> Result<(), String> {
    require_main_window(&window)?;
    run_index_control(coordinator.inner().clone(), move |index| {
        index.authorize_source(&source_id, confirmed)
    })
    .await
}

#[tauri::command]
pub async fn open_global_search_result<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    entry_id: String,
) -> Result<(), String> {
    activate_result(window.label(), db.inner().clone(), entry_id, true).await
}

#[tauri::command]
pub async fn reveal_global_search_result<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    entry_id: String,
) -> Result<(), String> {
    activate_result(window.label(), db.inner().clone(), entry_id, false).await
}

fn check_search_window(label: &str) -> Result<(), String> {
    match label {
        crate::window_auth::MAIN_WINDOW_LABEL | crate::window_auth::SEARCH_WINDOW_LABEL => Ok(()),
        _ => Err("global_search_window_required".into()),
    }
}

async fn activate_result(
    label: &str,
    db: Database,
    entry_id: String,
    open: bool,
) -> Result<(), String> {
    check_search_window(label)?;
    tauri::async_runtime::spawn_blocking(move || {
        let entry = revalidated_global_entry(&db, &entry_id)?;
        let path = std::path::Path::new(&entry.path);
        if !path.is_absolute() {
            return Err("global_search_path_outside_source".into());
        }
        #[cfg(windows)]
        crate::file_ops::validate_local_reveal_path(&entry.path)?;
        if !open || !can_open_result(path, entry.is_directory) {
            return crate::file_ops::reveal_path(entry.path);
        }
        #[cfg(windows)]
        {
            crate::file_workspace::integration::open_search_path(path, || {
                let current = revalidated_global_entry(&db, &entry_id)?;
                if current.path != entry.path
                    || current.is_directory != entry.is_directory
                    || current.platform_file_id != entry.platform_file_id
                {
                    return Err("global_search_result_identity_changed".into());
                }
                Ok(())
            })
        }
        #[cfg(target_os = "macos")]
        {
            crate::platform::macos::finder::open_path(path)
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            Err("global_search_open_unsupported".into())
        }
    })
    .await
    .map_err(|_| "global_search_activation_failed".to_string())?
}

fn can_open_result(path: &std::path::Path, directory: bool) -> bool {
    if directory {
        // Finder may launch a package when asked to open its directory.
        return !cfg!(target_os = "macos") || path.extension().is_none();
    }
    crate::file_workspace::integration::supports_preview_open(path)
        && !["docm", "xlsm", "pptm"].iter().any(|ext| {
            path.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        })
}

async fn managed_db_task<T: Send + 'static>(
    db: Database,
    task: impl FnOnce(Database) -> Result<T, DbError> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || task(db).map_err(global_index_database_error))
        .await
        .map_err(|_| "global_index_worker_failed".to_string())?
}

#[tauri::command]
pub async fn list_managed_scopes(db: State<'_, Database>) -> Result<Vec<ManagedScope>, String> {
    managed_db_task(db.inner().clone(), move |db| db.list_managed_scopes()).await
}

#[tauri::command]
pub async fn add_managed_scope<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    request: AddManagedScopeRequest,
) -> Result<ManagedScope, String> {
    require_main_window(&window)?;
    managed_db_task(db.inner().clone(), move |db| db.add_managed_scope(request)).await
}

#[tauri::command]
pub async fn remove_managed_scope<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    id: String,
) -> Result<bool, String> {
    require_main_window(&window)?;
    managed_db_task(db.inner().clone(), move |db| db.remove_managed_scope(&id)).await
}

#[tauri::command]
pub async fn update_managed_scope_policy<R: Runtime>(
    window: WebviewWindow<R>,
    db: State<'_, Database>,
    request: UpdateManagedScopePolicyRequest,
) -> Result<ManagedScope, String> {
    require_main_window(&window)?;
    managed_db_task(db.inner().clone(), move |db| {
        db.update_managed_scope_policy(request)
    })
    .await
}

#[tauri::command]
pub async fn get_ai_management_status<R: Runtime>(
    app: tauri::AppHandle<R>,
    db: State<'_, Database>,
) -> Result<AiManagementStatus, String> {
    use tauri::Manager;
    let mut status =
        managed_db_task(db.inner().clone(), move |db| db.ai_management_status()).await?;
    status.worker_state = Some(
        app.try_state::<super::ManagedAiWorker>()
            .map_or(ManagedWorkerState::Unavailable, |worker| worker.state()),
    );
    Ok(status)
}

fn global_index_database_error(error: DbError) -> String {
    global_index_error_message(GlobalIndexError::Database(error))
}

pub(crate) fn global_index_error_message(error: GlobalIndexError) -> String {
    if sqlite_contention_kind(&error).is_some() {
        "global_index_database_busy".to_string()
    } else if matches!(&error, GlobalIndexError::ServiceBusy(_)) {
        "global_index_service_busy".to_string()
    } else if matches!(
        &error,
        GlobalIndexError::PermissionRequired(_) | GlobalIndexError::WindowsIo(5 | 1314)
    ) {
        "global_index_permission_required".to_string()
    } else {
        error.to_string()
    }
}

fn load_global_index_status(
    coordinator: &GlobalIndexCoordinator,
) -> Result<GlobalIndexStatus, String> {
    let mut status = coordinator.status().map_err(global_index_error_message)?;
    status.provider_status = coordinator.provider_status().ok();
    // Coverage is complete only when every enabled source is ready. Degraded,
    // paused, permission, rebuild and unavailable states remain explicitly
    // incomplete even if some rows are searchable.
    status.collection_complete = status.status == INDEX_STATUS_READY;
    Ok(status)
}

fn parse_search_cursor(cursor: &str) -> Result<u32, String> {
    let cursor = cursor.trim();
    if cursor.is_empty() || cursor.len() > 16 {
        return Err("global_search_cursor_invalid".to_string());
    }
    cursor
        .parse::<u32>()
        .map_err(|_| "global_search_cursor_invalid".to_string())
}

pub(crate) fn revalidated_global_entry(
    db: &Database,
    entry_id: &str,
) -> Result<GlobalEntry, String> {
    let conn = db.conn().map_err(global_index_database_error)?;
    revalidated_global_entry_on(db, &conn, entry_id)
}

fn revalidated_global_entry_on(
    db: &Database,
    conn: &rusqlite::Connection,
    entry_id: &str,
) -> Result<GlobalEntry, String> {
    if entry_id.trim().is_empty() || entry_id.len() > 256 {
        return Err("global_search_entry_id_invalid".to_string());
    }
    let entry = db
        .get_global_entry_or_transient_on(conn, entry_id)
        .map_err(global_index_database_error)?
        .ok_or_else(|| "global_search_result_not_found".to_string())?;
    let volume = Database::get_global_volume_on(conn, &entry.volume_id)
        .map_err(global_index_database_error)?
        .ok_or_else(|| "global_search_source_not_found".to_string())?;
    if !volume.enabled {
        return Err("global_search_source_disabled".to_string());
    }
    if volume.platform == "windows"
        && volume.scope_authorization_state != SCOPE_AUTHORIZATION_AUTHORIZED
    {
        // Treat a result from a revoked or unconfirmed Windows source as
        // absent so stale renderer state cannot reveal that entry or activate it.
        return Err("global_search_result_not_found".to_string());
    }
    if let Some(reason) = Database::entry_coverage_rejection_on(conn, entry_id)
        .map_err(global_index_database_error)?
    {
        return Err(reason.into());
    }
    if entry.is_stale {
        return Err("global_search_result_not_found".into());
    }
    if !trusted_global_provider(&entry.source_provider)
        || !trusted_global_provider(&volume.provider)
        || entry.source_provider != volume.provider
    {
        return Err("global_search_provider_untrusted".to_string());
    }
    if !path_is_same_or_child(&entry.path, &volume.mount_path) {
        return Err("global_search_path_outside_source".to_string());
    }
    let metadata = fs::symlink_metadata(&entry.path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => "global_search_result_missing".to_string(),
        _ => "global_search_result_unreadable".to_string(),
    })?;
    if metadata.file_type().is_symlink() {
        return Err("global_search_result_identity_changed".to_string());
    }
    if metadata.is_dir() != entry.is_directory {
        return Err("global_search_result_kind_changed".to_string());
    }
    #[cfg(windows)]
    {
        use crate::platform::windows::cloud_metadata;
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if cloud_metadata::metadata_needs_download(&metadata)
            || (metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
                && (entry.platform_file_id.starts_with("path:")
                    || !cloud_metadata::local_cloud_entry(
                        std::path::Path::new(&entry.path),
                        entry.is_directory,
                    )))
        {
            return Err("global_search_result_unreadable".to_string());
        }
    }
    if !live_entry_identity_matches(&entry, &metadata) {
        return Err("global_search_result_identity_changed".to_string());
    }
    Ok(entry)
}

fn trusted_global_provider(provider: &str) -> bool {
    matches!(
        provider,
        PROVIDER_WINDOWS_MFT_USN
            | PROVIDER_WINDOWS_RECURSIVE_FALLBACK
            | PROVIDER_MACOS_SPOTLIGHT
            | PROVIDER_MACOS_FSEVENTS_RECONCILE
            | PROVIDER_RECURSIVE_FALLBACK
    )
}

fn path_is_same_or_child(path: &str, root: &str) -> bool {
    let path = normalize_path(path);
    let root = normalize_path(root);
    !root.is_empty()
        && !path.split('/').any(|part| matches!(part, "." | ".."))
        && repository::path_is_within(&path, &root)
}

fn live_entry_identity_matches(entry: &GlobalEntry, metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    if entry.source_provider == PROVIDER_WINDOWS_MFT_USN {
        return super::windows::service::visibility::readable_size(
            &entry.path,
            &entry.volume_id,
            &entry.platform_file_id,
            entry.is_directory,
        )
        .is_some();
    }
    if let Some(path_identity) = entry.platform_file_id.strip_prefix("path:") {
        // A Spotlight metadata event can outlive its object. A path-only
        // fallback cannot prove that the replacement is the indexed item.
        return !matches!(
            entry.source_provider.as_str(),
            PROVIDER_MACOS_SPOTLIGHT | PROVIDER_MACOS_FSEVENTS_RECONCILE
        ) && path_identity == normalize_path(&entry.path);
    }
    live_native_file_id(&entry.path, metadata)
        .is_some_and(|identity| identity == entry.platform_file_id)
}

#[cfg(target_os = "macos")]
fn live_native_file_id(_path: &str, metadata: &fs::Metadata) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    Some(format!(
        "mac:dev:{:x}:ino:{:x}",
        metadata.dev(),
        metadata.ino()
    ))
}

#[cfg(windows)]
fn live_native_file_id(path: &str, metadata: &fs::Metadata) -> Option<String> {
    use std::fs::OpenOptions;
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES, FILE_READ_DATA,
    };
    let file = OpenOptions::new()
        // Retain the caller's read-access check without reading file data.
        .access_mode(FILE_READ_DATA | FILE_READ_ATTRIBUTES)
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
        )
        .open(path)
        .ok()?;
    let mut info = unsafe { std::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
        || crate::platform::windows::cloud_metadata::needs_download(info.dwFileAttributes)
        || (info.dwFileAttributes
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY
            != 0)
            != metadata.is_dir()
        || (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
            && !crate::platform::windows::cloud_metadata::local_cloud_handle(
                &file,
                metadata.is_dir(),
            ))
    {
        return None;
    }
    let file_id = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    Some(format!("{file_id:016x}"))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn live_native_file_id(_path: &str, _metadata: &fs::Metadata) -> Option<String> {
    None
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod search_focus_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_is_window_bound_and_reveals_unknown_or_executable_types() {
        for label in ["main", "search"] {
            check_search_window(label).unwrap();
        }
        for label in ["", "preview", "search-1"] {
            assert!(check_search_window(label).is_err());
        }
        for name in [
            "a.exe",
            "a.bat",
            "a.lnk",
            "a.PS1",
            "a.CMD",
            "a.pdf.exe",
            "a.url",
            "a.XLSM",
            "a",
            "a.command",
            "a.scpt",
            "a.desktop",
        ] {
            assert!(
                !can_open_result(std::path::Path::new(name), false),
                "{name}"
            );
        }
        assert!(can_open_result(std::path::Path::new("资料, 1.PDF"), false));
        assert!(can_open_result(std::path::Path::new("a,b"), true));
    }

    fn volume(id: &str, mount_path: &str, updated_at: i64) -> GlobalVolume {
        let mut volume = crate::global_index::tests::test_volume();
        volume.id = id.to_string();
        volume.stable_volume_id = format!(r"\\?\Volume{{{id}}}\");
        volume.mount_path = mount_path.to_string();
        volume.updated_at = updated_at;
        volume.enabled = false;
        volume.scope_authorization_state = SCOPE_AUTHORIZATION_NOT_AUTHORIZED.into();
        volume.provider = PROVIDER_WINDOWS_UNSUPPORTED.into();
        volume.entry_count = 0;
        volume
    }

    #[test]
    fn duplicate_rows_for_one_mount_path_present_only_the_newest() {
        // Google Drive for desktop re-registers under a fresh volume GUID when
        // it reconnects, leaving two rows for G:\ with different stable ids.
        let rows = newest_row_per_mount_path(vec![
            volume("42ff7b96-d1ab-11f1", "G:\\", 1_760_000_000),
            volume("f8cd1153-d296-11f1", "G:\\", 1_760_000_900),
        ]);

        assert_eq!(rows.len(), 1, "one card per mount path");
        assert_eq!(rows[0].stable_volume_id, r"\\?\Volume{f8cd1153-d296-11f1}\");
        assert!(
            rows[0].updated_at > 1_760_000_000,
            "the newest identity wins so a stale row cannot mask a reconnect"
        );
    }

    #[test]
    fn dedupe_keeps_every_other_mount_and_orders_by_recency() {
        let rows = newest_row_per_mount_path(vec![
            volume("a", "G:\\", 10),
            volume("b", "C:\\", 30),
            volume("c", "G:\\", 20),
            volume("d", "Z:\\", 5),
        ]);

        let mounts: Vec<&str> = rows.iter().map(|row| row.mount_path.as_str()).collect();
        assert_eq!(mounts, vec!["C:\\", "G:\\", "Z:\\"]);
        assert_eq!(rows[1].stable_volume_id, r"\\?\Volume{c}\");
    }

    #[test]
    fn reused_letter_does_not_hide_active_or_actionable_history() {
        for state in ["enabled", "permission", "legacy", "entries"] {
            let mut old = volume("old", "G:\\", 1);
            match state {
                "enabled" => old.enabled = true,
                "permission" => old.index_status = INDEX_STATUS_PERMISSION_REQUIRED.into(),
                "legacy" => {
                    old.scope_authorization_state =
                        SCOPE_AUTHORIZATION_LEGACY_CONFIRMATION_REQUIRED.into()
                }
                _ => old.entry_count = 1,
            }
            let rows = newest_row_per_mount_path(vec![old, volume("new", "G:\\", 2)]);
            assert_eq!(rows.len(), 2, "must retain actionable history: {state}");
        }
    }

    #[test]
    fn sqlite_and_service_busy_use_distinct_stable_error_codes() {
        let database_busy =
            GlobalIndexError::Database(DbError::Sqlite(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                None,
            )));
        let remote_database_busy = GlobalIndexError::DatabaseBusy("database busy".into());
        let service_busy = GlobalIndexError::ServiceBusy("database is locked".into());

        assert_eq!(
            global_index_error_message(database_busy),
            "global_index_database_busy"
        );
        assert_eq!(
            global_index_error_message(remote_database_busy),
            "global_index_database_busy"
        );
        assert_eq!(
            global_index_error_message(service_busy),
            "global_index_service_busy",
            "a service error containing SQLite-like words stays a service error"
        );
    }

    #[test]
    fn windows_access_denied_codes_surface_as_permission_required_without_losing_ipc_code() {
        for code in [5, 1314] {
            assert_eq!(
                global_index_error_message(GlobalIndexError::WindowsIo(code)),
                "global_index_permission_required"
            );
        }
        assert_eq!(
            global_index_error_message(GlobalIndexError::PermissionRequired(
                "native access denied".into()
            )),
            "global_index_permission_required"
        );
    }

    #[test]
    fn m1_r3_owned_result_revalidates_for_open_and_reveal_without_launching() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(".tmp-tests")
            .join(format!(
                "m1-r3-activation-{}-{}",
                std::process::id(),
                uuid::Uuid::new_v4()
            ));
        fs::create_dir_all(root.join("fixtures")).unwrap();
        let fixture = root.join("fixtures/owned.txt");
        fs::write(&fixture, b"owned fixture").unwrap();
        let db = Database::open(root.join("index.sqlite3")).unwrap();
        let mut volume = crate::global_index::tests::test_volume();
        volume.mount_path = root.join("fixtures").to_string_lossy().into_owned();
        volume.provider = PROVIDER_RECURSIVE_FALLBACK.into();
        volume.index_status = INDEX_STATUS_READY.into();
        db.upsert_global_volume(&volume).unwrap();
        db.upsert_global_entries_batch(&[GlobalEntryInput::from_path(
            &volume.id,
            &fixture,
            PROVIDER_RECURSIVE_FALLBACK,
        )])
        .unwrap();
        let result = db
            .search_global_entries_snapshot("owned.txt", 10, 0)
            .unwrap()
            .results
            .remove(0);
        // Both activation commands share this check; do not open an OS app in CI.
        assert_eq!(
            revalidated_global_entry(&db, &result.id).unwrap().path,
            fixture.to_string_lossy()
        );
        db.set_global_volume_enabled(&volume.id, false).unwrap();
        assert_eq!(
            revalidated_global_entry(&db, &result.id).unwrap_err(),
            "global_search_source_disabled"
        );
        db.set_global_volume_enabled(&volume.id, true).unwrap();
        fs::remove_file(&fixture).unwrap();
        assert_eq!(
            revalidated_global_entry(&db, &result.id).unwrap_err(),
            "global_search_result_missing"
        );
        drop(db);
        fs::remove_dir_all(root).unwrap();
    }

    fn request(request_id: &str, query: &str) -> GlobalSearchRequest {
        GlobalSearchRequest {
            version: 2,
            request_id: request_id.to_string(),
            query: query.to_string(),
            limit: 80,
            offset: 0,
            cursor: None,
            filters: Default::default(),
        }
    }

    #[test]
    fn n18_paging_survives_unrelated_writes_and_expires_on_scope_or_prefix_changes() {
        let root = std::env::temp_dir().join(format!("n18-paging-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let db = Database::open(root.join("isolated.sqlite3")).unwrap();
        let mut volume = crate::global_index::tests::test_volume();
        volume.provider = PROVIDER_RECURSIVE_FALLBACK.into();
        volume.index_status = INDEX_STATUS_READY.into();
        db.upsert_global_volume(&volume).unwrap();
        db.conn()
            .unwrap()
            .execute_batch(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<257)
             INSERT INTO global_entries(id,volume_id,platform_file_id,name,name_normalized,
                path,path_normalized,extension,size,modified_at_fs,source_provider,last_seen_at)
             SELECT printf('%04d',i),'gv_test',printf('native:%04d',i),
                'report.pdf','report.pdf','/report.pdf','/report.pdf','pdf',i,
                CASE WHEN i<=100 THEN 2 END,'recursive_fallback',1 FROM n;",
            )
            .unwrap();
        let fetch = |req: &GlobalSearchRequest| {
            let (id, query, offset) = validate_global_search_request(req)?;
            search_page(
                &db,
                || {
                    (
                        db.global_index_status().map_err(GlobalIndexError::Database),
                        None,
                    )
                },
                id,
                query,
                req,
                offset,
                || false,
            )
        };
        let mut req = request("paging", "report");
        req.limit = 11;
        let mut hits = Vec::new();
        let mut first_cursor = None;
        let mut previous_health = None;
        for n in 0..30 {
            let page = fetch(&req).unwrap();
            assert_ne!(previous_health.as_ref(), Some(&page.source_revision));
            previous_health = Some(page.source_revision);
            hits.extend(page.results.into_iter().map(|r| r.size));
            let Some(cursor) = page.next_cursor else {
                break;
            };
            req.cursor = Some(cursor);
            req.offset = page.next_offset.unwrap();
            first_cursor.get_or_insert_with(|| req.clone());
            let conn = db.conn().unwrap();
            conn.execute(
                "UPDATE global_volumes SET updated_at=updated_at+1 WHERE id='gv_test'",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO global_entries(id,volume_id,platform_file_id,name,name_normalized,
                    path,path_normalized,extension,modified_at_fs,source_provider,last_seen_at)
                 VALUES (printf('noise%04d',?1),'gv_test',printf('noise:%04d',?1),
                    'noise.txt','noise.txt','/noise.txt','/noise.txt','txt',99,'recursive_fallback',?1+5)",
                [n],
            ).unwrap();
        }
        assert_eq!(hits, (1..=257).collect::<Vec<_>>());
        let first_cursor = first_cursor.unwrap();
        let stale = |request: &GlobalSearchRequest| {
            assert_eq!(fetch(request).unwrap_err(), "global_search_cursor_stale");
        };
        let mut wrong = first_cursor.clone();
        wrong.filters.extension = Some("pdf".into());
        stale(&wrong);
        wrong = first_cursor.clone();
        wrong.offset += 1;
        stale(&wrong);
        assert_eq!(fetch(&first_cursor).unwrap().results[0].size, 12);
        db.conn()
            .unwrap()
            .execute(
                "UPDATE global_entries SET modified_at_fs=100 WHERE id='0257'",
                [],
            )
            .unwrap();
        stale(&first_cursor);
        db.conn()
            .unwrap()
            .execute(
                "UPDATE global_entries SET modified_at_fs=NULL WHERE id='0257'",
                [],
            )
            .unwrap();
        assert!(fetch(&first_cursor).is_ok());
        for field in [
            "coverage_pending=1",
            "fts_bulk_build=1",
            "scope_authorization_state='not_authorized'",
            "enabled=0",
        ] {
            let conn = db.conn().unwrap();
            conn.execute(&format!("UPDATE global_volumes SET {field}"), [])
                .unwrap();
            drop(conn);
            stale(&first_cursor);
            db.conn().unwrap().execute(
                "UPDATE global_volumes SET coverage_pending=0,fts_bulk_build=0,scope_authorization_state='authorized',enabled=1", []
            ).unwrap();
        }
        drop(db);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn v2_request_validation_echoes_identity_and_normalizes_query() {
        let (request_id, query, offset) =
            validate_global_search_request(&request("request-7", "  报告  "))
                .expect("valid request");
        assert_eq!(request_id, "request-7");
        assert_eq!(query, "报告");
        assert_eq!(offset, 0);

        let mut unsupported = request("request-8", "report");
        unsupported.version = 1;
        assert_eq!(
            validate_global_search_request(&unsupported),
            Err("global_search_contract_version_unsupported".to_string())
        );
    }

    #[test]
    fn result_state_exposes_collection_completeness() {
        let ready = GlobalIndexStatus {
            platform: "test".to_string(),
            enabled: true,
            status: INDEX_STATUS_READY.to_string(),
            provider_status: None,
            processed_entries: 1,
            collection_complete: true,
            total_entries: 1,
            indexed_volumes: 1,
            ready_volumes: 1,
            pending_volumes: 0,
            last_sync_at: None,
            last_error: None,
        };
        assert_eq!(
            global_search_result_state(true, false, true, &ready, false),
            "pending"
        );
        let mut settled = ready.clone();
        settled.status = "partial".to_string();
        settled.ready_volumes = 0;
        settled.collection_complete = false;
        assert_eq!(
            global_search_result_state(true, false, true, &settled, false),
            "partial"
        );
        settled.pending_volumes = 1;
        assert_eq!(
            global_search_result_state(true, false, true, &settled, false),
            "pending"
        );
        for busy_status in [INDEX_STATUS_DATABASE_BUSY, INDEX_STATUS_SERVICE_BUSY] {
            assert_eq!(
                global_search_result_state(
                    true,
                    false,
                    true,
                    &GlobalIndexStatus {
                        enabled: true,
                        status: busy_status.to_string(),
                        collection_complete: false,
                        ..ready.clone()
                    },
                    false
                ),
                "failed",
                "busy indexes must not be reported as zero-match searches"
            );
        }
        assert_eq!(
            global_search_result_state(
                true,
                false,
                true,
                &GlobalIndexStatus {
                    enabled: true,
                    status: "authorization_required".to_string(),
                    indexed_volumes: 1,
                    pending_volumes: 1,
                    ..ready.clone()
                },
                false
            ),
            "pending",
            "an unconfirmed legacy source must not turn an empty cache into a zero-result claim"
        );
        assert_eq!(
            global_search_result_state(false, false, true, &ready, false),
            "partial"
        );
        assert_eq!(
            global_search_result_state(true, true, true, &ready, false),
            "empty"
        );
        assert_eq!(
            global_search_result_state(false, true, true, &ready, false),
            "complete"
        );
        assert_eq!(
            global_search_result_state(true, false, false, &ready, false),
            "no_source"
        );
        assert_eq!(
            global_search_result_state(
                true,
                false,
                true,
                &GlobalIndexStatus {
                    status: INDEX_STATUS_ERROR.to_string(),
                    ..ready.clone()
                },
                false
            ),
            "failed"
        );
        assert_eq!(
            global_search_result_state(false, true, true, &ready, true),
            "partial"
        );
    }

    #[test]
    fn open_revalidation_helpers_reject_untrusted_provider_and_path_escape() {
        assert!(trusted_global_provider(PROVIDER_RECURSIVE_FALLBACK));
        assert!(!trusted_global_provider("renderer-cache"));
        assert!(path_is_same_or_child("/volume/reports/a.txt", "/volume"));
        assert!(!path_is_same_or_child("/volume-escape/a.txt", "/volume"));
        assert!(path_is_same_or_child("/Users/test/file", "/"));
        assert!(path_is_same_or_child("/", "/"));
        assert!(!path_is_same_or_child("relative", "/"));
        assert!(!path_is_same_or_child("/foo/../bar", "/foo"));
        assert!(!path_is_same_or_child("/Users/test", ""));
    }
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn global_search_parent_browse_reuses_admission_and_rejects_stale_sources() {
        use crate::file_workspace::integration::{types::BrowseOpenRequest, FileWorkspaceRuntime};
        use crate::file_workspace::WorkspacePlatform;
        use crate::platform::macos::quick_look::MacThumbnailService;
        let root = std::env::temp_dir().join(format!("u1-s1-{}", uuid::Uuid::new_v4()));
        let parent = root.join("fixtures");
        fs::create_dir_all(parent.join("child-folder")).unwrap();
        fs::write(parent.join("target.txt"), b"owned fixture").unwrap();
        let db = Database::open(root.join("index.sqlite3")).unwrap();
        let mut volume = crate::global_index::tests::test_volume();
        volume.mount_path = parent.to_string_lossy().into_owned();
        volume.provider = PROVIDER_RECURSIVE_FALLBACK.into();
        db.upsert_global_volume(&volume).unwrap();
        let runtime = FileWorkspaceRuntime::new(
            db.clone(),
            MacThumbnailService::new(root.join("legacy")),
            root.join("cache"),
        )
        .unwrap();
        let platform = if cfg!(windows) {
            WorkspacePlatform::Windows
        } else {
            WorkspacePlatform::Macos
        };
        for name in ["target.txt", "child-folder"] {
            let path = parent.join(name);
            let mut input =
                GlobalEntryInput::from_path(&volume.id, &path, PROVIDER_RECURSIVE_FALLBACK);
            // Native platform IDs exercise exact-object focus; path fallback
            // deliberately exercises parent-only routing on other platforms.
            let native_id = live_native_file_id(&input.path, &fs::symlink_metadata(&path).unwrap());
            if let Some(id) = &native_id {
                input.platform_file_id = id.clone();
            }
            db.upsert_global_entries_batch(&[input.clone()]).unwrap();
            let result = db
                .search_global_entries_snapshot(name, 10, 0)
                .unwrap()
                .results
                .remove(0);
            let request = || BrowseOpenRequest {
                platform,
                routing_hint: "renderer-forged-path".into(),
                display_hint: Some("forged".into()),
                global_entry_id: Some(result.id.clone()),
            };
            let opened = runtime.open_browse(request()).unwrap();
            let page = opened.initial_page.as_ref().unwrap();
            assert!(page.entries.iter().any(|entry| entry.name == name));
            if native_id.is_some() {
                let focused = opened.focus_entry_ref.as_ref().unwrap();
                let resolved = runtime.inner.browse.resolve_entry(focused).unwrap();
                assert_eq!(resolved.path, path);
            } else {
                assert!(opened.focus_entry_ref.is_none());
            }
            assert_ne!(opened.location.display_name, "forged");
            assert_ne!(
                opened.session_id,
                runtime.open_browse(request()).unwrap().session_id
            );
            db.set_global_volume_enabled(&volume.id, false).unwrap();
            assert_eq!(
                runtime.open_browse(request()).unwrap_err(),
                "global_search_source_disabled"
            );
            db.set_global_volume_enabled(&volume.id, true).unwrap();
            db.mark_global_entry_stale(&result.id).unwrap();
            assert_eq!(
                runtime.open_browse(request()).unwrap_err(),
                "global_search_result_not_found"
            );
            db.upsert_global_entries_batch(&[input]).unwrap();
            fs::rename(&path, parent.join(format!("retired-{name}"))).unwrap();
            assert_eq!(
                runtime.open_browse(request()).unwrap_err(),
                "global_search_result_missing"
            );
            if name.ends_with(".txt") {
                fs::write(&path, b"replacement").unwrap();
                if native_id.is_some() {
                    assert_eq!(
                        runtime.open_browse(request()).unwrap_err(),
                        "global_search_result_identity_changed"
                    );
                } else {
                    assert!(runtime
                        .open_browse(request())
                        .unwrap()
                        .focus_entry_ref
                        .is_none());
                }
            }
        }
        runtime.dispose();
        drop(runtime);
        drop(db);
        fs::remove_dir_all(root).unwrap();
    }
}
