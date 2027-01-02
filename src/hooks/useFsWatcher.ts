import { useEffect } from "react";
import { tauriApi, type WatcherReconciliationStatus } from "../api/tauriApi";
import { makeTranslator } from "../i18n";
import { useAppStore } from "../store/useAppStore";
import { useWatcherStatusStore } from "../store/useWatcherStatusStore";
import { registerListenerGroup } from "../utils/registerListenerGroup";
import { readableError } from "../utils/viewHelpers";
import { deriveWatcherPresentation } from "../utils/watcherPresentation";

interface FsWatcherOptions {
  onRefreshData: () => Promise<void>;
  onError?: (message: string) => void;
  enabled?: boolean;
}

export function useFsWatcher({
  onRefreshData,
  onError,
  enabled = true
}: FsWatcherOptions) {
  useEffect(() => {
    if (!enabled) return;

    let disposed = false;
    let statusRefreshTimer: ReturnType<typeof setTimeout> | undefined;
    let cleanup: (() => Promise<void>) | undefined;
    let retry: ReturnType<typeof setTimeout> | undefined;
    let refreshing = false;
    let refreshPending = false;
    const refreshProjection = () => {
      if (disposed) return;
      refreshPending = true;
      // Keep the first event's deadline. During a slow refresh, coalesce
      // subsequent changes into exactly one trailing read.
      if (refreshing || statusRefreshTimer !== undefined) return;
      statusRefreshTimer = setTimeout(async () => {
        statusRefreshTimer = undefined;
        if (disposed) return;
        refreshing = true;
        refreshPending = false;
        try {
          await onRefreshData();
        } catch (error) {
          if (!disposed) onError?.(readableError(error));
        } finally {
          refreshing = false;
          if (refreshPending) refreshProjection();
        }
      }, 100);
    };

    // Ignore stale status events, including ones overtaken by hydration.
    const applyStatus = (status: WatcherReconciliationStatus) => {
      const store = useWatcherStatusStore.getState();
      const previous = store.roots[status.scanRootId];
      store.upsert(status);
      if (previous !== useWatcherStatusStore.getState().roots[status.scanRootId]) refreshProjection();
    };

    const hydrate = async () => {
      try {
        const roots = await tauriApi.listScanRoots();
        if (disposed) return;
        const before = useWatcherStatusStore.getState();
        const advanced = roots.some((root) => root.revision > (before.roots[root.id]?.rootRevision ?? -1));
        before.hydrate(roots);
        const pending = Object.values(useWatcherStatusStore.getState().roots)
          .some((root) => root.needsReconciliation || root.watcherRevision > root.watcherAppliedRevision);
        if (pending || advanced) refreshProjection();
      } catch (error) {
        if (!disposed) onError?.(readableError(error));
      }
    };

    const subscribe = async (attempt: number) => {
      try {
        cleanup = await registerListenerGroup([
          () => tauriApi.onWatcherReconciliationStatus((status) => {
            if (!disposed && status) applyStatus(status);
          }),
          () => tauriApi.onFsWatcherError(() => {
            // Native errors may include private paths. Use localized health copy.
            if (!disposed) {
              onError?.(watcherPartialIndexWarningMessage());
              void hydrate();
            }
          })
        ]);
        if (disposed) return void cleanup();
      } catch (error) {
        if (disposed) return;
        onError?.(readableError(error));
        if (attempt < 2) retry = setTimeout(() => void subscribe(attempt + 1), 1000 * (attempt + 1));
      }
      // Subscribe before the snapshot so changes during startup are visible.
      await hydrate();
    };
    queueMicrotask(() => { if (!disposed) void subscribe(0); });

    return () => {
      disposed = true;
      if (statusRefreshTimer !== undefined) clearTimeout(statusRefreshTimer);
      if (retry !== undefined) clearTimeout(retry);
      void cleanup?.();
    };
  }, [enabled, onError, onRefreshData]);
}

export function watcherPartialIndexWarningMessage() {
  return makeTranslator(useAppStore.getState().language)(deriveWatcherPresentation({ healthStatus: "partial" }).messageKey);
}

export function watcherRetryExhaustedMessage() {
  return makeTranslator(useAppStore.getState().language)(deriveWatcherPresentation({ healthStatus: "retry_exhausted" }).messageKey);
}

export function watcherReconciliationMessage() {
  return makeTranslator(useAppStore.getState().language)(deriveWatcherPresentation({ healthStatus: "reconciliation_required" }).messageKey);
}

export function watcherPermissionMessage() {
  return makeTranslator(useAppStore.getState().language)(deriveWatcherPresentation({ healthStatus: "permission_required" }).messageKey);
}
