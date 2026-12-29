import { displayPathWithoutNamespace } from "../../utils/viewHelpers";
import { useCallback, useEffect, useMemo, useRef, useState, type RefObject } from "react";
import { ChevronRight, Folder, RotateCcw, ShieldCheck, SlidersHorizontal, Trash2 } from "lucide-react";
import { FileTypeIcon } from "../../components/FileTypeIcon";
import { fileKindToken } from "../fileLibrary/presentation/fileKind";
import type { PresentationEntry } from "../fileLibrary/presentation/contracts";
import { tauriApi } from "../../api/tauriApi";
import { useI18nContext } from "../../contexts/AppContexts";
import { useMediaQuery } from "../../hooks/useMediaQuery";
import { useOperationQueueStore } from "../../store/useOperationQueueStore";
import type { CleanupRestorePreviewItem, CleanupTrashBatch, CleanupTrashItem, OperationLog, RecoveryAction } from "../../types/domain";
import type { Translator } from "../../types/ui";
import { formatBytes } from "../../utils/format";
import { useFileMutationUnavailableCode } from "../../utils/fileMutationCapability";
import { buttonGhost, cn, contentPanel, emptyState, focusVisibleState, buttonPrimary, selectedFocusVisibleState, selectedSurface } from "../../utils/tw";
import { OperationProgressPanel } from "../timeline/TimelineView";
import { ConfirmDialog, MetricStrip, mutedText, pageSurface } from "../shared/ui";
import { DelayedStatus } from "../shared/DelayedStatus";
import { HistoryBatchList, operationDisplayName } from "../history/HistoryBatchList";
import { CleanupInspector, HistoryInspector, cleanupStatusLabel } from "../history/HistoryInspector";
import { HistorySearchField } from "../history/HistorySearchField";
import {
  cleanupBatchRestorableCount,
  filterCleanupBatches,
  filterHistoryBatches,
  groupCleanupBatches,
  groupOperationLogs,
  historyTime,
  isActiveCleanupTrashItem,
  isActiveSafeTrashLog,
  isRestorableCleanupTrashItem,
  isRestorableLog,
  resolveCleanupRestoreSelection,
  resolveHistorySummary,
  resolveOperationRestoreSelection,
  reconcileRestorableOperationSelection,
  restoreEligibility,
  selectionForOperationBatch,
  type HistoryFilter,
  type CleanupPreviewAuthority,
  type CleanupPreviewState,
  type OperationHistoryBatch
} from "../history/historyModel";

type ViewFilter = HistoryFilter | "cleanup";

type CleanupPreviewRecord = {
  state: CleanupPreviewState;
  items: CleanupRestorePreviewItem[];
  error: string;
};

function replace(text: string, values: Record<string, string | number>) {
  return Object.entries(values).reduce((result, [key, value]) => result.replace(`{${key}}`, String(value)), text);
}

function formatDate(value: string, t: Translator) {
  const timestamp = historyTime(value);
  if (!timestamp) return t("historyTimeUnavailable");
  return new Intl.DateTimeFormat(undefined, {
    year: "numeric",
    month: "short",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit"
  }).format(new Date(timestamp));
}

export function RestoreView({ safeTrashOnly = false }: { safeTrashOnly?: boolean } = {}) {
  const { t } = useI18nContext();
  const operationLogs = useOperationQueueStore((state) => state.operationLogs);
  const logs = useMemo(() => safeTrashOnly
    ? operationLogs.filter(isActiveSafeTrashLog)
    : operationLogs, [operationLogs, safeTrashOnly]);
  const requestedCleanupBatchId = useOperationQueueStore((state) => state.requestedCleanupBatchId);
  const requestedHistoryBatchId = useOperationQueueStore((state) => state.requestedHistoryBatchId);
  const restoreIntent = useOperationQueueStore((state) => state.restoreIntent);
  const prepareOperationRestoreIntent = useOperationQueueStore((state) => state.prepareOperationRestoreIntent);
  const prepareCleanupRestoreIntent = useOperationQueueStore((state) => state.prepareCleanupRestoreIntent);
  const confirmOperationRestore = useOperationQueueStore((state) => state.confirmOperationRestore);
  const confirmCleanupRestore = useOperationQueueStore((state) => state.confirmCleanupRestore);
  const invalidateRestoreIntent = useOperationQueueStore((state) => state.invalidateRestoreIntent);
  const refreshOperationLogs = useOperationQueueStore((state) => state.refreshOperationLogs);
  const operationProgress = useOperationQueueStore((state) => state.operationProgress);
  const activeOperationKind = useOperationQueueStore((state) => state.activeOperationKind);
  const isOperationCanceling = useOperationQueueStore((state) => state.isOperationCanceling);
  const cancelOperations = useOperationQueueStore((state) => state.cancelOperations);
  const cancelCleanupRestore = useOperationQueueStore((state) => state.cancelCleanupRestore);
  const cleanupRestoreProgress = useOperationQueueStore((state) => state.cleanupRestoreProgress);
  const cleanupRestoreResult = useOperationQueueStore((state) => state.cleanupRestoreResult);
  const lastRestoreResult = useOperationQueueStore((state) => state.lastRestoreResult);
  const lastRestoreSummary = useOperationQueueStore((state) => state.lastRestoreSummary);
  const restoreError = useOperationQueueStore((state) => state.restoreError);
  const cleanupRestoreError = useOperationQueueStore((state) => state.cleanupRestoreError);
  const restoreTechnicalError = useOperationQueueStore((state) => state.restoreTechnicalError);
  const [cleanupBatches, setCleanupBatches] = useState<CleanupTrashBatch[]>([]);
  const [cleanupPreviewByBatch, setCleanupPreviewByBatch] = useState<Record<string, CleanupPreviewRecord>>({});
  const [operationLoadState, setOperationLoadState] = useState<"loading" | "ready" | "failed">("loading");
  const [cleanupLoadState, setCleanupLoadState] = useState<"loading" | "ready" | "failed">("loading");
  const [cleanupLoadError, setCleanupLoadError] = useState("");
  const [activeBatchId, setActiveBatchId] = useState("");
  const [activeCleanupBatchId, setActiveCleanupBatchId] = useState("");
  const [selectedOperationIds, setSelectedOperationIds] = useState<Set<string>>(new Set());
  const [selectedCleanupIds, setSelectedCleanupIds] = useState<Set<string>>(new Set());
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<ViewFilter>("all");
  const [trashTab, setTrashTab] = useState<"all" | "ops" | "cleanup">("all");
  const [confirmOpen, setConfirmOpen] = useState(false);
  const [moreFiltersOpen, setMoreFiltersOpen] = useState(false);
  const [isPreparing, setIsPreparing] = useState(false);
  const [narrowPane, setNarrowPane] = useState<"list" | "details">("list");
  const [showTechnicalDetails, setShowTechnicalDetails] = useState(false);
  const mutationUnavailable = useFileMutationUnavailableCode();
  const confirmTriggerRef = useRef<HTMLButtonElement | null>(null);
  const pageScrollRef = useRef<HTMLDivElement | null>(null);
  const historyListRef = useRef<HTMLDivElement | null>(null);
  const cleanupListRef = useRef<HTMLDivElement | null>(null);
  const moreFiltersTriggerRef = useRef<HTMLButtonElement | null>(null);
  const moreFiltersRef = useRef<HTMLDivElement | null>(null);
  const cleanupRefreshGeneration = useRef(0);
  const isNarrow = useMediaQuery("(max-width: 1023px)");

  const operationBatches = useMemo(() => {
    const grouped = groupOperationLogs(logs);
    return filterHistoryBatches(grouped, query, filter === "cleanup" ? "all" : filter);
  }, [filter, logs, query]);
  const cleanupPreviewItems = useMemo(
    () => Object.values(cleanupPreviewByBatch).flatMap((record) => record.state === "ready" ? record.items : []),
    [cleanupPreviewByBatch]
  );
  const cleanupPreviewById = useMemo(
    () => new Map(cleanupPreviewItems.map((item) => [item.id, item])),
    [cleanupPreviewItems]
  );
  const cleanupAuthoritiesById = useMemo(() => {
    const authorities = new Map<string, CleanupPreviewAuthority>();
    for (const batch of cleanupBatches) {
      const record = cleanupPreviewByBatch[batch.id];
      const previewById = new Map((record?.items ?? []).map((item) => [item.id, item]));
      for (const item of batch.items) {
        authorities.set(item.id, {
          state: record?.state ?? "unavailable",
          preview: record?.state === "ready" ? previewById.get(item.id) : undefined,
          error: record?.error || null
        });
      }
    }
    return authorities;
  }, [cleanupBatches, cleanupPreviewByBatch]);
  const cleanup = useMemo(
    () => filterCleanupBatches(groupCleanupBatches(cleanupBatches), query, cleanupPreviewItems, cleanupAuthoritiesById),
    [cleanupAuthoritiesById, cleanupBatches, cleanupPreviewItems, query]
  );
  const activeBatch = operationBatches.find((batch) => batch.id === activeBatchId);
  const activeCleanupBatch = cleanup.find((batch) => batch.id === activeCleanupBatchId) ?? (safeTrashOnly ? cleanup[0] : undefined);
  const operationSelection = useMemo(
    () => resolveOperationRestoreSelection(logs, selectedOperationIds),
    [logs, selectedOperationIds]
  );
  const cleanupSelection = useMemo(
    () => resolveCleanupRestoreSelection(cleanupBatches.flatMap((batch) => batch.items), selectedCleanupIds, cleanupAuthoritiesById),
    [cleanupAuthoritiesById, cleanupBatches, selectedCleanupIds]
  );
  const selectedCleanupItems = useMemo(
    () => cleanup.flatMap((batch) => batch.items).filter((item) => selectedCleanupIds.has(item.id)),
    [cleanup, selectedCleanupIds]
  );
  const selectedMode = selectedOperationIds.size > 0 ? "operation_logs" : selectedCleanupIds.size > 0 ? "cleanup_trash" : null;
  const selectedResolution = selectedMode === "operation_logs" ? operationSelection : cleanupSelection;
  const selectedCount = selectedResolution.selectedCount;
  const executableCount = selectedResolution.executableCount;
  const excludedCount = selectedResolution.excludedCount;
  const summary = useMemo(
    () => resolveHistorySummary(logs, cleanupBatches.flatMap((batch) => batch.items), cleanupPreviewItems, cleanupAuthoritiesById),
    [cleanupAuthoritiesById, cleanupBatches, cleanupPreviewItems, logs]
  );
  const restoreProgress = operationProgress?.kind === "restore" ? operationProgress : null;
  const busy = Boolean(restoreProgress) || Boolean(cleanupRestoreProgress) || isPreparing || activeOperationKind === "restore";
  const showCleanup = filter === "cleanup";
  const visibleError = selectedMode === "cleanup_trash" ? cleanupRestoreError : restoreError;

  const loadCleanupPreview = useCallback(async (batchId: string, generation = cleanupRefreshGeneration.current) => {
    setCleanupPreviewByBatch((current) => ({
      ...current,
      [batchId]: { state: "loading", items: [], error: "" }
    }));
    try {
      const preview = await tauriApi.previewRestoreCleanupTrash(batchId);
      if (generation !== cleanupRefreshGeneration.current) return;
      setCleanupPreviewByBatch((current) => ({
        ...current,
        [batchId]: { state: "ready", items: preview.items, error: "" }
      }));
      return true;
    } catch (error) {
      if (generation !== cleanupRefreshGeneration.current) return false;
      const message = error instanceof Error ? error.message : String(error);
      setCleanupPreviewByBatch((current) => ({
        ...current,
        [batchId]: { state: "failed", items: [], error: message }
      }));
      return false;
    }
  }, []);

  const resolveRecoveryAction = useCallback(async (log: OperationLog, action: RecoveryAction, targetPath?: string) => {
    await tauriApi.resolveOperationRecovery(log.id, action, targetPath);
    await refreshOperationLogs();
  }, [refreshOperationLogs]);

  const loadOperationHistory = useCallback(async () => {
    setOperationLoadState("loading");
    try {
      await refreshOperationLogs();
      setOperationLoadState("ready");
    } catch {
      setOperationLoadState("failed");
    }
  }, [refreshOperationLogs]);

  const refreshCleanup = useCallback(async () => {
    const generation = cleanupRefreshGeneration.current + 1;
    cleanupRefreshGeneration.current = generation;
    try {
      setCleanupLoadState("loading");
      setCleanupLoadError("");
      const batches = await tauriApi.listCleanupTrashBatches();
      if (generation !== cleanupRefreshGeneration.current) return;
      setCleanupLoadState("ready");
      setCleanupBatches(batches);
      setCleanupPreviewByBatch(Object.fromEntries(batches.map((batch) => [batch.id, { state: "loading", items: [], error: "" }])));
      const results = await Promise.all(batches.map((batch) => loadCleanupPreview(batch.id, generation)));
      if (generation === cleanupRefreshGeneration.current && results.some((result) => result === false)) {
        setCleanupLoadError(t("cleanupPreviewFailed"));
      }
    } catch (error) {
      if (generation !== cleanupRefreshGeneration.current) return;
      setCleanupLoadState("failed");
      setCleanupLoadError(error instanceof Error ? error.message : String(error));
      setCleanupBatches([]);
      setCleanupPreviewByBatch({});
    }
  }, [loadCleanupPreview, t]);

  useEffect(() => {
    void loadOperationHistory();
    void refreshCleanup();
  }, [loadOperationHistory, refreshCleanup]);

  useEffect(() => {
    const count = cleanupLoadState === "ready" && operationLoadState === "ready"
      ? cleanupBatches.reduce((sum, batch) => sum + batch.items.filter(isActiveCleanupTrashItem).length, 0)
      : null;
    window.dispatchEvent(new CustomEvent("zc:cleanup-trash-count", { detail: count }));
  }, [cleanupLoadState, operationLoadState, cleanupBatches]);

  useEffect(() => {
    if (!safeTrashOnly) return;
    const refresh = () => {
      if (busy || confirmOpen || operationLoadState === "loading" || cleanupLoadState === "loading") return;
      invalidateRestoreIntent();
      setSelectedOperationIds(new Set());
      setSelectedCleanupIds(new Set());
      void loadOperationHistory();
      void refreshCleanup();
      window.dispatchEvent(new CustomEvent("zc:safe-trash-updated"));
    };
    window.addEventListener("zc:trash-refresh", refresh);
    return () => window.removeEventListener("zc:trash-refresh", refresh);
  }, [safeTrashOnly, busy, confirmOpen, operationLoadState, cleanupLoadState, invalidateRestoreIntent, loadOperationHistory, refreshCleanup]);

  useEffect(() => {
    if (activeBatchId && !operationBatches.some((batch) => batch.id === activeBatchId)) setActiveBatchId("");
  }, [activeBatchId, operationBatches]);

  useEffect(() => {
    if (requestedHistoryBatchId && operationBatches.some((batch) => batch.id === requestedHistoryBatchId)) {
      setActiveBatchId(requestedHistoryBatchId);
      if (isNarrow) setNarrowPane("details");
      useOperationQueueStore.setState({ requestedHistoryBatchId: null });
    }
  }, [requestedHistoryBatchId, operationBatches, isNarrow]);

  useEffect(() => {
    if (!requestedCleanupBatchId || !cleanupBatches.some((batch) => batch.id === requestedCleanupBatchId)) return;
    setQuery("");
    setFilter("cleanup");
    setActiveCleanupBatchId(requestedCleanupBatchId);
    if (isNarrow) setNarrowPane("details");
    useOperationQueueStore.setState({ requestedCleanupBatchId: null });
  }, [requestedCleanupBatchId, cleanupBatches, isNarrow]);

  useEffect(() => {
    if (requestedCleanupBatchId) return;
    if (activeCleanupBatchId && !cleanup.some((batch) => batch.id === activeCleanupBatchId)) setActiveCleanupBatchId("");
  }, [activeCleanupBatchId, cleanup, requestedCleanupBatchId]);

  useEffect(() => {
    if (!isNarrow) setNarrowPane("list");
  }, [isNarrow]);

  useEffect(() => {
    pageScrollRef.current?.scrollTo?.({ top: 0 });
  }, [activeBatch?.id, activeCleanupBatch?.id, filter]);

  useEffect(() => {
    setSelectedOperationIds(new Set());
    setSelectedCleanupIds(new Set());
    invalidateRestoreIntent();
  }, [filter, invalidateRestoreIntent, query]);

  useEffect(() => {
    invalidateRestoreIntent();
    setSelectedOperationIds((current) => {
      const next = reconcileRestorableOperationSelection(logs, current);
      if (next.size === current.size && [...next].every((id) => current.has(id))) return current;
      return next;
    });
  }, [invalidateRestoreIntent, logs]);

  useEffect(() => () => invalidateRestoreIntent(), [invalidateRestoreIntent]);

  useEffect(() => {
    if (confirmOpen && !restoreIntent && !busy) setConfirmOpen(false);
  }, [confirmOpen, restoreIntent, busy]);

  useEffect(() => {
    if (!isNarrow || narrowPane !== "details" || confirmOpen) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      setNarrowPane("list");
      requestAnimationFrame(() => (showCleanup ? cleanupListRef.current : historyListRef.current)?.focus());
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [confirmOpen, isNarrow, narrowPane, showCleanup]);

  useEffect(() => {
    if (!moreFiltersOpen) return;
    const firstFilter = moreFiltersRef.current?.querySelector<HTMLElement>('[role="dialog"] button');
    requestAnimationFrame(() => firstFilter?.focus());
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      setMoreFiltersOpen(false);
      requestAnimationFrame(() => moreFiltersTriggerRef.current?.focus());
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [moreFiltersOpen]);

  function returnToList() {
    setNarrowPane("list");
    requestAnimationFrame(() => (showCleanup ? cleanupListRef.current : historyListRef.current)?.focus());
  }

  function toggleBatch(batch: OperationHistoryBatch, checked: boolean) {
    invalidateRestoreIntent();
    if (checked) setActiveBatchId(batch.id);
    setSelectedCleanupIds(new Set());
    setSelectedOperationIds((current) => selectionForOperationBatch(current, batch.logs, checked));
  }

  function toggleOperation(log: OperationLog, checked: boolean) {
    invalidateRestoreIntent();
    setSelectedCleanupIds(new Set());
    setSelectedOperationIds((current) => {
      const next = new Set(current);
      if (checked) next.add(log.id);
      else next.delete(log.id);
      return next;
    });
  }

  function toggleCleanup(item: CleanupTrashItem, checked: boolean) {
    if ((cleanupPreviewByBatch[item.batchId]?.state ?? "unavailable") !== "ready") return;
    invalidateRestoreIntent();
    setSelectedOperationIds(new Set());
    setSelectedCleanupIds((current) => {
      const next = new Set(current);
      if (checked) next.add(item.id);
      else next.delete(item.id);
      return next;
    });
  }

  function changeFilter(next: ViewFilter) {
    setFilter(next);
    setMoreFiltersOpen(false);
    setSelectedOperationIds(new Set());
    setSelectedCleanupIds(new Set());
    invalidateRestoreIntent();
  }

  function changeMoreFilter(next: ViewFilter) {
    changeFilter(next);
    requestAnimationFrame(() => moreFiltersTriggerRef.current?.focus());
  }

  async function prepareConfirmation() {
    if (busy) return;
    setIsPreparing(true);
    setShowTechnicalDetails(false);
    try {
      const intent = selectedMode === "operation_logs"
        ? await prepareOperationRestoreIntent(selectedOperationIds)
        : selectedMode === "cleanup_trash"
          ? await prepareCleanupRestoreIntent(selectedCleanupItems)
          : null;
      if (intent) setConfirmOpen(true);
    } finally {
      setIsPreparing(false);
    }
  }

  async function confirmRestore() {
    if (!restoreIntent) return;
    const outcome = restoreIntent.source === "operation_logs"
      ? await confirmOperationRestore(restoreIntent.sessionId)
      : await confirmCleanupRestore(restoreIntent.sessionId);
    if (outcome.status !== "executed") return;
    setConfirmOpen(false);
    if (restoreIntent.source === "operation_logs") setSelectedOperationIds(new Set());
    else {
      setSelectedCleanupIds(new Set());
      await refreshCleanup();
    }
    window.dispatchEvent(new CustomEvent("zc:safe-trash-updated"));
  }

  function cancelConfirmation() {
    setConfirmOpen(false);
    invalidateRestoreIntent();
  }

  async function prepareSingleOperationRestore(log: OperationLog) {
    if (busy) return;
    setSelectedCleanupIds(new Set());
    const nextIds = new Set([log.id]);
    setSelectedOperationIds(nextIds);
    setIsPreparing(true);
    setShowTechnicalDetails(false);
    try {
      const intent = await prepareOperationRestoreIntent(nextIds);
      if (intent) setConfirmOpen(true);
    } finally {
      setIsPreparing(false);
    }
  }

  async function prepareSingleCleanupRestore(item: CleanupTrashItem) {
    if (busy || (cleanupPreviewByBatch[item.batchId]?.state ?? "unavailable") !== "ready") return;
    setSelectedOperationIds(new Set());
    setSelectedCleanupIds(new Set([item.id]));
    setIsPreparing(true);
    setShowTechnicalDetails(false);
    try {
      const intent = await prepareCleanupRestoreIntent([item]);
      if (intent) setConfirmOpen(true);
    } finally {
      setIsPreparing(false);
    }
  }

  const trashReady = operationLoadState === "ready" && cleanupLoadState === "ready";
  const allSafeTrashOpLogs = useMemo(() => operationBatches.flatMap((batch) => batch.logs), [operationBatches]);
  const allSafeTrashCleanupItems = useMemo(
    () => cleanup.flatMap((batch) => batch.items.filter(isActiveCleanupTrashItem)),
    [cleanup]
  );
  const totalTrashBytes = useMemo(() => {
    const opBytes = allSafeTrashOpLogs.reduce((sum, log) => sum + (log.source_size ?? 0), 0);
    const cleanBytes = allSafeTrashCleanupItems.reduce((sum, item) => sum + (item.size ?? 0), 0);
    return opBytes + cleanBytes;
  }, [allSafeTrashCleanupItems, allSafeTrashOpLogs]);
  const selectedTrashBytes = useMemo(() => {
    if (selectedOperationIds.size > 0) {
      return allSafeTrashOpLogs.filter((log) => selectedOperationIds.has(log.id)).reduce((sum, log) => sum + (log.source_size ?? 0), 0);
    }
    return allSafeTrashCleanupItems.filter((item) => selectedCleanupIds.has(item.id)).reduce((sum, item) => sum + (item.size ?? 0), 0);
  }, [allSafeTrashCleanupItems, allSafeTrashOpLogs, selectedCleanupIds, selectedOperationIds]);

  function selectAllVisibleSafeTrash() {
    invalidateRestoreIntent();
    if (trashTab === "cleanup" || (trashTab === "all" && allSafeTrashOpLogs.length === 0 && allSafeTrashCleanupItems.length > 0)) {
      const restorableClean = allSafeTrashCleanupItems.filter((item) => {
        const auth = cleanupAuthoritiesById.get(item.id);
        return isRestorableCleanupTrashItem(item, auth?.preview, auth?.state);
      });
      setSelectedOperationIds(new Set());
      setSelectedCleanupIds(new Set(restorableClean.map((item) => item.id)));
      return;
    }
    setSelectedCleanupIds(new Set());
    setSelectedOperationIds(new Set(allSafeTrashOpLogs.filter(isRestorableLog).map((log) => log.id)));
  }

  function clearAllSafeTrashSelection() {
    setSelectedOperationIds(new Set());
    setSelectedCleanupIds(new Set());
    invalidateRestoreIntent();
  }

  const primaryFilterButtons: Array<{ value: ViewFilter; key: Parameters<typeof t>[0] }> = [
    { value: "all", key: "historyFilterAll" },
    { value: "fileOps", key: "historyTypeFileOperations" },
    { value: "cleanupOps", key: "historyTypeCleanup" },
    { value: "delete", key: "historyTypeDelete" },
    { value: "restore", key: "historyTypeRestore" },
    { value: "rename", key: "historyTypeRename" }
  ];
  const moreFilterButtons: Array<{ value: ViewFilter; key: Parameters<typeof t>[0] }> = [
    { value: "restored", key: "historyFilterRestored" },
    { value: "success", key: "historyFilterSuccess" },
    { value: "failed", key: "historyFilterFailed" },
    { value: "restoreFailed", key: "historyFilterRestoreFailed" },
    { value: "skipped", key: "historyFilterSkipped" },
    { value: "canceled", key: "historyFilterCanceled" },
    { value: "needsReview", key: "historyFilterNeedsReview" }
  ];
  const intentCount = restoreIntent?.executableCount ?? executableCount;
  const intentExcluded = restoreIntent?.excludedCount ?? excludedCount;
  const confirmDescription = restoreIntent
    ? replace(t("historyRestoreConfirmDesc"), { count: intentCount })
      + (intentExcluded ? `\n${replace(t("historyRestoreConfirmExcluded"), { count: intentExcluded })}` : "")
    : "";
  const confirmError = visibleError && restoreIntent ? `\n${visibleError}` : undefined;

  return (
    <div ref={pageScrollRef} className={cn(pageSurface, "overflow-x-hidden overflow-y-auto")}>
      <div className="mx-auto grid min-h-full max-w-[1600px] content-start gap-4 pb-8" data-history-surface={safeTrashOnly ? "trash" : "timeline"}>
        {safeTrashOnly && <div className="v340-kpi" aria-busy={operationLoadState === "loading" || cleanupLoadState === "loading"}>
          <MetricStrip
            ariaLabel={t("safeTrashNav")}
            density="compact"
            items={[
              { label: t("safeTrashKpiPendingSpace"), value: trashReady ? formatBytes(totalTrashBytes) : "—", tone: "amber" },
              { label: t("safeTrashKpiItems"), value: trashReady ? (allSafeTrashOpLogs.length + allSafeTrashCleanupItems.length).toLocaleString() : "—" },
              { label: t("safeTrashKpiRetention"), value: t("safeTrashKpiRetentionValue"), hint: t("safeTrashKpiRetentionHint") },
              { label: t("safeTrashKpiSelected"), value: trashReady ? selectedCount.toLocaleString() : "—", hint: trashReady && selectedCount > 0 ? formatBytes(selectedTrashBytes) : t("safeTrashKpiSelectedHint") }
            ]}
          />
        </div>}

        <section className="grid gap-4 overflow-visible">
          <div className={cn("grid min-w-0 content-start gap-3", isNarrow && narrowPane === "details" && "hidden")}>
            <h2 className="sr-only">{t("historyBatches")}</h2>
            {safeTrashOnly ? (
              <>
                <div className="flex flex-wrap items-center justify-between gap-2.5">
                  <div className="zc-seg" role="group" aria-label={t("safeTrashNav")}>
                    <button type="button" aria-pressed={trashTab === "all"} onClick={() => { setTrashTab("all"); if (showCleanup) changeFilter("all"); }}>
                      {t("safeTrashFilterAll")} ({trashReady ? allSafeTrashOpLogs.length + allSafeTrashCleanupItems.length : "—"})
                    </button>
                    <button type="button" aria-pressed={trashTab === "ops"} onClick={() => { setTrashTab("ops"); if (showCleanup) changeFilter("all"); }}>
                      {t("safeTrashSourceDelete")} ({trashReady ? allSafeTrashOpLogs.length : "—"})
                    </button>
                    <button type="button" aria-pressed={trashTab === "cleanup"} onClick={() => { setTrashTab("cleanup"); }}>
                      {t("safeTrashSourceCleanup")} ({trashReady ? allSafeTrashCleanupItems.length : "—"})
                    </button>
                  </div>
                  <div className="flex flex-wrap items-center gap-2">
                    <div className="w-full sm:w-[260px]">
                      <HistorySearchField mode={trashTab === "cleanup" ? "cleanup" : "operation"} value={query} onChange={(event) => setQuery(event.currentTarget.value)} placeholder={t("historySearchPlaceholder")} />
                    </div>
                    <button
                      type="button"
                      className={cn("zc-filter-chip", focusVisibleState)}
                      disabled={!trashReady || busy || allSafeTrashOpLogs.length + allSafeTrashCleanupItems.length === 0}
                      onClick={selectAllVisibleSafeTrash}
                    >
                      {t("safeTrashSelectAll")}
                    </button>
                  </div>
                </div>
                <div className="flex items-center gap-2 rounded-[10px] border border-[var(--zc-divider)] bg-[var(--zc-surface-subtle)] px-3 py-2 text-xs leading-5 text-[var(--zc-text-secondary)]">
                  <ShieldCheck size={14} className="shrink-0 text-[var(--zc-primary)]" aria-hidden="true" />
                  <span>{t("historyRestoreRevalidateHint")}</span>
                </div>
                {(operationLoadState === "failed" || cleanupLoadState === "failed") ? (
                  <div className={emptyState} role="alert">{t("historyLoadFailed")}</div>
                ) : (operationLoadState === "loading" || cleanupLoadState === "loading") ? (
                  <DelayedStatus className={cn(emptyState, "gap-2")}>{t("historyLoading")}</DelayedStatus>
                ) : (
                  <UnifiedSafeTrashTable
                    listRef={historyListRef}
                    tab={trashTab}
                    opBatches={operationBatches}
                    cleanupItems={allSafeTrashCleanupItems}
                    cleanupAuthorities={cleanupAuthoritiesById}
                    selectedOperationIds={selectedOperationIds}
                    selectedCleanupIds={selectedCleanupIds}
                    busy={busy || Boolean(mutationUnavailable)}
                    query={query}
                    onToggleOp={toggleOperation}
                    onToggleCleanup={toggleCleanup}
                    onRestoreSingleOp={(log) => void prepareSingleOperationRestore(log)}
                    onRestoreSingleCleanup={(item) => void prepareSingleCleanupRestore(item)}
                    onInspectOpBatch={(batchId) => { setFilter("all"); setActiveBatchId((cur) => !isNarrow && cur === batchId ? "" : batchId); if (isNarrow) setNarrowPane("details"); }}
                    onInspectCleanupBatch={(batchId) => { setFilter("cleanup"); setActiveCleanupBatchId((cur) => !isNarrow && cur === batchId ? "" : batchId); if (isNarrow) setNarrowPane("details"); }}
                    t={t}
                  />
                )}
              </>
            ) : (
              <>
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex max-w-full flex-wrap items-center gap-1.5" role="group" aria-label={t("historyBatches")}>
                    {primaryFilterButtons.map(({ value, key }) => <button key={value} type="button" aria-pressed={filter === value} className={cn("zc-filter-chip shrink-0", focusVisibleState, filter === value && "is-on")} onClick={() => changeFilter(value)}>{t(key)}</button>)}
                    <div ref={moreFiltersRef} className="relative ml-auto">
                      <button ref={moreFiltersTriggerRef} type="button" className={cn("zc-filter-chip shrink-0", focusVisibleState, !primaryFilterButtons.some((item) => item.value === filter) && "is-on")} aria-haspopup="dialog" aria-expanded={moreFiltersOpen} aria-controls="history-more-filters" onClick={() => setMoreFiltersOpen((current) => !current)}>
                        <SlidersHorizontal size={13} aria-hidden="true" />{t("historyMoreFilters")}
                      </button>
                      {moreFiltersOpen ? <div id="history-more-filters" role="dialog" aria-label={t("historyMoreFilters")} className="absolute right-0 top-full z-20 mt-2 grid max-h-[50vh] min-w-52 gap-1 overflow-y-auto overscroll-contain rounded-[var(--zc-radius-panel)] border border-[var(--zc-border)] bg-[var(--zc-surface-overlay)] p-2 shadow-[var(--zc-shadow-menu)]">
                        {moreFilterButtons.map(({ value, key }) => <button key={value} type="button" aria-pressed={filter === value} className={cn(buttonGhost, "justify-start", filter === value && selectedFocusVisibleState, filter === value && selectedSurface)} onClick={() => changeMoreFilter(value)}>{t(key)}</button>)}
                      </div> : null}
                    </div>
                  </div>
                  <div className="w-full sm:w-[300px]">
                    <HistorySearchField mode={showCleanup ? "cleanup" : "operation"} value={query} onChange={(event) => setQuery(event.currentTarget.value)} placeholder={t("historySearchPlaceholder")} />
                  </div>
                </div>
                {!showCleanup && operationLoadState === "loading" && <DelayedStatus className={cn(emptyState, "gap-2")}>{t("historyLoading")}</DelayedStatus>}
                {!showCleanup && operationLoadState === "failed" && <div className={cn(emptyState, "grid gap-3")} role="alert"><span>{t("historyLoadFailed")}</span><button type="button" className={buttonGhost} onClick={() => void loadOperationHistory()}>{t("historyRetryLoad")}</button></div>}
                {!showCleanup && operationLoadState === "ready" && operationBatches.length > 0 && (
                  <HistoryBatchList listRef={historyListRef} batches={operationBatches} activeBatchId={activeBatch?.id ?? ""}
                    onActiveBatch={(id) => { setActiveBatchId(id); if (isNarrow) setNarrowPane("details"); }} t={t} />
                )}
                {!showCleanup && operationLoadState === "ready" && operationBatches.length === 0 && <div className={emptyState}>{query ? t("historyNoMatches") : t("historyNoRecords")}</div>}
                {showCleanup && cleanupLoadState === "loading" && <DelayedStatus className={cn(emptyState, "gap-2")}>{t("historyLoading")}</DelayedStatus>}
                {showCleanup && cleanupLoadState === "failed" && <div className={cn(emptyState, "grid gap-3")} role="alert"><span>{t("historyLoadFailed")}</span><button type="button" className={buttonGhost} onClick={() => void refreshCleanup()}>{t("historyRetryLoad")}</button></div>}
                {showCleanup && cleanupLoadState === "ready" && cleanupLoadError && <div className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--zc-radius-control)] border border-[var(--zc-warning-border)] bg-[var(--zc-warning-soft)] px-3 py-2 text-xs text-[var(--zc-warning-text)]" role="status"><span>{t("cleanupPreviewFailed")}</span><button type="button" className={buttonGhost} onClick={() => void refreshCleanup()}>{t("cleanupPreviewRetry")}</button></div>}
                {showCleanup && cleanupLoadState === "ready" && cleanup.length > 0 && <div ref={cleanupListRef} className="grid gap-2" tabIndex={0}>{cleanup.map((batch) => {
                  const previewState = cleanupPreviewByBatch[batch.id]?.state ?? "unavailable";
                  const previewFailed = previewState === "failed" || previewState === "unavailable";
                  const active = batch.id === activeCleanupBatch?.id;
                  return <button key={batch.id} data-cleanup-history-batch-id={batch.id} type="button" className={cn(rowButton, active && selectedFocusVisibleState, active && selectedSurface)} onClick={() => { setActiveCleanupBatchId(batch.id); if (isNarrow) setNarrowPane("details"); }}><span className="min-w-0 text-left"><strong className="block text-sm">{formatDate(batch.createdAt, t)}</strong><span className="block truncate text-xs text-[var(--muted)]">{batch.totalItems} · {formatBytes(batch.totalSize)} · {previewFailed ? t("cleanupPreviewUnavailable") : previewState === "loading" ? t("cleanupPreviewLoading") : `${cleanupBatchRestorableCount(batch, cleanupPreviewItems, cleanupAuthoritiesById)} ${t("restorable")}`}</span></span><Trash2 size={15} aria-hidden="true" /></button>;
                })}</div>}
                {showCleanup && cleanupLoadState === "ready" && cleanup.length === 0 && <div className={emptyState}>{query ? t("historyNoMatches") : t("cleanupTrashEmpty")}</div>}
              </>
            )}
          </div>

          {(!safeTrashOnly ? (showCleanup ? activeCleanupBatch : activeBatch) : (showCleanup ? (activeCleanupBatchId ? cleanup.find((b) => b.id === activeCleanupBatchId) : undefined) : activeBatch)) && <div className={cn("min-w-0", isNarrow && narrowPane === "list" && "hidden")}>
            {showCleanup
              ? <CleanupInspector batch={cleanup.find((b) => b.id === activeCleanupBatchId) ?? activeCleanupBatch} previewById={cleanupPreviewById} previewState={(cleanup.find((b) => b.id === activeCleanupBatchId) ?? activeCleanupBatch) ? cleanupPreviewByBatch[(cleanup.find((b) => b.id === activeCleanupBatchId) ?? activeCleanupBatch)!.id]?.state ?? "unavailable" : "unavailable"} previewError={(cleanup.find((b) => b.id === activeCleanupBatchId) ?? activeCleanupBatch) ? cleanupPreviewByBatch[(cleanup.find((b) => b.id === activeCleanupBatchId) ?? activeCleanupBatch)!.id]?.error : undefined} onRetry={(cleanup.find((b) => b.id === activeCleanupBatchId) ?? activeCleanupBatch) ? () => void loadCleanupPreview((cleanup.find((b) => b.id === activeCleanupBatchId) ?? activeCleanupBatch)!.id) : undefined} onBack={isNarrow ? returnToList : undefined} selectedIds={selectedCleanupIds} onToggle={toggleCleanup} t={t} />
              : <HistoryInspector batch={activeBatch} selectedIds={selectedOperationIds} onToggle={toggleOperation} onRecoveryAction={resolveRecoveryAction} onBack={isNarrow ? returnToList : undefined} t={t} />}
          </div>}
          {!safeTrashOnly && <p className={mutedText}>{t("historySafetyBoundary")}</p>}
        </section>

        {selectedCount > 0 && <div className="v340-action-bar" data-history-selection-bar><div className="min-w-0"><strong className="block text-sm tabular-nums">{replace(t("historySelectedCount"), { count: selectedCount })}</strong><span className="block text-xs text-[var(--muted)] tabular-nums">{mutationUnavailable ? t("errorMacosFileMutationSourceBindingUnsupported") : `${replace(t("historyExecutableCount"), { count: executableCount })} · ${replace(t("historyExcludedCount"), { count: excludedCount })}`}</span></div><div className="flex flex-wrap items-center gap-2"><button type="button" className={buttonGhost} onClick={clearAllSafeTrashSelection}>{t("safeTrashClearSelection")}</button>{executableCount > 0 ? <button ref={confirmTriggerRef} type="button" className={buttonPrimary} disabled={busy || Boolean(mutationUnavailable)} title={mutationUnavailable ? t("errorMacosFileMutationSourceBindingUnsupported") : undefined} onClick={() => void prepareConfirmation()}><RotateCcw size={16} />{busy ? t("restoring") : replace(t("historyRestoreActionCount"), { count: executableCount })}</button> : null}</div></div>}

        {restoreProgress && <OperationProgressPanel progress={restoreProgress} isCanceling={isOperationCanceling} onCancel={cancelOperations} t={t} />}
        {cleanupRestoreProgress && <section className={cn(contentPanel, "grid gap-2 p-4")} aria-live="polite"><strong className="text-sm">{t("historyCleanupProgressTitle")}</strong><p className={mutedText}>{replace(t("historyCleanupProgressLine"), { processed: cleanupRestoreProgress.processed, total: cleanupRestoreProgress.total, path: cleanupRestoreProgress.currentPath || cleanupRestoreProgress.currentItemId || "-" })}</p><p className={cn(mutedText, "tabular-nums")}>{replace(t("historyCleanupProgressCounts"), { restored: cleanupRestoreProgress.restored, conflicts: cleanupRestoreProgress.conflicts, missing: cleanupRestoreProgress.missing, failed: cleanupRestoreProgress.failed, canceled: cleanupRestoreProgress.canceled })}</p><button type="button" className="justify-self-start text-sm text-[var(--zc-primary)] disabled:opacity-60" disabled={cleanupRestoreProgress.cancelRequested} onClick={() => void cancelCleanupRestore()}>{cleanupRestoreProgress.cancelRequested ? t("operationCanceling") : t("cancel")}</button></section>}

        {(lastRestoreResult.length > 0 || cleanupRestoreResult || lastRestoreSummary || visibleError || restoreTechnicalError) && <section className={cn(contentPanel, "grid gap-2 p-4")} aria-live="polite"><strong className="text-sm">{t("historyRestoreResultTitle")}</strong>{cleanupRestoreResult && lastRestoreSummary ? <p className={mutedText}>{replace(t("historyCleanupRestoreResultLine"), { restored: lastRestoreSummary.restored, conflicts: lastRestoreSummary.conflicts, missing: lastRestoreSummary.missing, failed: lastRestoreSummary.failed, canceled: lastRestoreSummary.canceled, excluded: lastRestoreSummary.excluded })}</p> : lastRestoreSummary ? <p className={mutedText}>{replace(t("historyRestoreResultLine"), { restored: lastRestoreSummary.restored, failed: lastRestoreSummary.failed, skipped: lastRestoreSummary.skipped, canceled: lastRestoreSummary.canceled, excluded: lastRestoreSummary.excluded })}</p> : null}{visibleError && <p className="text-sm text-[var(--zc-danger-text)]">{visibleError}</p>}{restoreTechnicalError && <div><button type="button" className="text-xs text-[var(--zc-primary)]" aria-expanded={showTechnicalDetails} onClick={() => setShowTechnicalDetails((value) => !value)}>{showTechnicalDetails ? t("historyRestoreHideTechnical") : t("historyRestoreShowTechnical")}</button>{showTechnicalDetails && <pre className="mt-2 max-h-32 overflow-auto whitespace-pre-wrap break-words rounded-[var(--zc-radius-control)] bg-[var(--zc-surface-subtle)] p-2 text-[11px] text-[var(--muted)]">{restoreTechnicalError}</pre>}</div>}</section>}
      </div>

      <ConfirmDialog disabled={Boolean(mutationUnavailable)} open={confirmOpen} tone={restoreIntent?.source === "cleanup_trash" ? "warning" : "default"} title={t("historyRestoreConfirmTitle")} description={confirmDescription + (confirmError ?? "")} emphasis={restoreIntent ? `${replace(t("historySelectedCount"), { count: restoreIntent.selectedCount })} · ${replace(t("historyExecutableCount"), { count: restoreIntent.executableCount })} · ${replace(t("historyExcludedCount"), { count: restoreIntent.excludedCount })}` : undefined} confirmLabel={replace(t("historyRestoreActionCount"), { count: intentCount })} cancelLabel={t("cancel")} isProcessing={busy} restoreFocus={() => confirmTriggerRef.current} onCancel={cancelConfirmation} onConfirm={() => void confirmRestore()} />
    </div>
  );
}

function formatTrashRetention(isoTime: string, t: Translator) {
  const ts = historyTime(isoTime);
  if (!ts) return t("historyTimeUnavailable");
  const diffDays = Math.max(0, Math.floor((Date.now() - ts) / 86_400_000));
  const leftDays = Math.max(1, 90 - diffDays);
  const ago = diffDays === 0
    ? new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit" }).format(new Date(ts))
    : `${diffDays}d`;
  return t("safeTrashDaysLeft").replace("{ago}", ago).replace("{left}", String(leftDays));
}

export function isAuthoritativeSafeTrashDirectory(
  row:
    | { kind: "op"; log: Pick<OperationLog, "operation_type"> }
    | { kind: "cleanup"; item: Pick<CleanupTrashItem, "isDir">; preview?: Pick<CleanupRestorePreviewItem, "isDir"> }
): boolean {
  if (row.kind === "op") {
    return row.log.operation_type === "create_directory";
  }
  return (row.preview?.isDir ?? row.item.isDir) === true;
}

function extensionFromName(name: string) {
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
}

function UnifiedSafeTrashTable({
  listRef,
  tab,
  opBatches,
  cleanupItems,
  cleanupAuthorities,
  selectedOperationIds,
  selectedCleanupIds,
  busy,
  query,
  onToggleOp,
  onToggleCleanup,
  onRestoreSingleOp,
  onRestoreSingleCleanup,
  onInspectOpBatch,
  onInspectCleanupBatch,
  t
}: {
  listRef: RefObject<HTMLDivElement | null>;
  tab: "all" | "ops" | "cleanup";
  opBatches: OperationHistoryBatch[];
  cleanupItems: CleanupTrashItem[];
  cleanupAuthorities: ReadonlyMap<string, CleanupPreviewAuthority>;
  selectedOperationIds: ReadonlySet<string>;
  selectedCleanupIds: ReadonlySet<string>;
  busy: boolean;
  query: string;
  onToggleOp: (log: OperationLog, checked: boolean) => void;
  onToggleCleanup: (item: CleanupTrashItem, checked: boolean) => void;
  onRestoreSingleOp: (log: OperationLog) => void;
  onRestoreSingleCleanup: (item: CleanupTrashItem) => void;
  onInspectOpBatch: (batchId: string) => void;
  onInspectCleanupBatch: (batchId: string) => void;
  t: Translator;
}) {
  const rows = useMemo(() => {
    const merged: Array<
      | { kind: "op"; key: string; time: number; iso: string; name: string; originalPath: string; size: number | null; restorable: boolean; log: OperationLog; batchId: string }
      | { kind: "cleanup"; key: string; time: number; iso: string; name: string; originalPath: string; size: number | null; restorable: boolean; item: CleanupTrashItem; batchId: string }
    > = [];
    if (tab === "all" || tab === "ops") {
      for (const batch of opBatches) {
        for (const log of batch.logs) {
          const name = operationDisplayName(log);
          merged.push({
            kind: "op",
            key: `op:${log.id}`,
            time: historyTime(log.created_at) || 0,
            iso: log.created_at,
            name,
            originalPath: log.path_before || log.source_path,
            size: log.source_size ?? null,
            restorable: isRestorableLog(log),
            log,
            batchId: batch.id
          });
        }
      }
    }
    if (tab === "all" || tab === "cleanup") {
      for (const item of cleanupItems) {
        const auth = cleanupAuthorities.get(item.id);
        merged.push({
          kind: "cleanup",
          key: `clean:${item.id}`,
          time: historyTime(item.movedAt) || 0,
          iso: item.movedAt,
          name: item.name,
          originalPath: item.originalPath,
          size: item.size,
          restorable: isRestorableCleanupTrashItem(item, auth?.preview, auth?.state),
          item,
          batchId: item.batchId
        });
      }
    }
    return merged.sort((a, b) => b.time - a.time);
  }, [cleanupAuthorities, cleanupItems, opBatches, tab]);

  if (rows.length === 0) {
    return <div className={emptyState}>{query ? t("historyNoMatches") : t("cleanupTrashEmpty")}</div>;
  }

  return (
    <div ref={listRef} tabIndex={-1} className="v340-panel min-w-0 overflow-hidden">
      <div aria-hidden="true" className="zc-trash-table-head">
        <span />
        <span>{t("safeTrashColName")}</span>
        <span>{t("safeTrashColSource")}</span>
        <span>{t("safeTrashColTime")}</span>
        <span className="text-right">{t("storageCleanupFindingsHeaderSize")}</span>
        <span className="text-right">{t("safeTrashColAction")}</span>
      </div>
      <ul aria-label={t("safeTrashNav")} className="divide-y divide-[var(--zc-divider)]">
        {rows.map((row) => {
          const isChecked = row.kind === "op" ? selectedOperationIds.has(row.log.id) : selectedCleanupIds.has(row.item.id);
          const ext = extensionFromName(row.name);
          const auth = row.kind === "cleanup" ? cleanupAuthorities.get(row.item.id) : undefined;
          const isDirectory = isAuthoritativeSafeTrashDirectory(
            row.kind === "op"
              ? { kind: "op", log: row.log }
              : { kind: "cleanup", item: row.item, preview: auth?.preview }
          );
          let blockedReason: string | undefined;
          if (!row.restorable) {
            if (row.kind === "cleanup") {
              blockedReason = cleanupStatusLabel(row.item, auth?.preview, auth?.state ?? "unavailable", t);
            } else {
              const reason = restoreEligibility(row.log).reason;
              const key = `historyEligibility${reason.charAt(0).toUpperCase()}${reason.slice(1)}` as Parameters<Translator>[0];
              blockedReason = t(key);
            }
          }
          return (
            <li key={row.key} className={cn("zc-trash-table-row", isChecked && selectedSurface)}>
              <input
                type="checkbox"
                className="justify-self-center"
                aria-label={`${t("historySelectItem")}: ${row.name}`}
                checked={isChecked}
                disabled={!row.restorable}
                title={blockedReason}
                aria-description={blockedReason}
                onChange={(event) => {
                  const checked = event.currentTarget.checked;
                  if (row.kind === "op") onToggleOp(row.log, checked);
                  else onToggleCleanup(row.item, checked);
                }}
              />
              <div className="flex min-w-0 items-center gap-2.5">
                <span
                  className="zc-spot-ext-icon grid h-8 w-8 shrink-0 place-items-center rounded-[7px]"
                  data-file-kind={fileKindToken({ extension: ext } as PresentationEntry, isDirectory)}
                  aria-hidden="true"
                >
                  {isDirectory ? <Folder size={16} aria-hidden="true" /> : <FileTypeIcon file={{ file_type: "Other", extension: ext }} size={16} />}
                </span>
                <div className="min-w-0">
                  <strong className="block truncate text-[13px] font-medium text-[var(--zc-text-primary)]" title={row.name}>{row.name}</strong>
                  <span className="block truncate text-xs text-[var(--zc-text-tertiary)]" title={displayPathWithoutNamespace(row.originalPath)}>{displayPathWithoutNamespace(row.originalPath)}</span>
                  {blockedReason ? (
                    <span className="mt-0.5 block truncate text-[11px] font-medium text-[var(--zc-warning-text)]" title={blockedReason}>
                      {blockedReason}
                    </span>
                  ) : null}
                </div>
              </div>
              <span>
                <span className={cn("zc-trash-source-pill", row.kind === "cleanup" ? "is-cleanup" : "is-delete")}>
                  {row.kind === "cleanup" ? t("safeTrashSourceCleanup") : t("safeTrashSourceDelete")}
                </span>
              </span>
              <span className="truncate text-xs tabular-nums text-[var(--zc-text-tertiary)]">
                {formatTrashRetention(row.iso, t)}
              </span>
              <span className="text-right text-xs tabular-nums text-[var(--zc-text-secondary)]">
                {row.size == null ? "—" : formatBytes(row.size)}
              </span>
              <div className="flex items-center justify-end gap-1">
                <button
                  type="button"
                  className="zc-trash-restore-btn"
                  disabled={!row.restorable || busy}
                  title={blockedReason}
                  aria-description={blockedReason}
                  onClick={() => {
                    if (row.kind === "op") onRestoreSingleOp(row.log);
                    else onRestoreSingleCleanup(row.item);
                  }}
                >
                  {t("safeTrashRestoreItem")}
                </button>
                <button
                  type="button"
                  className={cn("grid size-7 place-items-center rounded-[6px] text-[var(--zc-text-tertiary)] hover:bg-[var(--zc-surface-hover)] hover:text-[var(--zc-text-primary)]", focusVisibleState)}
                  aria-label={`${t("historyDetails")}: ${row.name}`}
                  onClick={() => {
                    if (row.kind === "op") onInspectOpBatch(row.batchId);
                    else onInspectCleanupBatch(row.batchId);
                  }}
                >
                  <ChevronRight size={14} aria-hidden="true" />
                </button>
              </div>
            </li>
          );
        })}
      </ul>
    </div>
  );
}

const rowButton = cn(
  "flex w-full items-center justify-between gap-3 rounded-[var(--zc-radius-field)] border border-transparent px-3 py-2 text-left transition-colors hover:border-[var(--zc-border)] hover:bg-[var(--zc-surface-raised)]",
  focusVisibleState
);
