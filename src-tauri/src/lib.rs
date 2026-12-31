// Mock AppHandle tests also link the desktop dialog backend. Without
// Tauri's Common Controls v6 manifest, Windows cannot load TaskDialogIndirect
// and exits before the first unit test. Production binaries already have it.
#[cfg(all(
    test,
    windows,
    target_env = "msvc",
    feature = "desktop-runtime",
    feature = "performance-test-tauri"
))]
#[link(name = "resource", kind = "static")]
unsafe extern "C" {}

pub mod ai;
pub mod analysis;
pub mod app_control;
pub mod app_updates;
pub mod content;
pub mod db;
pub mod dedupe;
pub mod exit_intent;
pub(crate) mod file_naming;
pub mod file_ops;
pub mod file_workspace;
pub mod fs_safety;
pub mod global_index;
// Native QA deliberately routes database access to disposable roots, so the
// production app-data migration entrypoints are not reachable in that build.
#[cfg_attr(feature = "native-qa", allow(dead_code))]
pub mod identity_migration;
pub mod ids;
#[cfg(all(
    target_os = "windows",
    feature = "desktop-runtime",
    feature = "native-qa"
))]
pub mod native_resident_lifecycle_qa;
pub mod path_filter;
pub mod path_identity;
pub mod platform;
pub(crate) mod recovery;
pub mod resource_governor;
pub mod rule_proposals;
pub mod runtime_capabilities;
pub mod scanner;
pub mod scheduler;
pub mod settings;
pub mod storage_analyzer;
// native-qa binaries use disposable profile roots and intentionally do not
// expose the production data-cleanup entrypoint.
#[cfg_attr(feature = "native-qa", allow(dead_code))]
pub mod uninstall;
pub mod watcher;
pub mod window_auth;
pub mod windows_file_manager;

use db::Database;
use std::path::PathBuf;
#[cfg(not(feature = "native-qa"))]
use tauri::Manager;
use tauri::{AppHandle, Runtime};

pub use ai::classification::{
    cancel_ai_classification, classify_files_with_ai, classify_selected_files_with_ai,
    AIClassificationCancellationToken, AIClassificationOptions, AIClassificationProgressPayload,
};
pub use ai::cleanup::analyze_cleanup_candidates_with_ai;
pub use ai::debug::{debug_ai_classification_once, AIDebugClassificationResult};
pub use ai::settings::{
    get_ai_settings, list_ai_models, list_ai_provider_presets, save_ai_settings,
    test_ai_provider_connection, AISettings,
};
pub use ai::trace::{clear_ai_request_traces, export_ai_request_traces, list_ai_request_traces};
pub use analysis::{
    cancel_analysis_run, get_active_analysis_run, get_analysis_finding, get_analysis_run,
    get_dedupe_authority, list_analysis_detectors, list_analysis_finding_evidence,
    list_analysis_findings, list_analysis_run_detectors, list_analysis_runs, retry_analysis_run,
    revalidate_analysis_finding, set_analysis_finding_decision, start_analysis_run,
    AnalysisDetectorDescriptor, AnalysisRunManager,
};
pub use app_control::{
    acknowledge_main_window_ready, acknowledge_search_navigation, activate_search_result,
    enter_background, get_global_hotkey_status, get_search_window_state,
    hide_search_window_command, mark_main_window_ready, quit_app, register_global_search_hotkey,
    resize_search_window, search_window_ready, ActivateSearchResultRequest, GlobalHotkeyStatus,
    GlobalHotkeyStatusState, MainWindowLifecycleState, MainWindowReadinessState,
    MainWindowSessionState, SearchNavigatePayload, SearchSettingsTarget, SearchView,
    SearchWindowLifecycleState, SearchWindowMutationRequest, SearchWindowPhase,
    SearchWindowResizeRequest, SearchWindowSnapshot,
};
pub use content::*;
pub use db::{
    confirm_classification, correct_classification, create_user_rule_v2, delete_user_rule_v2,
    execute_authoritative_rules_for_paths, execute_rules_for_scope_v2, get_latest_operation_batch,
    get_manual_move_operation_preview, get_manual_rename_operation_preview, get_operation_batch,
    get_operation_logs, get_operation_logs_by_ids, get_operation_previews_by_file_ids,
    get_operation_previews_for_scope, get_operation_previews_for_selection, get_paged_files,
    get_permanent_delete_operation_preview, get_rule_catalog_state, get_stats_summary, init_db,
    insert_file, list_user_rules_v2, search_files, set_user_rule_enabled_v2, update_user_rule_v2,
    upsert_files_by_paths, ClassificationCorrectionRequest, FileLibraryFilter, FileRecordDto,
    FileSearchResult, InsertFileRequest, LibraryFilter, LibraryScope, MaterializationRequirement,
    OperationPreviewDto, OperationPreviewScopeResult, PagedFilesResult, Rule, RuleExecutionMode,
    RuleExecutionSummary, StatsSummary,
};
pub use db::{
    AnalysisDetectorDto, AnalysisFindingDecisionDto, AnalysisFindingDto,
    AnalysisFindingEvidenceDto, AnalysisFindingPageDto, AnalysisRunDto, AnalysisScopeRequest,
    DedupeAuthorityDto, StartAnalysisRunRequest,
};
pub use db::{
    DedupeGroupDto, DedupeGroupMemberDto, DedupeGroupPageDto, DedupeRunDto, DedupeScopeRequest,
    StartDedupeRunRequest,
};
pub use file_ops::{
    cancel_operations, execute_moves, materialize_provider_preview, move_file,
    reconcile_pending_operation_journal, rename_file, resolve_operation_recovery, restore_moves,
    ExecuteMovesByIdRequest, ExecuteMovesRequest, ExecuteMovesResult, FileOperationResult,
    MaterializeProviderRequest, MaterializeProviderResult, OperationCancellationToken,
    OperationLogBatchDto, OperationLogDto, OperationPreviewRequest, OperationProgressPayload,
    OperationSelection, RecoveryActionRequest, RecoveryActionResult, RestoreMovesByIdRequest,
    RestoreMovesRequest, RestoreMovesResult,
};
pub use rule_proposals::{
    apply_rule_proposal, cancel_rule_proposal, create_rule_proposal, delete_rule_proposal,
    get_rule_proposal, list_rule_proposals, preview_rule_proposal, regenerate_rule_proposal,
    replace_rule_proposal_candidate, resolve_rule_proposal_exact_impact,
    RuleProposalGenerationManager,
};
pub use runtime_capabilities::{get_runtime_capabilities, RuntimeCapabilities};
pub use scanner::{
    cancel_scan, cancel_scan_run, create_scan_job_id, get_managed_scan_snapshot,
    get_scan_root_health, get_scan_run, list_scan_roots, list_scan_runs,
    resume_pending_dedupe_dispatches, retry_interrupted_scan, scan_directory, start_managed_scan,
    ManagedScanEvent, ManagedScanRequest, ManagedScanSnapshotDto, ManagedScanStartDto,
    ScanBatchPayload, ScanJobManager, ScanProgressPayload, ScanRootDto, ScanRunDto, ScanSessionDto,
    ScanSessionRootDto, ScanSummary, ScannedEntry,
};
pub use settings::{
    get_app_settings, get_settings, get_versioned_app_settings, save_app_settings,
    save_app_settings_cas, save_settings, AppSettings, OrganizeRootMode, SaveSettingsRequest,
    VersionedAppSettings,
};
pub use storage_analyzer::{
    cancel_cleanup_restore, cancel_storage_cleanup_scan, get_storage_cleanup_candidate_page,
    get_storage_cleanup_scan_status, is_main_window_label_for_test, list_cleanup_trash_batches,
    move_cleanup_candidates_to_safe_trash, preview_cleanup_candidates, preview_cleanup_operations,
    preview_cleanup_restore_item_for_test, preview_restore_cleanup_trash,
    restore_cleanup_trash_items, reveal_storage_candidate, run_cleanup_restore_job_for_test,
    start_storage_cleanup_scan, CleanupActionKind, CleanupExecutionLog, CleanupExecutionResult,
    CleanupFindingSelection, CleanupPreviewItem, CleanupRestoreJobStatus, CleanupRestoreLog,
    CleanupRestorePreview, CleanupRestorePreviewItem, CleanupRestoreProgressPayload,
    CleanupRestoreResult, CleanupRestoreState, CleanupRestoreTestOutcome, CleanupTier,
    CleanupTrashBatch, CleanupTrashItem, ReviewFindingConfirmation, StorageAnalysis,
    StorageCandidate, StorageCleanupCompleted, StorageCleanupJobMessage, StorageCleanupProgress,
    StorageCleanupScanStatus, StorageCleanupState,
};
pub use watcher::{
    setup_file_watcher, FileWatchEvent, FileWatcherManager, WatcherErrorEvent, WatcherReadyEvent,
};

#[cfg(feature = "native-qa")]
fn validate_native_qa_profile_root(profile_root: Option<PathBuf>) -> Result<PathBuf, String> {
    profile_root
        .filter(|path| path.is_absolute())
        .ok_or_else(|| {
            "ZC_NATIVE_QA_PROFILE_ROOT must be an absolute path for native-qa; refusing regular user profile"
                .to_string()
        })
}

/// QA callers must never fall back to the real user's app-data directory.
#[cfg(feature = "native-qa")]
pub fn native_qa_profile_root() -> Result<PathBuf, String> {
    validate_native_qa_profile_root(
        std::env::var_os("ZC_NATIVE_QA_PROFILE_ROOT").map(PathBuf::from),
    )
}

pub fn database_path<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    #[cfg(feature = "native-qa")]
    {
        let _ = app;
        Ok(native_qa_profile_root()?.join("fylura.sqlite3"))
    }

    #[cfg(not(feature = "native-qa"))]
    {
        let dir = app
            .path()
            .app_data_dir()
            .map_err(|error| error.to_string())?;
        let data_root = dirs::data_dir()
            .ok_or_else(|| "Fylura application data root is unavailable".to_string())?;
        identity_migration::migrate_legacy_database(&data_root, &dir)?;
        Ok(dir.join("fylura.sqlite3"))
    }
}

#[cfg(all(test, feature = "native-qa"))]
mod native_qa_profile_guard_tests {
    use super::validate_native_qa_profile_root;
    use std::path::PathBuf;

    #[test]
    fn rejects_missing_or_relative_qa_root_without_fallback() {
        assert!(validate_native_qa_profile_root(None).is_err());
        assert!(validate_native_qa_profile_root(Some(PathBuf::from("relative-qa-root"))).is_err());
    }

    #[test]
    fn admits_an_absolute_disposable_qa_root() {
        let root = std::env::temp_dir().join("fylura-qa-root-validation-only");
        assert_eq!(
            validate_native_qa_profile_root(Some(root.clone())).unwrap(),
            root
        );
    }
}

pub fn open_database<R: Runtime>(app: &AppHandle<R>) -> Result<Database, String> {
    Database::open(database_path(app)?).map_err(|error| error.to_string())
}
