import type { GlobalSearchResponse } from "../../types/domain";
import type { Translator } from "../../types/ui";
import { globalIndexStatusTranslationKey } from "../../utils/globalIndexStatus";

/** Presentation of the backend snapshot; this never grants index coverage. */
export function globalSearchFeedback(response: GlobalSearchResponse, t: Translator) {
  if (response.resultState === "no_source") {
    return { title: t("globalSearchNoSourcesTitle"), description: t("globalSearchNoSourcesDesc") };
  }
  if (response.collectionComplete && response.resultState === "empty") {
    return { title: t("commandNoResultsTitle"), description: t("globalSearchReadyEmptyDesc") };
  }
  if (response.indexStatus.status === "partially_searchable") {
    return { title: t("globalIndexStatusPartiallySearchable"), description: t("globalSearchPartiallySearchableDesc") };
  }
  const enabled = response.sourceHealth.filter((source) => source.enabled);
  const statuses = enabled.map((source) => source.status);
  if (!response.collectionComplete && response.resultState === "partial"
    && ["ready", "partial"].includes(response.indexStatus.status)
    && response.indexStatus.pendingVolumes === 0
    && statuses.length > 0 && statuses.every((status) => status === "ready")) {
    return { title: t("globalIndexStatusPartial"), description: t("globalSearchVisibilityPartialDesc") };
  }
  const reportedStatuses = new Set([response.indexStatus.status, ...statuses]);
  const hasStatus = (...codes: string[]) => codes.some((code) => reportedStatuses.has(code));
  if (response.indexStatus.status === "paused" || (statuses.length > 0 && statuses.every((status) => status === "paused"))) {
    return { title: t("globalIndexStatusPaused"), description: t("globalSearchPausedDesc") };
  }
  if (hasStatus("building", "indexing", "syncing")) {
    return { title: t("globalIndexStatusIndexing"), description: t("globalSearchIndexingDesc") };
  }
  if (hasStatus("rebuild_required", "recovery_required")) {
    return { title: t("globalIndexStatusRebuildRequired"), description: t("globalSearchRebuildDesc") };
  }
  if (hasStatus("database_busy")) {
    return { title: t("globalIndexStatusDatabaseBusy"), description: t("globalSearchDatabaseBusyDesc") };
  }
  if (hasStatus("service_busy")) {
    return { title: t("globalIndexStatusServiceBusy"), description: t("globalSearchServiceBusyDesc") };
  }
  if (hasStatus("busy")) {
    return { title: t("globalIndexStatusBusy"), description: t("globalSearchBusyDesc") };
  }
  if (hasStatus("permission_required")) {
    return { title: t("globalIndexStatusPermissionRequired"), description: t("globalSearchPermissionRequiredDesc") };
  }
  if (hasStatus("authorization_required")) {
    return { title: t("globalIndexStatusAuthorizationRequired"), description: t("globalSearchWindowsScopeDesc") };
  }
  // The baseline index completed but incremental change watching failed, so
  // results are real yet frozen. Surface that honestly instead of falling
  // through to a generic "partial" message.
  if (hasStatus("watcher_unavailable")) {
    return { title: t("globalIndexStatusWatcherUnavailable"), description: t("globalSearchWatcherUnavailableDesc") };
  }
  if (hasStatus("fsevents_unavailable")) {
    return { title: t("globalIndexStatusFseventsUnavailable"), description: t("globalSearchWatcherUnavailableDesc") };
  }
  if (hasStatus("spotlight_not_indexed", "spotlight_external_not_indexed")) {
    const status = response.indexStatus.status === "spotlight_external_not_indexed"
      || statuses.includes("spotlight_external_not_indexed")
      ? "spotlight_external_not_indexed"
      : "spotlight_not_indexed";
    return { title: t(globalIndexStatusTranslationKey(status)), description: t("globalSearchNotIndexedDesc") };
  }
  if (hasStatus("discovered")) {
    return { title: t("globalSearchNotIndexedTitle"), description: t("globalSearchNotIndexedDesc") };
  }
  if (hasStatus("spotlight_unavailable")) {
    return { title: t("globalIndexStatusSpotlightUnavailable"), description: t("globalSearchUnavailableDesc") };
  }
  if (hasStatus("error")) {
    return { title: t("globalIndexStatusError"), description: t("globalSearchUnavailableDesc") };
  }
  if (response.resultState === "failed" || hasStatus("offline", "unavailable")) {
    return { title: t("globalIndexStatusUnavailable"), description: t("globalSearchUnavailableDesc") };
  }
  return { title: t("globalIndexStatusPartial"), description: t("globalSearchUnverifiedDesc") };
}
