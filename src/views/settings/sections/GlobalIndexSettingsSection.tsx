import { IndexCoverageSettings } from "./IndexCoverageSettings";
import { useState } from "react";
import { Play } from "lucide-react";
import type { GlobalIndexSource, GlobalIndexStatus } from "../../../types/domain";
import type { Translator } from "../../../types/ui";
import { buttonSecondary, cn } from "../../../utils/tw";
import { displayPathWithoutNamespace, compactPath } from "../../../utils/viewHelpers";
import { compactInteractiveRow, ConfirmDialog, quietText } from "../../shared/ui";
import type { GlobalIndexLoadState } from "../controllers/useSettingsGlobalIndexController";
import { SettingsEmptyState, SettingsInlineMessage, SettingsSection, SettingsSwitchControl } from "../components/SettingsPrimitives";

export interface GlobalIndexSettingsSectionProps {
  t: Translator;
  status: GlobalIndexStatus | null;
  sources: GlobalIndexSource[];
  loadState: GlobalIndexLoadState;
  loadError: string | null;
  isLoading: boolean;
  isUpdating: boolean;
  statusText: (status: string) => string;
  providerStatusText: (status: string | null | undefined) => string | null;
  errorText: (error: string | null | undefined) => string | null;
  onAction: (action: () => Promise<void>, successMessage: string) => void;
}

function statusNeedsAttention(status: GlobalIndexStatus | null) {
  return Boolean(
    status?.status === "error"
      || status?.status === "offline"
      || status?.status === "unavailable"
      || status?.status === "busy"
      || status?.status === "database_busy"
      || status?.status === "service_busy"
      || status?.status === "rebuild_required"
      || status?.status === "recovery_required"
      || status?.status === "watcher_unavailable"
      || status?.status === "permission_required"
      || status?.status === "authorization_required"
      || status?.status === "spotlight_not_indexed"
      || status?.status === "spotlight_external_not_indexed"
      || status?.status === "spotlight_unavailable"
      || status?.status === "fsevents_unavailable"
      || status?.lastError
      || status?.providerStatus?.includes("service_unavailable")
  );
}

export function GlobalIndexSettingsSection({
  t,
  status,
  sources,
  loadState,
  loadError,
  isLoading,
  isUpdating,
  statusText,
  providerStatusText,
  errorText,
  onAction
}: GlobalIndexSettingsSectionProps) {
  const [authorizationSourceId, setAuthorizationSourceId] = useState<string | null>(null);
  const hasSources = sources.length > 0;
  const isWindowsFixedNtfsVolume = (source: GlobalIndexSource) =>
    source.volume.platform === "windows"
      && source.volume.driveKind === "fixed"
      && source.volume.filesystemType.trim().toLowerCase() === "ntfs";
  const hasWindowsUnsupportedCapabilityError = (source: GlobalIndexSource) =>
    source.volume.lastError === "windows_global_index_unstable_volume_identity"
      || source.volume.lastError?.startsWith("windows_global_index_unsupported_") === true
      || source.volume.lastError === "windows_global_index_usn_journal_support_not_advertised";
  const isUnsupportedWindowsSource = (source: GlobalIndexSource) =>
    source.volume.platform === "windows"
      && (source.volume.provider === "windows_unsupported"
        || (source.volume.provider === "windows_recursive_fallback" && hasWindowsUnsupportedCapabilityError(source)));
  const canRequestWindowsAuthorization = (source: GlobalIndexSource) =>
    isWindowsFixedNtfsVolume(source)
      && !isUnsupportedWindowsSource(source)
      && ["windows_mft_usn", "windows_recursive_fallback"].includes(source.volume.provider);
  const sourceAuthorized = (source: GlobalIndexSource) =>
    source.volume.platform !== "windows"
      || (source.volume.scopeAuthorizationState === "authorized" && !isUnsupportedWindowsSource(source));
  const hasEnabledSource = sources.some((source) => source.volume.enabled && sourceAuthorized(source));
  const hasUnconfirmedWindowsSource = sources.some((source) =>
    canRequestWindowsAuthorization(source) && source.volume.scopeAuthorizationState !== "authorized"
  );
  const showLoading = isLoading || loadState === "loading";
  const sourceState = !hasSources
    ? "no_source"
    : !hasEnabledSource
      ? hasUnconfirmedWindowsSource ? "authorization_required" : "unavailable"
      : status?.status ?? "unknown";
  const attention = !hasEnabledSource || !status || statusNeedsAttention(status);
  const busy = ["service_busy", "database_busy", "busy"].includes(sourceState);
  const active = sources.some(source => source.volume.enabled && source.canPause)
    || ["indexing", "syncing"].includes(sourceState);
  const coverageLimited = status?.status === "partial" && status.pendingVolumes === 0
    && hasEnabledSource && sources.every(({ volume }) => !volume.enabled || volume.indexStatus === "ready");
  const progressLabel = status?.collectionComplete ? t("globalIndexCollectionComplete")
    : coverageLimited ? t("globalIndexCoverageLimited")
    : active || sourceState === "partially_searchable" ? t("globalIndexCollectionCollecting") : null;
  const startText = t(busy ? "globalIndexRetry" : "globalIndexStart");
  const detail = cn(quietText, "block break-words");
  const partial = Boolean(
    status?.status === "partial"
      || status?.status === "partially_searchable"
      || (status && !status.collectionComplete && status.status !== "indexing" && status.status !== "syncing")
      || (status && status.pendingVolumes > 0)
  );
  const sourceStatusText = (source: GlobalIndexSource) => {
    if (isUnsupportedWindowsSource(source)) return t("globalIndexSourceUnsupported");
    if (canRequestWindowsAuthorization(source)) {
      if (source.volume.scopeAuthorizationState === "not_authorized") return t("globalIndexSourceDiscoveredNotEnabled");
      if (source.volume.scopeAuthorizationState === "legacy_confirmation_required") return t("globalIndexSourceLegacyConfirmationRequired");
      if (source.volume.scopeAuthorizationState === "authorized" && source.volume.enabled && source.volume.indexStatus === "discovered") {
        return t("globalIndexSourceAuthorizedWaiting");
      }
    }
    return statusText(source.volume.indexStatus);
  };
  const setSourceEnabled = (source: GlobalIndexSource, enabled: boolean) => {
    const needsAuthorization = canRequestWindowsAuthorization(source)
      && source.volume.scopeAuthorizationState !== "authorized";
    if (enabled && needsAuthorization) {
      setAuthorizationSourceId(source.volume.id);
      return;
    }
    onAction(
      () => import("../../../api/tauriApi").then(({ tauriApi }) => tauriApi.setGlobalIndexSourceEnabled(source.volume.id, enabled)),
      t("settingsSavedInline")
    );
  };
  return (
    <SettingsSection id="settings-global-index" title={t("globalIndexTitle")} description={t("globalIndexDesc")}>
      <IndexCoverageSettings t={t} sources={sources} loadingSources={loadState === "loading"} statusText={statusText} disabled={isUpdating || loadState !== "loaded"} />
      {loadState === "error" ? (
        <SettingsInlineMessage tone="warning" role="alert" status="load_failed">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <strong>{t("globalIndexStatus")}</strong>
            <span>{t("globalIndexLoadFailed")}</span>
          </div>
          <span className={quietText}>{loadError ?? t("globalIndexStatusUnknown")}</span>
        </SettingsInlineMessage>
      ) : showLoading ? (
        <SettingsEmptyState title={t("globalIndexLoading")} description={t("globalIndexLoadingDesc")} />
      ) : (
        <div className="grid min-w-0 gap-3">
          <ConfirmDialog
            open={authorizationSourceId !== null}
            tone="warning"
            title={t("globalIndexAuthorizeTitle")}
            description={t("globalIndexFullDiskConfirm")}
            confirmLabel={t("globalIndexAuthorizeAction")}
            cancelLabel={t("cancel")}
            isProcessing={isUpdating}
            onCancel={() => setAuthorizationSourceId(null)}
            onConfirm={() => {
              const sourceId = authorizationSourceId;
              setAuthorizationSourceId(null);
              if (!sourceId) return;
              onAction(
                () => import("../../../api/tauriApi").then(({ tauriApi }) => tauriApi.authorizeGlobalIndexSource(sourceId, true)),
                t("globalIndexAuthorizationSaved")
              );
            }}
          />
          {!hasSources ? (
            <SettingsInlineMessage tone="warning" role="status" status="no_source">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <strong>{t("globalIndexStatus")}</strong>
                <span>{t("globalIndexStatusUnavailable")}</span>
              </div>
              <span className={quietText}>{t("globalIndexNoSources")}</span>
              <span className={quietText}>{t("globalIndexNoSourcesDesc")}</span>
              {status ? (
                <span className={quietText}>
                  {t("globalIndexProcessed")}: {(status.processedEntries ?? status.totalEntries).toLocaleString()}{progressLabel && <> · {progressLabel}</>}
                </span>
              ) : null}
              {status?.providerStatus ? <span className={quietText}>{t("globalIndexProvider")}: {providerStatusText(status.providerStatus)}</span> : null}
              {status?.lastError ? <span className={quietText}>{errorText(status.lastError)}</span> : null}
            </SettingsInlineMessage>
          ) : !hasEnabledSource ? (
            <SettingsInlineMessage tone="warning" role="status" status={hasUnconfirmedWindowsSource ? "authorization_required" : "unavailable"}>
              <div className="flex flex-wrap items-center justify-between gap-2">
                <strong>{t("globalIndexStatus")}</strong>
                <span>{hasUnconfirmedWindowsSource ? t("globalIndexStatusAuthorizationRequired") : t("globalIndexStatusUnavailable")}</span>
              </div>
              <span className={quietText}>{hasUnconfirmedWindowsSource ? t("globalIndexAuthorizationRequiredDesc") : t("globalIndexAllSourcesDisabled")}</span>
              {!hasUnconfirmedWindowsSource ? <span className={quietText}>{t("globalIndexAllSourcesDisabledDesc")}</span> : null}
            </SettingsInlineMessage>
          ) : status?.providerStatus?.includes("service_unavailable") ? (
            <SettingsInlineMessage tone="warning" role="alert">
              <strong>{t("globalIndexServiceUnavailable")}</strong>
              <span>{t("globalIndexServiceUnavailableDesc")}</span>
              {providerStatusText(status.providerStatus) ? <span>{providerStatusText(status.providerStatus)}</span> : null}
            </SettingsInlineMessage>
          ) : null}
          {hasSources && hasEnabledSource ? (
            <SettingsInlineMessage status={sourceState} tone={attention ? "warning" : partial ? "info" : "success"} role={attention ? "alert" : "status"}>
              <div className="flex flex-wrap items-center justify-between gap-2">
                <strong>{t("globalIndexStatus")}</strong>
                <span>{status ? statusText(status.status) : t("globalIndexStatusUnknown")}</span>
              </div>
              {status ? (
                <span className={detail}>
                  {t("globalIndexProcessed")}: {(status.processedEntries ?? status.totalEntries).toLocaleString()}{progressLabel && <> · {progressLabel}</>} · {t("globalIndexSources")}: {status.indexedVolumes.toLocaleString()}
                </span>
              ) : null}
              {status?.providerStatus && providerStatusText(status.providerStatus) ? <span className={detail}>{t("globalIndexProvider")}: {providerStatusText(status.providerStatus)}</span> : null}
              {status?.lastError ? <span className={detail}>{errorText(status.lastError)}</span> : null}
            </SettingsInlineMessage>
          ) : null}
          {hasSources && hasEnabledSource ? (
            <div className="flex flex-wrap gap-2">
              {active && status?.status !== "paused" ? (
                <button className={buttonSecondary} onClick={() => onAction(() => import("../../../api/tauriApi").then(({ tauriApi }) => tauriApi.pauseGlobalIndex()), t("globalIndexPause"))} disabled={isUpdating}>
                  {t("globalIndexPause")}
                </button>
              ) : status?.status === "paused" ? (
                <button className={buttonSecondary} onClick={() => onAction(() => import("../../../api/tauriApi").then(({ tauriApi }) => tauriApi.resumeGlobalIndex()), t("globalIndexResume"))} disabled={isUpdating}>
                  {t("globalIndexResume")}
                </button>
              ) : (
                <button className={buttonSecondary} onClick={() => onAction(() => import("../../../api/tauriApi").then(({ tauriApi }) => tauriApi.startGlobalIndex()), startText)} disabled={isUpdating}>
                  {startText}
                </button>
              )}
            </div>
          ) : null}
          {sources.some((source) => source.volume.platform === "windows") ? <SettingsInlineMessage tone="info" role="status">
            {t("globalSearchWindowsScopeDesc")}
          </SettingsInlineMessage> : null}
          <div data-global-index-sources-state={loadState === "loaded" ? hasSources ? "available" : "no_source" : "unknown"} className="grid gap-2">
            {sources.map((source) => (
              <div key={source.volume.id} data-settings-item className={cn(compactInteractiveRow(), "px-3 py-2")}>
                <div className="grid min-w-0 gap-3 min-[841px]:grid-cols-[minmax(0,1fr)_auto] min-[841px]:items-center">
                  <div className="min-w-0 text-left">
                    <strong className="block truncate text-sm font-medium text-[var(--zc-text-primary)]">{source.volume.displayName}</strong>
                    <span className="block truncate text-xs leading-5 text-[var(--zc-text-tertiary)]" title={displayPathWithoutNamespace(source.volume.mountPath)}>
                      {compactPath(source.volume.mountPath, 72)} · {sourceStatusText(source)} · {source.volume.entryCount.toLocaleString()}
                    </span>
                    {isUnsupportedWindowsSource(source) ? (
                      <span
                        className="block whitespace-normal text-xs leading-5 text-[var(--zc-warning-text)]"
                        data-global-index-source-capability-error={source.volume.lastError ?? "windows_global_index_native_provider_unsupported"}
                      >
                        {errorText(source.volume.lastError) ?? t("globalIndexErrorWindowsVolumeUnsupported")}
                      </span>
                    ) : null}
                  </div>
                  {loadState === "loaded" ? (
                    <div className="flex flex-wrap items-center justify-start gap-2 min-[841px]:justify-end">
                      <SettingsSwitchControl
                        id={`global-index-source-${source.volume.id}`}
                        checked={source.volume.enabled && sourceAuthorized(source)}
                        label={isUnsupportedWindowsSource(source)
                          ? t("globalIndexSourceUnsupported")
                          : source.volume.enabled && (sourceAuthorized(source) || !isWindowsFixedNtfsVolume(source))
                            ? t("globalIndexEnabled")
                            : canRequestWindowsAuthorization(source) && source.volume.scopeAuthorizationState !== "authorized"
                              ? t("globalIndexAuthorizationRequiredDesc")
                              : t("globalIndexDisabled")}
                        disabled={isUpdating
                          || isUnsupportedWindowsSource(source)
                          || (source.volume.platform === "windows" && !canRequestWindowsAuthorization(source) && !source.volume.enabled)}
                        onChange={(enabled) => setSourceEnabled(source, enabled)}
                      />
                      <button className={cn(buttonSecondary, "min-h-8 px-3 py-1.5 text-xs")} onClick={() => onAction(() => import("../../../api/tauriApi").then(({ tauriApi }) => tauriApi.rebuildGlobalIndexSource(source.volume.id)), t("globalIndexRebuild"))} disabled={isUpdating || source.canPause || !source.canRebuild || !sourceAuthorized(source)}>
                        <Play size={14} />
                        <span>{t("globalIndexRebuild")}</span>
                      </button>
                    </div>
                  ) : null}
                </div>
              </div>
            ))}
          </div>
        </div>
      )}
    </SettingsSection>
  );
}
