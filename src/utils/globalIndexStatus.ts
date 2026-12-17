import type { GlobalIndexStatusCode } from "../types/domain";
import type { Translator } from "../types/ui";

export type GlobalIndexStatusTranslationKey = Parameters<Translator>[0];

const statusTranslationKeys: Record<string, GlobalIndexStatusTranslationKey> = {
  discovered: "globalIndexStatusDiscovered",
  building: "globalIndexStatusIndexing",
  indexing: "globalIndexStatusIndexing",
  partially_searchable: "globalIndexStatusPartiallySearchable",
  syncing: "globalIndexStatusSyncing",
  ready: "globalIndexStatusReady",
  partial: "globalIndexStatusPartial",
  paused: "globalIndexStatusPaused",
  rebuild_required: "globalIndexStatusRebuildRequired",
  recovery_required: "globalIndexStatusRebuildRequired",
  permission_required: "globalIndexStatusPermissionRequired",
  authorization_required: "globalIndexStatusAuthorizationRequired",
  busy: "globalIndexStatusBusy",
  database_busy: "globalIndexStatusDatabaseBusy",
  service_busy: "globalIndexStatusServiceBusy",
  spotlight_unavailable: "globalIndexStatusSpotlightUnavailable",
  spotlight_not_indexed: "globalIndexStatusSpotlightNotIndexed",
  spotlight_external_not_indexed: "globalIndexStatusSpotlightExternalNotIndexed",
  fsevents_unavailable: "globalIndexStatusFseventsUnavailable",
  watcher_unavailable: "globalIndexStatusWatcherUnavailable",
  offline: "globalIndexStatusUnavailable",
  unavailable: "globalIndexStatusUnavailable",
  error: "globalIndexStatusError",
};

export function globalIndexStatusTranslationKey(status: string | GlobalIndexStatusCode): GlobalIndexStatusTranslationKey {
  return statusTranslationKeys[status] ?? "globalIndexStatusUnknown";
}

export function globalIndexStatusText(
  status: string | GlobalIndexStatusCode,
  t: Translator,
): string {
  return t(globalIndexStatusTranslationKey(status));
}
