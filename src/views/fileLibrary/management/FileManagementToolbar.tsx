import type { PanePlaces } from "../workbench/PathBar";
import { isMovePaste, matchesFileShortcut } from "../../../utils/hotkeys";
import { isTauri } from "@tauri-apps/api/core";
import { readSystemClipboardForPaste, writeSystemClipboardForCopy } from "./systemClipboardTransfer";
import { usePane } from "../workbench/PaneContext";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { createPortal } from "react-dom";
import { BATCH_RENAME_REQUEST_EVENT } from "../../../components/spotlight/commandRegistry";
import { Activity, Brush, Clock3, Copy, Grid2X2, Scissors, ClipboardPaste, FolderInput, PackagePlus, Sparkles, Star, X, FolderOpen, MoreHorizontal, Package, File, FilePlus2, Check, AlertTriangle, ChevronRight, FolderPlus, Pencil, Trash2, ListOrdered } from "lucide-react";
import { openFolderDialog } from "../../../utils/openFolderDialog";
import { fileManagementApi as api, type PersistentBasketEntry, type TransferAction, type TransferPreview, type TransferTicket, type SavedPlace } from "../../../api/fileManagementApi";
import { operationApi } from "../../../api/operationApi";
import type { BrowseEntryRef } from "../../../types/fileWorkspace";
import type { OperationLog, OperationPreview } from "../../../types/domain";
import type { Translator } from "../../../types/ui";
import { useChromeContext, useI18nContext, useNavigationContext, useSettingsContext } from "../../../contexts/AppContexts";
import { useOperationQueueStore } from "../../../store/useOperationQueueStore";
import { useOrganizationPlanStore } from "../../../store/useOrganizationPlanStore";
import { requestCleanupScopeHandoff, requestOrganizeScopeHandoff } from "../../../utils/workspaceHandoff";
import { formatCount } from "../../../i18n";
import { groupOperationLogs, isSystemTrashOperation, operationTypeLabel, operationBatchUndoEligibility, type OperationHistoryBatch } from "../../history/historyModel";
import { buttonGhost, buttonPrimary, buttonSecondary, cn } from "../../../utils/tw";
import { formatBytes } from "../../../utils/format";
import { BasketComparison, BasketMetadata } from "./BasketComparison";
import { observeTransfer } from "./operationTiming";
import { displayPathWithoutNamespace, localizedStableError, normalizePathLike, readableError } from "../../../utils/viewHelpers";
import { isBrowserMockEnabled } from "../../../utils/runtimeMode";
import { ModalPortal } from "../../../components/modal/ModalPortal";
import { playExitGhost, playOverlayEnter, playOverlayExit, prefersReducedMotion } from "../../../utils/motion";
import { CountBadge } from "../../../components/motion/CountBadge";
import { useFileLibraryExperience } from "../FileLibraryExperienceProvider";
import { isFileLibraryShortcutExcludedTarget } from "../fileLibraryInteraction";
import { usePreviewExperience } from "../preview/PreviewExperienceProvider";
import { fileLibraryMenuAriaKeyShortcuts, fileLibraryMenuShortcut } from "../library/LibraryContextMenu";
import { TRANSFER_BATCH_SIZE, transferDestinationContextKey, transferSourceContextKey, useFileManagementStore, type InlineRenameRequest, type ManagementSurface, type ManagementTransferIntent } from "./fileManagementStore";
import { releaseTransferTickets } from "./transferTicketOwnership";
import { ScheduledTransfers } from "./ScheduledTransfers";
import { TransferQueue } from "./TransferQueue";
import { orchestrateTransfer } from "./transferOrchestrator";
import { BatchRenameDialog } from "../library/BatchRenameDialog";
import { isBrowseBatchRenameSelectionEligible, renameRanges } from "../library/batchRenameModel";
import "./fileManagement.css";

const PAGE_SIZE = 40;
type TransferOrigin = "selection" | "clipboard" | "basket" | "external";
type ZipExtractTarget = "here" | "same_name_folder" | "chosen_directory";
interface DirectoryBulkTransfer {
  selection: NonNullable<ManagementSurface["directorySelection"]>;
  action: "copy" | "move" | "trash" | "system_trash";
  sourceContextKey: string;
  sourcePaneId?: string;
  sourceDirectory: string;
  destinationDirectory: string;
  selectionCount: number;
  nextOffset: number;
  captured: number;
  processed: number;
  succeeded: number;
  failed: number;
  skipped: number;
  logs: OperationLog[];
}
interface BasketBulkTransfer {
  action: "copy" | "move";
  total: number;
  nextOffset: number;
  processed: number;
  succeeded: number;
  failed: number;
  skipped: number;
  logs: OperationLog[];
}
function parentPath(path: string) {
  const trimmed = path.replace(/[\\/]+$/, "");
  if (/^[a-z]:$/i.test(trimmed)) return `${trimmed}\\`;
  const separator = Math.max(trimmed.lastIndexOf("/"), trimmed.lastIndexOf("\\"));
  if (separator < 0) return "";
  if (separator === 0) return trimmed.slice(0, 1);
  if (separator === 2 && /^[a-z]:$/i.test(trimmed.slice(0, separator))) return trimmed.slice(0, 3);
  return trimmed.slice(0, separator);
}
type TransferIntent = ManagementTransferIntent;
interface NameIntent {
  action: "rename" | "create_directory" | "create_file";
  tickets: TransferTicket[];
  destinationDirectory: string;
  sourcePaneId?: string;
  sourceContextKey?: string;
  destinationPaneId?: string;
  destinationContextKey?: string;
}
function PageControls({ count, page, change, previous, next }: { count: number; page: number; change: (page: number) => void; previous: string; next: string }) {
  if (count <= PAGE_SIZE) return null;
  return <div className="fm-toolbar"><button className={buttonGhost} disabled={page <= 0} onClick={() => change(page - 1)}>{previous}</button><span className="text-xs">{page * PAGE_SIZE + 1}–{Math.min((page + 1) * PAGE_SIZE, count)} / {count}</span><button className={buttonGhost} disabled={(page + 1) * PAGE_SIZE >= count} onClick={() => change(page + 1)}>{next}</button></div>;
}
const taskActionKeys = {
  copy: "fmCopy", move: "fmMove", duplicate: "fmDuplicate", rename: "fmRename",
  trash: "fmSafeDelete", system_trash: "fmSystemDelete",
  create_directory: "fmNewFolder", create_file: "fmNewFile",
} as const satisfies Record<TransferAction, string>;

function taskBatchStatus(batch: OperationHistoryBatch, live: boolean) {
  if (batch.logs.some((log) => log.status === "manual_review")) return "fmTaskNeedsReview";
  if (batch.pending > 0) return live ? "fmTaskActive" : "fmTaskNeedsReview";
  if ((batch.failed > 0 || batch.skipped > 0) && batch.success > 0) return "fmTaskPartial";
  if (batch.failed > 0) return "fmTaskFailed";
  if (batch.skipped > 0 && batch.success === 0) return "fmTaskSkipped";
  if (batch.success > 0) return "fmTaskCompleted";
  return "fmTaskNeedsReview";
}
function copyCheckpoint(log: OperationLog) {
  const proof = log.target_full_hash;
  if (log.status !== "manual_review" || log.operation_type !== "copy" || !proof?.startsWith("copy-range-v1:")) return 0;
  try {
    const { offset, size } = JSON.parse(proof.slice("copy-range-v1:".length));
    return Number.isSafeInteger(offset) && offset > 0 && offset < size ? Number(offset) : 0;
  } catch { return 0; }
}
function canRetryOperation(log: OperationLog) {
  return log.status === "failed" && log.operation_phase === "rolled_back"
    && (log.operation_type === "copy" || log.operation_type === "move" || log.operation_type === "duplicate")
    && Boolean(log.path_before && log.path_after);
}
function formatTransferEta(seconds: number) {
  const total = Math.max(0, Math.ceil(seconds));
  if (total < 60) return `${total}s`;
  if (total < 3600) return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, "0")}`;
  return `${Math.floor(total / 3600)}:${String(Math.floor(total / 60) % 60).padStart(2, "0")}:${String(total % 60).padStart(2, "0")}`;
}
export function FileManagementToolbar({ docked = false, panePlaces }: {
  docked?: boolean;
  panePlaces?: PanePlaces | null;
} = {}) {
  const { t, language } = useI18nContext(); const { platform } = useChromeContext(); const { setView } = useNavigationContext();
  const { settings } = useSettingsContext();
  const { controller } = useFileLibraryExperience(); const { controller: previewController } = usePreviewExperience();
  const pane = usePane();
  const state = useFileManagementStore();
  const currentSurface = () => pane ? useFileManagementStore.getState().surfaces[pane.id]?.read() : useFileManagementStore.getState().surface?.();
  const surface = pane ? state.surfaces[pane.id]?.read() : state.surface?.();
  const focused = !pane || pane.focused && pane.visible;
  const panelId = pane ? `fm-auxiliary-panel-${pane.id}` : "fm-auxiliary-panel";
  useEffect(() => { if (!focused) closePanelNow(false); }, [focused]);
  const [previewPage, setPreviewPage] = useState(0); const [basketPage, setBasketPage] = useState(0); const [resultPage, setResultPage] = useState(0);
  const [busy, setBusy] = useState(false); const [error, setError] = useState(""); const [notice, setNotice] = useState("");
  useEffect(() => {
    if (!notice) return;
    const timeout = window.setTimeout(() => setNotice(""), 4000);
    return () => window.clearTimeout(timeout);
  }, [notice]);
  const [places, setPlaces] = useState<SavedPlace[]>([]); const [currentPath, setCurrentPath] = useState("");
  const [locationInput, setLocationInput] = useState("");
  const [panel, setPanel] = useState<"more" | "places" | "results" | "tasks" | null>(null);
  const [panelClosing, setPanelClosing] = useState(false);
  const panelRef = useRef<HTMLDivElement | null>(null);
  const panelTriggerRef = useRef<HTMLElement | null>(null);
  const tasksTriggerRef = useRef<HTMLButtonElement | null>(null);
  const panelCloseTimerRef = useRef<number | null>(null);
  const panelOpen = focused && (state.basketOpen || panel !== null);
  const panelMounted = panelOpen || panelClosing;

  function cancelPanelClose() {
    if (panelCloseTimerRef.current !== null) {
      window.clearTimeout(panelCloseTimerRef.current);
      panelCloseTimerRef.current = null;
    }
    setPanelClosing(false);
  }

  function closePanelNow(restore = true) {
    cancelPanelClose();
    useFileManagementStore.setState({ basketOpen: false });
    setPanel(null);
    if (restore) panelTriggerRef.current?.focus();
  }

  // Committed actions and trigger toggles close in the same frame; only
  // dismissals (Escape, outside click, dismiss button) play the 130ms exit so
  // the operation the user chose is never delayed by animation.
  function closePanel(restore = true) {
    closePanelNow(restore);
  }

  function dismissPanel(restore = true) {
    if (!panelOpen && !panelClosing) return;
    if (prefersReducedMotion() || panelCloseTimerRef.current !== null) {
      if (panelCloseTimerRef.current === null) closePanelNow(restore);
      return;
    }
    if (restore) panelTriggerRef.current?.focus({ preventScroll: true });
    setPanelClosing(true);
    panelCloseTimerRef.current = window.setTimeout(() => {
      panelCloseTimerRef.current = null;
      closePanelNow(false);
    }, 130);
  }

  function openPanel(next: "more" | "places" | "results" | "tasks" | "basket", trigger?: HTMLElement) {
    if (trigger) panelTriggerRef.current = trigger;
    cancelPanelClose();
    useFileManagementStore.setState({ basketOpen: next === "basket" });
    setPanel(next === "basket" ? null : next);
  }

  useEffect(() => () => {
    if (panelCloseTimerRef.current !== null) window.clearTimeout(panelCloseTimerRef.current);
  }, []);
  useEffect(() => {
    if (!panelOpen) return;
    const element = panelRef.current;
    element?.querySelector<HTMLElement>("button:not(:disabled), input")?.focus();
    playOverlayEnter(element, "menu", { origin: "top right" });
    const workspace = pane?.rootRef.current ?? element?.closest(".file-library-workspace");
    const fitPanel = () => {
      if (element && workspace) element.style.maxHeight = `${Math.max(80, Math.min(480, workspace.getBoundingClientRect().bottom - element.getBoundingClientRect().top - 8))}px`;
    };
    fitPanel();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(fitPanel);
    if (workspace) observer?.observe(workspace);
    if (element?.parentElement) observer?.observe(element.parentElement);
    const keydown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.defaultPrevented) { event.preventDefault(); dismissPanel(); }
    };
    const outside = (event: PointerEvent) => {
      if (event.target instanceof Node && !panelRef.current?.contains(event.target) && !panelTriggerRef.current?.contains(event.target)) dismissPanel(false);
    };
    const focusOutside = (event: FocusEvent) => {
      if (event.target instanceof Node && !panelRef.current?.contains(event.target) && !panelTriggerRef.current?.contains(event.target)) dismissPanel(false);
    };
    document.addEventListener("keydown", keydown);
    document.addEventListener("pointerdown", outside);
    document.addEventListener("focusin", focusOutside);
    return () => { observer?.disconnect(); document.removeEventListener("keydown", keydown); document.removeEventListener("pointerdown", outside); document.removeEventListener("focusin", focusOutside); };
  }, [panelOpen, panel, state.basketOpen]);

  useEffect(() => {
    if (!panelClosing) return;
    void playOverlayExit(panelRef.current, "menu");
  }, [panelClosing]);
  const [transfer, setTransfer] = useState<TransferIntent | null>(null);
  const transferRef = useRef(transfer); transferRef.current = transfer;
  const [nameIntent, setNameIntent] = useState<NameIntent | null>(null);
  const [batchRenameOpen, setBatchRenameOpen] = useState(false);
  const [zipCreateOpen, setZipCreateOpen] = useState(false);
  const [zipOutputDirectory, setZipOutputDirectory] = useState("");
  const [zipOutputName, setZipOutputName] = useState("Archive.zip");
  const [zipOutputError, setZipOutputError] = useState("");
  const [zipExtractOpen, setZipExtractOpen] = useState(false);
  const [zipExtractTarget, setZipExtractTarget] = useState<ZipExtractTarget>("here");
  const [zipConflictPolicy, setZipConflictPolicy] = useState<"skip" | "keep_both">("skip");
  const [batchRenameTickets, setBatchRenameTickets] = useState<(TransferTicket & { modifiedAt?: number; createdAt?: number })[]>([]);
  const [batchRenameSourceKey, setBatchRenameSourceKey] = useState<string | null>(null);
  const [newName, setNewName] = useState("");
  const nameInputRef = useRef<HTMLInputElement | null>(null);
  const renameTarget = nameIntent?.action === "rename" ? nameIntent.tickets[0] : undefined;
  const canSubmitName = Boolean(newName.trim()) && newName.trim() !== renameTarget?.name;
  useLayoutEffect(() => {
    if (!renameTarget) return;
    const { name, isDirectory } = renameTarget;
    const dot = name.lastIndexOf(".");
    const hasExtension = !isDirectory && dot > 0 && dot < name.length - 1;
    nameInputRef.current?.setSelectionRange(0, hasExtension ? dot : name.length);
  }, [renameTarget]);
  const [plan, setPlan] = useState<TransferPreview | null>(null);
  const [conflictTicketIds, setConflictTicketIds] = useState<string[]>([]);
  const [skip, setSkip] = useState<string[]>([]); const [keepBoth, setKeepBoth] = useState<string[]>([]); const [overwrite, setOverwrite] = useState<string[]>([]);
  const operationLogs = useOperationQueueStore((store) => store.operationLogs);
  const operationProgress = useOperationQueueStore((store) => store.operationProgress);
  const activeOperationKind = useOperationQueueStore((store) => store.activeOperationKind);
  const operationCanceling = useOperationQueueStore((store) => store.isOperationCanceling);
  const operationTaskBatches = useMemo(() => groupOperationLogs(operationLogs).slice(0, 12), [operationLogs]);
  const selectedBrowseEntries = surface?.browseSource?.selectedEntries ?? surface?.browseSource?.entries.filter((entry) =>
    surface.browseSource?.selectedIds.has(entry.entryRef.entryId)
  ) ?? [];
  const [renameRange, setRenameRange] = useState<{ signature: string; index: number }>();
  const ranges = renameRanges(selectedBrowseEntries.length);
  const range = ranges[renameRange && renameRange.signature === surface?.signature ? renameRange.index : 0];
  const canBatchRenameBrowse = !!range && isBrowseBatchRenameSelectionEligible(
    selectedBrowseEntries.slice(range.start, range.end).map((entry) => ({ id: entry.entryRef.entryId, entryKind: entry.entryKind })),
    Boolean(surface?.directorySelection)
  );
  const selectedZip = selectedBrowseEntries.length === 1
    && selectedBrowseEntries[0].entryKind === "file"
    && /\.zip$/i.test(selectedBrowseEntries[0].displayName);
  const restoreRef = useRef<HTMLElement | null>(null);
  const mounted = useRef(true); const busyRef = useRef(false);
  const basketTransferEntries = useRef<PersistentBasketEntry[]>([]);
  const directoryBulkTransfer = useRef<DirectoryBulkTransfer | null>(null);
  const basketBulkTransfer = useRef<BasketBulkTransfer | null>(null);
  const refreshBasket = useCallback(async (page = basketPage) => {
    const loaded = await api.basketPage({ offset: page * PAGE_SIZE, limit: PAGE_SIZE });
    if (!mounted.current) return;
    useFileManagementStore.setState({ basket: loaded.entries, basketTotal: loaded.total });
  }, [basketPage]);
  const cancelRequested = useRef(false); const executionSent = useRef(false);
  useEffect(() => {
    const task = state.activeTransferTask;
    if (!task || !state.transferActive) return;
    if (transferRef.current?.id !== task.id) setTransfer(task.intent);
    setPlan(task.preview);
    setConflictTicketIds(task.conflictTicketIds);
    setSkip(task.skip); setKeepBoth(task.keepBoth); setOverwrite(task.overwrite);
  }, [state.activeTransferTask, state.transferActive]);
  useEffect(() => {
    const task = useFileManagementStore.getState().activeTransferTask;
    if (!task?.cancelRequested || task.phase !== "canceling" || activeOperationKind !== "execute" || operationCanceling) return;
    useFileManagementStore.setState((current) => ({
      activeTransferTask: current.activeTransferTask?.id === task.id
        ? { ...current.activeTransferTask, phase: "execute", cancelRequested: false }
        : current.activeTransferTask
    }));
  }, [activeOperationKind, operationCanceling, state.activeTransferTask]);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      const active = transferRef.current;
      const activeIds = new Set(active?.tickets.map((ticket) => ticket.id) ?? []);
      const store = useFileManagementStore.getState();
      if (!store.transferRunning && store.activeTransferTask?.phase !== "awaiting_conflict" && store.transferTicketIds.some((id) => activeIds.has(id))) {
        useFileManagementStore.setState({ transferOpen: false, transferActive: false, transferRunning: false, activeTransferId: null, activeTransferTask: null, transferTicketIds: [] });
      }
      if (!executionSent.current && !store.transferRunning && active && (active.origin === "selection" || active.origin === "external" || active.origin === "basket")) {
        void releaseUnused(active.tickets.map((ticket) => ticket.id)).catch(() => {});
      }
    };
  }, []);
  const describeError = useCallback((value: unknown) => {
    const detail = readableError(value);
    if (detail.startsWith("symlink_or_reparse_point") || detail.startsWith("reparse_point") || detail.startsWith("symlink")) return localizedStableError(detail, t);
    const key = detail.includes("directory_selection_batch_required") ? "fmDirectorySelectionBatchRequired" : detail.includes("directory_selection_changed") || detail.includes("browse_selection_snapshot_stale") ? "fmDirectorySelectionChanged" : detail.includes("basket_transfer_limit_1000") ? "fmBasketTransferLimit" : detail.includes("basket_entry_unavailable") || detail.includes("basket_entry_changed") ? "fmBasketEntryUnavailable" : detail.includes("basket_limit_100000") ? "fmBasketLimit" : detail.includes("basket_changed") ? "fmBasketChanged" : detail.includes("cloud_file_requires_download") ? "fmCloudRequiresDownload" : /storage_volume_read_only|read.only file system|os error 30\b|拒绝写入/i.test(detail) ? "fmReadOnlyVolume" : /storage_volume_offline|device not ready|device not connected|os error (21|53|64|1167)\b|设备未就绪|设备未连接/i.test(detail) ? "fmBasketStatusOffline" : /storage_insufficient_space|no space left|disk.*full|not enough space|os error (28|39|112)\b/i.test(detail) ? "fmInsufficientSpace" : detail.includes("workspace_clipboard_external_limit") ? "fmSystemClipboardLimit" : detail.includes("workspace_clipboard") ? "fmSystemClipboardUnavailable" : detail.includes("windows_special_metadata_unsupported") ? "fmWindowsSpecialMetadataUnsupported" : detail.includes("directory_tree_limit_exceeded") || detail.includes("transfer_directory_depth_limit") || detail.includes("transfer_directory_entry_limit") ? "fmDirectoryTreeLimit" : detail.includes("cross_volume_move") ? "fmCrossVolumeMove" : detail.includes("windows_directory") || detail.includes("empty_directory") ? "fmWindowsDirectories" : detail.includes("target_exists") ? "fmConflict" : detail.includes("limit_1000") ? "fmLimit" : detail.includes("source_changed") || detail.includes("source_tree_changed") || detail.includes("expired") || detail.includes("preview_stale") ? "fmStale" : "fmFailed";
    return `${t(key)} ${detail}`;
  }, [t]);
  const run = useCallback(async (work: () => Promise<void>) => {
    if (busyRef.current) return; busyRef.current = true; setBusy(true); setError("");
    try { await work(); } catch (value) { if (mounted.current) setError(describeError(value)); }
    finally { busyRef.current = false; if (mounted.current) setBusy(false); }
  }, [describeError]);
  useEffect(() => {
    void refreshBasket().catch((value) => { if (mounted.current) setError(describeError(value)); });
  }, [refreshBasket, describeError]);

  useEffect(() => {
    let cancelled = false; const browse = surface?.browse;
    // Places records a visit and probes saved locations. The path bar has
    // already requested it for this pane. Never borrow another target’s result.
    if (panePlaces !== undefined && browse) {
      const entries = panePlaces?.sessionId === browse.sessionId && panePlaces.pathRefId === browse.pathRef.id
        ? panePlaces.entries : [];
      setPlaces(entries);
      setCurrentPath(entries.find((place) => place.current)?.routingHint ?? "");
      return;
    }
    setCurrentPath("");
    void api.fileLibraryPlaces(browse ?? {}).then((loaded) => {
      if (cancelled) return; setPlaces(loaded); setCurrentPath(loaded.find((place) => place.current)?.routingHint ?? "");
    }).catch((value) => { if (!cancelled) setError(describeError(value)); });
    return () => { cancelled = true; };
    // Selection changes do not read all saved locations again.
  }, [surface?.browse?.sessionId, surface?.browse?.pathRef.id, describeError, panePlaces]);

  async function capturedSelection() {
    const current = currentSurface();
    if (!current || (current.count === 0 && current.selection?.kind !== "all_matching")) return [];
    const sourceContextKey = transferSourceContextKey(current);
    if (current.directorySelection) {
      const expectedCount = current.count ?? 0;
      if (expectedCount > 1000) throw Error("directory_selection_batch_required");
      const captured: TransferTicket[] = [];
      try {
        for (let offset = 0; offset < current.directorySelection.count; offset += 1000) {
          const page = await api.captureTransferSelectionPage({
            sessionId: current.directorySelection.sessionId,
            snapshotId: current.directorySelection.snapshotId,
            offset,
            excludedEntryIds: [...current.directorySelection.excludedEntryIds]
          });
          captured.push(...page);
          if (transferSourceContextKey(currentSurface()) !== sourceContextKey) throw Error("directory_selection_changed");
        }
        if (captured.length !== expectedCount) throw Error("directory_selection_changed");
        return captured;
      } catch (error) {
        await releaseUnused(captured.map((ticket) => ticket.id));
        throw error;
      }
    }
    const captured = await api.captureTransfer(current.selection ? { selection: current.selection } : { refs: current.refs ?? [] });
    if (transferSourceContextKey(currentSurface()) !== sourceContextKey) { await releaseUnused(captured.map((ticket) => ticket.id)); throw Error("transfer_selection_changed"); }
    return captured;
  }
  async function releaseUnused(ids: string[]) {
    await releaseTransferTickets(ids);
  }
  function clipboardFeedback(action: "copy" | "cut", count: number) {
    return t(action === "cut" ? "fmClipboardMoveReady" : "fmClipboardReady")
      .replace("{count}", count.toLocaleString());
  }
  function collect(action: "copy" | "cut" | "basket") {
    const current = currentSurface();
    if (action !== "basket" && current?.directorySelection && (current.count ?? 0) > TRANSFER_BATCH_SIZE) {
      void run(async () => {
        if (useFileManagementStore.getState().transferActive) throw Error("transfer_busy");
        const sourceContextKey = transferSourceContextKey(current);
        if (!sourceContextKey) throw Error("transfer_selection_changed");
        const result = await openFolderDialog({ directory: true, multiple: false, title: t("fmDestination") });
        const destinationDirectory = Array.isArray(result) ? result[0] : result;
        if (!destinationDirectory) return;
        if (transferSourceContextKey(currentSurface()) !== sourceContextKey) throw Error("transfer_selection_changed");
        await startDirectoryBulkTransfer(
          current,
          action === "cut" ? "move" : "copy",
          destinationDirectory,
          sourceContextKey
        );
      });
      return;
    }
    if (isTauri() && action !== "basket") {
      void run(async () => {
        setNotice("");
        if (useFileManagementStore.getState().transferActive) throw Error("transfer_busy");
        const capture = capturedSelection();
        const written = await writeSystemClipboardForCopy(capture, action === "cut");
        if (written) setNotice(clipboardFeedback(action, (await capture).length));
      });
      return;
    }
    void run(async () => {
      if (useFileManagementStore.getState().transferActive) { setError(t("fmTransferBusy")); return; }
      const current = currentSurface();
      if (action === "basket" && current?.directorySelection && (current.count ?? 0) > 1000) {
        await addDirectorySelectionToBasket(current);
        return;
      }
      const tickets = await capturedSelection(); if (!tickets.length) return;
      if (useFileManagementStore.getState().transferActive) {
        await releaseUnused(tickets.map((ticket) => ticket.id)); setError(t("fmTransferBusy")); return;
      }
      const old = useFileManagementStore.getState();
      if (action === "basket") {
        try {
          await api.basketAdd({ ticketIds: tickets.map((ticket) => ticket.id) });
        } finally {
          await releaseUnused(tickets.map((ticket) => ticket.id));
        }
        await refreshBasket(basketPage);
        useFileManagementStore.setState({ basketOpen: false });
        closePanel();
      } else {
        useFileManagementStore.setState({ clipboard: { action: action === "cut" ? "move" : "copy", tickets } });
        await releaseUnused(old.clipboard?.tickets.map((ticket) => ticket.id) ?? []);
      }
      setNotice(action === "basket" ? t("fmAdded") : clipboardFeedback(action, tickets.length));
    });
  }
  async function addDirectorySelectionToBasket(current: NonNullable<ReturnType<typeof currentSurface>>) {
    const selection = current.directorySelection;
    if (!selection) return;
    const contextKey = transferSourceContextKey(current);
    const expectedCount = current.count ?? 0;
    let capturedCount = 0;
    let addedCount = 0;
    try {
      for (let offset = 0; offset < selection.count; offset += 1000) {
        if (!contextKey || transferSourceContextKey(currentSurface()) !== contextKey) throw Error("directory_selection_changed");
        const page = await api.captureTransferSelectionPage({
          sessionId: selection.sessionId,
          snapshotId: selection.snapshotId,
          offset,
          excludedEntryIds: [...selection.excludedEntryIds]
        });
        try {
          if (transferSourceContextKey(currentSurface()) !== contextKey) throw Error("directory_selection_changed");
          capturedCount += page.length;
          if (page.length) addedCount += await api.basketAdd({ ticketIds: page.map((ticket) => ticket.id) });
        } finally {
          await releaseUnused(page.map((ticket) => ticket.id));
        }
        setNotice(t("fmBasketAddProgress").replace("{done}", String(Math.min(capturedCount, expectedCount))).replace("{total}", String(expectedCount)));
      }
      if (capturedCount !== expectedCount) throw Error("directory_selection_changed");
      await refreshBasket(basketPage);
      setNotice(t("fmBasketAddSuccess").replace("{selected}", String(expectedCount)).replace("{added}", String(addedCount)));
      useFileManagementStore.setState({ basketOpen: false });
      closePanel();
    } catch (value) {
      try { await refreshBasket(basketPage); } catch { /* The committed basket rows remain authoritative. */ }
      if (capturedCount > 0) {
        setError(t("fmBasketAddPartial")
          .replace("{done}", String(Math.min(capturedCount, expectedCount)))
          .replace("{total}", String(expectedCount))
          .replace("{error}", describeError(value)));
      } else {
        throw value;
      }
    }
  }
  function showZipCreateDialog() {
    const first = selectedBrowseEntries.length === 1 ? selectedBrowseEntries[0] : null;
    const firstName = first?.displayName ?? "Archive";
    const base = first?.entryKind === "directory" ? firstName : firstName.replace(/\.[^.]+$/, "");
    setZipOutputDirectory(currentSurface()?.routingHint ?? currentPath);
    setZipOutputName(`${base || "Archive"}.zip`);
    setZipOutputError("");
    setZipCreateOpen(true);
  }
  async function chooseZipOutputDirectory() {
    try {
      const selected = await openFolderDialog({ directory: true, multiple: false, title: t("fmChooseZipOutputFolder") });
      if (typeof selected === "string") setZipOutputDirectory(selected);
      setZipOutputError("");
    } catch (value) {
      setZipOutputError(describeError(value));
    }
  }
  async function submitZipCreate(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const directory = zipOutputDirectory.trim();
    const name = zipOutputName.trim();
    if (!directory || !name || /[\\/<>:\"|?*]/.test(name) || name === "." || name === "..") {
      setZipOutputError(t("fmZipOutputInvalid"));
      return;
    }
    setZipOutputError("");
    const filename = /\.zip$/i.test(name) ? name : `${name}.zip`;
    const separator = directory.includes("\\") && !directory.includes("/") ? "\\" : "/";
    const outputPath = `${directory.replace(/[\\/]+$/, "")}${separator}${filename}`;
    setZipCreateOpen(false);
    void run(async () => {
      if (useOperationQueueStore.getState().activeOperationKind) throw Error("operation_already_running");
      const tickets = await capturedSelection();
      if (!tickets.length) return;
      try {
        useOperationQueueStore.setState({ activeOperationKind: "execute", isOperationCanceling: false, operationProgress: null });
        const result = await api.createZip({ ticketIds: tickets.map((ticket) => ticket.id), outputPath, compressionLevel: 6 });
        useFileManagementStore.setState({ results: result.logs });
        await useOperationQueueStore.getState().refreshOperationLogs();
        setNotice(t("fmZipCreated"));
      } finally {
        await releaseUnused(tickets.map((ticket) => ticket.id));
        if (useOperationQueueStore.getState().activeOperationKind === "execute") {
          useOperationQueueStore.setState({ activeOperationKind: null, isOperationCanceling: false, operationProgress: null });
        }
      }
    });
  }
  function showZipExtractDialog() {
    setZipExtractTarget("here");
    setZipConflictPolicy("skip");
    setZipExtractOpen(true);
  }
  function zipExtractSelection(target: ZipExtractTarget, conflictPolicy: "skip" | "keep_both", destinationDirectory?: string) {
    void run(async () => {
      if (useOperationQueueStore.getState().activeOperationKind) throw Error("operation_already_running");
      const tickets = await capturedSelection();
      if (tickets.length !== 1 || tickets[0].isDirectory || !/\.zip$/i.test(tickets[0].name)) {
        await releaseUnused(tickets.map((ticket) => ticket.id));
        throw Error("zip_archive_required");
      }
      try {
        useOperationQueueStore.setState({ activeOperationKind: "execute", isOperationCanceling: false, operationProgress: null });
        const result = await api.extractZip({ ticketId: tickets[0].id, target, destinationDirectory, conflictPolicy });
        useFileManagementStore.setState({ results: result.logs });
        await useOperationQueueStore.getState().refreshOperationLogs();
        setNotice(t("fmZipExtracted"));
      } finally {
        await releaseUnused(tickets.map((ticket) => ticket.id));
        if (useOperationQueueStore.getState().activeOperationKind === "execute") {
          useOperationQueueStore.setState({ activeOperationKind: null, isOperationCanceling: false, operationProgress: null });
        }
      }
    });
  }
  async function submitZipExtract(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    let destination: string | undefined;
    if (zipExtractTarget === "chosen_directory") {
      const selectedPath = isTauri()
        ? await openFolderDialog({ directory: true, multiple: false, title: t("fmChooseExtractDestination") })
        : currentSurface()?.routingHint ?? currentPath;
      if (typeof selectedPath !== "string") return;
      destination = selectedPath;
    }
    setZipExtractOpen(false);
    zipExtractSelection(zipExtractTarget, zipConflictPolicy, destination);
  }
  function beginBasketTransfer(action: "copy" | "move") {
    void run(async () => {
      if (useFileManagementStore.getState().transferActive) throw Error("transfer_busy");
      const total = useFileManagementStore.getState().basketTotal;
      if (!total) return;
      await validateBasketForBulk(total);
      basketBulkTransfer.current = {
        action,
        total,
        nextOffset: 0,
        processed: 0,
        succeeded: 0,
        failed: 0,
        skipped: 0,
        logs: []
      };
      await startNextBasketBulkBatch();
    });
  }
  function clearTransferState(intent?: TransferIntent) {
    const current = useFileManagementStore.getState();
    playExitGhost(document.querySelector('[data-fm-dialog="conflict"]'));
    if (intent && current.activeTransferId !== intent.id) return;
    setTransfer(null); setPlan(null); setConflictTicketIds([]);
    useFileManagementStore.setState({ transferOpen: false, transferActive: false, transferRunning: false, activeTransferId: null, activeTransferTask: null, transferTicketIds: [] });
  }
  function transferCancelRequested() {
    return cancelRequested.current || Boolean(useFileManagementStore.getState().activeTransferTask?.cancelRequested);
  }
  function releaseTransient(intent: TransferIntent) {
    if (intent.origin === "selection" || intent.origin === "external" || intent.origin === "basket") {
      void releaseUnused(intent.tickets.map((ticket) => ticket.id)).catch((value) => {
        if (mounted.current) setError(describeError(value));
      });
    }
  }
  function recordDirectoryBulkBatch(logs: OperationLog[], attempted: number, skipped = 0, failedWithoutLogs = 0, summary?: { succeeded: number; failed: number; skipped: number }) {
    const bulk = directoryBulkTransfer.current;
    if (!bulk) return;
    bulk.processed += attempted;
    bulk.skipped += skipped;
    bulk.failed += failedWithoutLogs;
    bulk.succeeded += summary?.succeeded ?? logs.filter((log) => log.status === "success").length;
    bulk.skipped += summary?.skipped ?? logs.filter((log) => log.status === "skipped").length;
    bulk.failed += summary?.failed ?? logs.filter((log) => log.status !== "success" && log.status !== "skipped").length;
    bulk.logs = [...bulk.logs, ...logs].slice(-1000);
    useFileManagementStore.setState({ results: bulk.logs });
  }
  async function finishDirectoryBulk(errorValue?: unknown) {
    const bulk = directoryBulkTransfer.current;
    if (!bulk) return;
    directoryBulkTransfer.current = null;
    useFileManagementStore.setState({ results: bulk.logs });
    try {
      const affectedSurface = bulk.sourcePaneId
        ? useFileManagementStore.getState().surfaces[bulk.sourcePaneId]?.read()
        : currentSurface();
      const directories = [bulk.sourceDirectory, bulk.destinationDirectory].filter(Boolean);
      affectedSurface?.clear();
      if (pane) await pane.afterMutation(directories);
      else await affectedSurface?.refresh();
      await useOperationQueueStore.getState().refreshOperationLogs();
    } catch (value) {
      errorValue ??= value;
    }
    const unprocessed = Math.max(0, bulk.selectionCount - bulk.processed);
    const failed = bulk.failed + unprocessed;
    setNotice(t(errorValue || failed ? "fmBulkTransferPartial" : "fmBulkTransferFinished")
      .replace("{processed}", String(bulk.processed))
      .replace("{total}", String(bulk.selectionCount))
      .replace("{succeeded}", String(bulk.succeeded))
      .replace("{failed}", String(failed))
      .replace("{skipped}", String(bulk.skipped)));
    if (errorValue) setError(`${t("fmBulkTransferStopped")} ${describeError(errorValue)}`);
    else if (bulk.failed > 0) setPanel("results");
  }
  async function startNextDirectoryBulkBatch() {
    const bulk = directoryBulkTransfer.current;
    if (!bulk) return;
    try {
      if (transferCancelRequested()) {
        await finishDirectoryBulk(new Error("transfer_cancelled"));
        return;
      }
      while (bulk.nextOffset < bulk.selection.count) {
        if (transferSourceContextKey(currentSurface()) !== bulk.sourceContextKey) {
          throw Error("directory_selection_changed");
        }
        const offset = bulk.nextOffset;
        bulk.nextOffset = Math.min(offset + TRANSFER_BATCH_SIZE, bulk.selection.count);
        const tickets = await api.captureTransferSelectionPage({
          sessionId: bulk.selection.sessionId,
          snapshotId: bulk.selection.snapshotId,
          offset,
          excludedEntryIds: [...bulk.selection.excludedEntryIds],
          advanceSnapshot: true
        });
        if (transferSourceContextKey(currentSurface()) !== bulk.sourceContextKey) {
          await releaseUnused(tickets.map((ticket) => ticket.id));
          throw Error("directory_selection_changed");
        }
        bulk.captured += tickets.length;
        if (!tickets.length) continue;
        begin(tickets, bulk.action, "selection", {
          destinationDirectory: bulk.destinationDirectory,
          sourcePaneId: bulk.sourcePaneId,
          sourceContextKey: bulk.sourceContextKey,
          batchProgress: { offset: bulk.processed, total: bulk.selectionCount }
        });
        return;
      }
      if (bulk.captured !== bulk.selectionCount) throw Error("directory_selection_changed");
      await finishDirectoryBulk();
    } catch (value) {
      await finishDirectoryBulk(value);
    }
  }
  function recordBasketBulkBatch(logs: OperationLog[], attempted: number, skipped = 0, failedWithoutLogs = 0, summary?: { succeeded: number; failed: number; skipped: number }) {
    const bulk = basketBulkTransfer.current;
    if (!bulk) return;
    bulk.processed += attempted;
    bulk.skipped += skipped;
    bulk.failed += failedWithoutLogs;
    bulk.succeeded += summary?.succeeded ?? logs.filter((log) => log.status === "success").length;
    bulk.skipped += summary?.skipped ?? logs.filter((log) => log.status === "skipped").length;
    bulk.failed += summary?.failed ?? logs.filter((log) => log.status !== "success" && log.status !== "skipped").length;
    bulk.logs = [...bulk.logs, ...logs].slice(-1000);
    useFileManagementStore.setState({ results: bulk.logs });
  }
  async function validateBasketForBulk(total: number) {
    let seen = 0;
    for (let offset = 0; offset < total; offset += 100) {
      const page = await api.basketPage({ offset, limit: Math.min(100, total - offset) });
      if (page.total !== total) throw Error("basket_changed");
      if (page.entries.some((entry) => entry.status !== "available")) throw Error("basket_entry_unavailable");
      seen += page.entries.length;
    }
    if (seen !== total) throw Error("basket_changed");
  }
  async function finishBasketBulk(errorValue?: unknown) {
    const bulk = basketBulkTransfer.current;
    if (!bulk) return;
    basketBulkTransfer.current = null;
    basketTransferEntries.current = [];
    useFileManagementStore.setState({ results: bulk.logs });
    try {
      const affectedSurface = currentSurface();
      affectedSurface?.clear();
      if (pane) await pane.afterMutation([affectedSurface?.routingHint ?? currentPath].filter(Boolean));
      else await affectedSurface?.refresh();
      await refreshBasket(basketPage);
      await useOperationQueueStore.getState().refreshOperationLogs();
    } catch (value) {
      errorValue ??= value;
    }
    const unprocessed = Math.max(0, bulk.total - bulk.processed);
    const failed = bulk.failed + unprocessed;
    setNotice(t(errorValue || failed ? "fmBulkTransferPartial" : "fmBulkTransferFinished")
      .replace("{processed}", String(bulk.processed))
      .replace("{total}", String(bulk.total))
      .replace("{succeeded}", String(bulk.succeeded))
      .replace("{failed}", String(failed))
      .replace("{skipped}", String(bulk.skipped)));
    if (errorValue) setError(`${t("fmBulkTransferStopped")} ${describeError(errorValue)}`);
    else if (bulk.failed > 0) setPanel("results");
  }
  async function startNextBasketBulkBatch() {
    const bulk = basketBulkTransfer.current;
    if (!bulk) return;
    try {
      if (transferCancelRequested()) {
        await finishBasketBulk(new Error("transfer_cancelled"));
        return;
      }
      if (bulk.nextOffset >= bulk.total) {
        await finishBasketBulk();
        return;
      }
      const offset = bulk.nextOffset;
      const count = Math.min(TRANSFER_BATCH_SIZE, bulk.total - offset);
      const entries: PersistentBasketEntry[] = [];
      for (let pageOffset = offset; pageOffset < offset + count; pageOffset += 100) {
        const page = await api.basketPage({ offset: pageOffset, limit: Math.min(100, offset + count - pageOffset) });
        if (page.total !== bulk.total) throw Error("basket_changed");
        entries.push(...page.entries);
      }
      if (entries.length !== count) throw Error("basket_changed");
      if (entries.some((entry) => entry.status !== "available")) throw Error("basket_entry_unavailable");
      const tickets = await api.basketCapture({ entryIds: entries.map((entry) => entry.id) });
      if (tickets.length !== count) {
        await releaseUnused(tickets.map((ticket) => ticket.id));
        throw Error("basket_changed");
      }
      basketTransferEntries.current = entries;
      bulk.nextOffset += count;
      begin(tickets, bulk.action, "basket", {
        batchProgress: { offset: bulk.processed, total: bulk.total }
      });
    } catch (value) {
      await finishBasketBulk(value);
    }
  }
  function transferContextIsCurrent(intent: TransferIntent) {
    const store = useFileManagementStore.getState();
    const ids = new Set(store.transferTicketIds);
    if (!mounted.current || transferCancelRequested() || !store.transferActive || store.activeTransferId !== intent.id || !intent.tickets.every((ticket) => ids.has(ticket.id))) return false;
    if (intent.sourcePaneId) {
      const source = store.surfaces[intent.sourcePaneId]?.read();
      if (!source || transferSourceContextKey(source) !== intent.sourceContextKey) return false;
    }
    if (intent.destinationPaneId) {
      const target = store.surfaces[intent.destinationPaneId]?.read();
      if (!target) return false;
      // A tree or drag destination carries its own path ref. Normal paste
      // captures just the pane location and derives the same ref from it.
      const destination = intent.destinationBrowse;
      const isPane = !destination || (!destination.syncSource && destination.sessionId === target.browse?.sessionId
        && destination.pathRef.id === target.browse.pathRef.id);
      if (transferDestinationContextKey(target, intent.destinationEntry, destination) !== intent.destinationContextKey
        && (!isPane || transferDestinationContextKey(target, intent.destinationEntry) !== intent.destinationContextKey)) return false;
    }
    return true;
  }
  async function startTransfer(intent: TransferIntent, nextSkip: string[], nextKeepBoth: string[], nextOverwrite: string[]) {
    const store = useFileManagementStore.getState();
    if (!store.transferActive || store.activeTransferId !== intent.id || !intent.tickets.every((ticket) => store.transferTicketIds.includes(ticket.id))) return;
    cancelRequested.current = false; executionSent.current = false;
    setError(""); setNotice("");
    useFileManagementStore.setState({ transferRunning: true, transferOpen: false });
    useFileManagementStore.setState((current) => ({ activeTransferTask: current.activeTransferTask?.id === intent.id ? { ...current.activeTransferTask, intent, phase: "preview", cancelRequested: false, preview: null, conflictTicketIds: [], skip: nextSkip, keepBoth: nextKeepBoth, overwrite: nextOverwrite } : current.activeTransferTask }));
    let preserveConflict = false;
    let continueDirectoryBulk = false;
    let continueBasketBulk = false;
    let finishBulkError: unknown;
    const isDirectoryBulk = () => {
      const bulk = directoryBulkTransfer.current;
      return Boolean(bulk && bulk.sourceContextKey === intent.sourceContextKey && bulk.action === intent.action);
    };
    const isBasketBulk = () => Boolean(
      intent.origin === "basket" && basketBulkTransfer.current?.action === intent.action
    );
    const releaseBulkTickets = async () => {
      if (!isDirectoryBulk() && !isBasketBulk()) return false;
      try {
        await releaseUnused(intent.tickets.map((ticket) => ticket.id));
      } catch (value) {
        finishBulkError = value;
        continueDirectoryBulk = false;
      }
      return true;
    };
    const executionPreview = { current: null as TransferPreview | null };
    const timing = observeTransfer(intent.action);
    try {
      const outcome = await orchestrateTransfer({
        tickets: intent.tickets,
        action: intent.action,
        destinationDirectory: intent.destinationDirectory,
        destinationEntry: intent.destinationEntry,
        destinationBrowse: intent.destinationBrowse,
        newName: intent.newName,
        newNames: intent.newNames,
        skip: nextSkip,
        keepBoth: nextKeepBoth,
        overwrite: nextOverwrite,
      }, {
        preview: (request) => api.previewTransfer(request),
        isCurrent: () => transferContextIsCurrent(intent),
        beforeExecute: async () => {
          if (pane) await pane.beforeMutation();
          else await previewController.closeForFileOperation();
          useFileManagementStore.setState((current) => ({ activeTransferTask: current.activeTransferTask?.id === intent.id ? { ...current.activeTransferTask, phase: "execute" } : current.activeTransferTask }));
        },
        execute: async (acceptedPlan) => {
          executionPreview.current = acceptedPlan;
          if (acceptedPlan.expandsHardLinks) setNotice(t("fmHardLinkCopies"));
          useOperationQueueStore.setState({ activeOperationKind: "execute", isOperationCanceling: false, operationProgress: null });
          if (transferCancelRequested()) throw Error("transfer_cancelled");
          executionSent.current = true;
          useFileManagementStore.setState(({activeTransferTask: task}) => ({
            activeTransferTask: task?.id === intent.id ? {...task, executionId: acceptedPlan.id} : task,
          }));
          const request = { previewId: acceptedPlan.id, confirmed: true };
          timing.emit("execute");
          const result = await (useFileManagementStore.getState().transferPriority ? api.executeTransfer(request, undefined, true) : api.executeTransfer(request));
          timing.complete();
          return result;
        },
      });
      if (outcome.kind === "conflicts") {
        preserveConflict = true;
        setPlan(outcome.preview); setConflictTicketIds(outcome.ticketIds);
        setPreviewPage(Math.floor(Math.max(0, intent.tickets.findIndex((ticket) => ticket.id === outcome.ticketIds[0])) / PAGE_SIZE));
        const statuses = { ...useFileManagementStore.getState().statuses };
        outcome.ticketIds.forEach((id) => { statuses[id] = t("fmConflict"); });
        useFileManagementStore.setState((current) => ({ statuses, transferOpen: true, transferRunning: false, activeTransferTask: current.activeTransferTask?.id === intent.id ? { ...current.activeTransferTask, phase: "awaiting_conflict", preview: outcome.preview, conflictTicketIds: outcome.ticketIds, skip: nextSkip, keepBoth: nextKeepBoth, overwrite: nextOverwrite } : current.activeTransferTask }));
        return;
      }
      if (outcome.kind === "failed") {
        const statuses = { ...useFileManagementStore.getState().statuses };
        outcome.preview.rows.forEach((row) => { if (row.error && !row.skipped) statuses[row.ticketId] = describeError(row.error); });
        useFileManagementStore.setState({ statuses });
        setError([...new Set(outcome.errors)].map((item) => describeError(item)).join("\n"));
        if (isDirectoryBulk()) {
          const skipped = outcome.preview.rows.filter((row) => row.skipped).length;
          recordDirectoryBulkBatch([], intent.tickets.length, skipped, intent.tickets.length - skipped);
          continueDirectoryBulk = true;
        } else if (isBasketBulk()) {
          const skipped = outcome.preview.rows.filter((row) => row.skipped).length;
          recordBasketBulkBatch([], intent.tickets.length, skipped, intent.tickets.length - skipped);
          continueBasketBulk = true;
        }
        clearTransferState(intent);
        if (!await releaseBulkTickets()) releaseTransient(intent);
        return;
      }
      if (outcome.kind === "stale") {
        if (transferCancelRequested()) setNotice(t("fmCancelled"));
        else setError(describeError("transfer_preview_stale"));
        if (isDirectoryBulk() || isBasketBulk()) finishBulkError = new Error(transferCancelRequested() ? "transfer_cancelled" : isDirectoryBulk() ? "directory_selection_changed" : "basket_changed");
        clearTransferState(intent);
        if (!await releaseBulkTickets()) releaseTransient(intent);
        return;
      }
      if (outcome.kind === "all-skipped") {
        const statuses = { ...useFileManagementStore.getState().statuses };
        outcome.preview.rows.forEach((row) => { if (row.skipped) statuses[row.ticketId] = t("fmSkipped"); });
        useFileManagementStore.setState({ statuses });
        if (isDirectoryBulk()) {
          recordDirectoryBulkBatch([], intent.tickets.length, intent.tickets.length);
          continueDirectoryBulk = true;
        } else if (isBasketBulk()) {
          recordBasketBulkBatch([], intent.tickets.length, intent.tickets.length);
          continueBasketBulk = true;
        } else setNotice(t("fmAllSkipped"));
        clearTransferState(intent);
        if (!await releaseBulkTickets()) releaseTransient(intent);
        return;
      }

      const acceptedPlan = outcome.preview; const result = outcome.result;
      const rows = acceptedPlan.rows.filter((row) => !row.skipped && row.preview);
      const succeeded = new Set<string>(); const statuses = { ...useFileManagementStore.getState().statuses };
      acceptedPlan.rows.filter((row) => row.skipped).forEach((row) => { statuses[row.ticketId] = t("fmSkipped"); });
      const ticketLogs = rows.map((row) => {
        const ticket = intent.tickets.find((item) => item.id === row.ticketId);
        const root = ticket ? normalizePathLike(ticket.path) : "";
        const belongs = (path?: string) => {
          if (!root || !path) return false;
          const candidate = normalizePathLike(path);
          return candidate === root || candidate.startsWith(`${root}/`);
        };
        const logs = result.logs.filter((log) => belongs(log.source_path) || belongs(log.path_before));
        const allSucceeded = logs.length > 0 && logs.every((log) => log.status === "success");
        const allSkipped = logs.length > 0 && logs.every((log) => log.status === "skipped");
        const hasFailure = logs.length === 0 || logs.some((log) => log.status !== "success" && log.status !== "skipped");
        const succeededCount = logs.filter((log) => log.status === "success").length;
        const firstFailure = logs.find((log) => log.status !== "success" && log.status !== "skipped");
        if (allSucceeded) {
          statuses[row.ticketId] = t("fmSucceeded");
          succeeded.add(row.ticketId);
        } else if (allSkipped) {
          statuses[row.ticketId] = t("fmSkipped");
        } else if (logs.some((log) => log.status === "manual_review" || log.status === "pending")) {
          statuses[row.ticketId] = t("fmTaskNeedsReview");
        } else if (succeededCount > 0) {
          statuses[row.ticketId] = t("fmTaskPartial");
        } else {
          statuses[row.ticketId] = firstFailure?.error_message
            ? localizedStableError(firstFailure.error_message, t)
            : t("fmFailed");
        }
        return { row, logs, allSucceeded, hasFailure };
      });
      const logicalSummary = {
        succeeded: ticketLogs.filter((item) => item.allSucceeded).length,
        failed: ticketLogs.filter((item) => item.hasFailure).length,
        // A partially skipped folder stays on the clipboard as a single ticket.
        skipped: ticketLogs.filter((item) => !item.allSucceeded && !item.hasFailure).length,
      };
      const current = useFileManagementStore.getState();
      const directoryBulk = isDirectoryBulk() ? directoryBulkTransfer.current : null;
      const basketBulk = isBasketBulk() ? basketBulkTransfer.current : null;
      if (directoryBulk) {
        recordDirectoryBulkBatch(
          result.logs,
          intent.tickets.length,
          acceptedPlan.rows.filter((row) => row.skipped).length,
          0,
          logicalSummary
        );
        continueDirectoryBulk = !transferCancelRequested();
        if (!continueDirectoryBulk) finishBulkError = new Error("transfer_cancelled");
        setNotice(t("fmBulkTransferProgress")
          .replace("{processed}", String(directoryBulk.processed))
          .replace("{total}", String(directoryBulk.selectionCount)));
      } else if (basketBulk) {
        recordBasketBulkBatch(
          result.logs,
          intent.tickets.length,
          acceptedPlan.rows.filter((row) => row.skipped).length,
          0,
          logicalSummary
        );
        continueBasketBulk = !transferCancelRequested();
        if (!continueBasketBulk) finishBulkError = new Error("transfer_cancelled");
        setNotice(t("fmBulkTransferProgress")
          .replace("{processed}", String(basketBulk.processed))
          .replace("{total}", String(basketBulk.total)));
      }
      useFileManagementStore.setState({ results: directoryBulk?.logs ?? basketBulk?.logs ?? result.logs, statuses, basketOpen: false,
        ...(intent.action === "move" || intent.action === "trash" ? {
          clipboard: current.clipboard ? { ...current.clipboard, tickets: current.clipboard.tickets.filter((ticket) => !succeeded.has(ticket.id)) } : null,
        } : {}) });
      if (intent.origin === "basket" && intent.action === "move") {
        const moves = result.logs.flatMap((log) => {
          if (log.operation_type !== "move" || log.status !== "success") return [];
          const entry = basketTransferEntries.current.find((candidate) => candidate.path === log.path_before);
          return entry ? [{ entryId: entry.id, operationLogId: log.id }] : [];
        });
        if (moves.length) {
          try { await api.basketReconcileMoves({ moves }); }
          catch (value) { setError(describeError(value)); }
        }
        basketTransferEntries.current = [];
        try { await refreshBasket(basketPage); }
        catch (value) { setError(describeError(value)); }
      }
      if (result.logs.some((log) => log.status !== "success")) setPanel("results");
      const batch = groupOperationLogs(result.logs)[0];
      const needsReview = result.logs.some((log) => log.status === "manual_review" || log.status === "pending");
      setNotice(needsReview ? t("fmTaskNeedsReview")
        : transferCancelRequested() && result.logs.some((log) => log.status !== "success") ? t("fmCancelled")
          : batch && (batch.failed > 0 || batch.skipped > 0) ? t(taskBatchStatus(batch, false))
            : acceptedPlan.expandsHardLinks ? t("fmHardLinkCopies") : t("fmFinished"));
      previewController.close("escape");
      const affectedSurface = intent.sourcePaneId ? useFileManagementStore.getState().surfaces[intent.sourcePaneId]?.read() : currentSurface();
      if (!directoryBulk && !basketBulk && intent.tickets.length > 0 && (!intent.sourceContextKey || transferSourceContextKey(affectedSurface) === intent.sourceContextKey)) affectedSurface?.clear();
      clearTransferState(intent);
      try {
        // Both projections depend on the committed operation. A slow or failed
        // Browse refresh must not hold back History (or hide its error).
        const refresh = async () => {
          if (directoryBulk || basketBulk) return;
          const directories = [acceptedPlan.destinationDirectory, ...intent.tickets.map((ticket) => parentPath(ticket.path))].filter(Boolean);
          // A child Browse location can have a display hint different from the
          // canonical Journal path. Only invalidate the captured destination.
          const destination = intent.destinationPaneId && useFileManagementStore.getState().surfaces[intent.destinationPaneId]?.read();
          if (destination && !intent.destinationEntry && destination.routingHint
            && transferDestinationContextKey(destination) === intent.destinationContextKey) {
            if (!directories.includes(destination.routingHint)) directories.push(destination.routingHint);
          }
          if (pane) await pane.afterMutation(directories); else await affectedSurface?.refresh();
          timing.emit("refreshed");
        };
        const updates = await Promise.allSettled([
          refresh(),
          useOperationQueueStore.getState().refreshOperationLogs().then(() => timing.emit("history"))
        ]);
        const failure = updates.find(update => update.status === "rejected");
        if (failure) throw failure.reason;
      } catch (value) { setError(`${t("fmRefreshFailed")} ${readableError(value)}`); }
      if (directoryBulk || basketBulk) await releaseBulkTickets();
      else if (intent.origin === "selection" || intent.origin === "external" || intent.origin === "basket") releaseTransient(intent);
      else if (intent.action === "move" || intent.action === "trash") {
        try { await releaseUnused([...succeeded]); } catch (value) { setError(`${t("fmRefreshFailed")} ${readableError(value)}`); }
      }
    } catch (value) {
      const detail = readableError(value);
      const directoryBulk = isDirectoryBulk();
      const basketBulk = isBasketBulk();
      setError(executionSent.current
        ? transferCancelRequested() ? t("fmCancelled") : `${t("fmExecutionUncertain")} ${detail}`
        : transferCancelRequested() || detail.includes("transfer_cancelled") ? t("fmCancelled") : describeError(value));
      clearTransferState(intent);
      if (!await releaseBulkTickets()) releaseTransient(intent);
      if (directoryBulk || basketBulk) {
        if (!executionSent.current && !transferCancelRequested()
          && !detail.includes("directory_selection_changed")
          && !detail.includes("browse_selection_snapshot_stale")
          && !detail.includes("transfer_selection_changed")
          && !detail.includes("basket_changed")
          && !detail.includes("basket_entry_unavailable")) {
          if (directoryBulk) {
            recordDirectoryBulkBatch([], intent.tickets.length, 0, intent.tickets.length);
            continueDirectoryBulk = true;
          } else {
            recordBasketBulkBatch([], intent.tickets.length, 0, intent.tickets.length);
            continueBasketBulk = true;
          }
        } else {
          finishBulkError = value;
        }
      }
      if (executionSent.current) {
        try { await useOperationQueueStore.getState().refreshOperationLogs(); } catch { /* Keep the operation error visible. */ }
        try {
          const directories = [executionPreview.current?.destinationDirectory ?? intent.destinationDirectory,
            ...intent.tickets.map((ticket) => parentPath(ticket.path))].filter(Boolean);
          const affectedSurface = intent.sourcePaneId
            ? useFileManagementStore.getState().surfaces[intent.sourcePaneId]?.read()
            : currentSurface();
          if (!directoryBulk && !basketBulk) {
            if (pane) await pane.afterMutation(directories);
            else await affectedSurface?.refresh();
          }
        } catch { /* The uncertain execution result remains visible above. */ }
      }
    } finally {
      timing.finish();
      if (useOperationQueueStore.getState().activeOperationKind === "execute") {
        useOperationQueueStore.setState({ activeOperationKind: null, isOperationCanceling: false, operationProgress: null });
      }
      executionSent.current = false;
      const current = useFileManagementStore.getState();
      if (!preserveConflict && current.transferActive && current.activeTransferId === intent.id) {
        clearTransferState(intent);
      }
      if (finishBulkError !== undefined) {
        if (directoryBulkTransfer.current) await finishDirectoryBulk(finishBulkError);
        else if (basketBulkTransfer.current) await finishBasketBulk(finishBulkError);
      } else if (continueDirectoryBulk) await startNextDirectoryBulkBatch();
      else if (continueBasketBulk) await startNextBasketBulkBatch();
    }
  }
  function begin(
    tickets: TransferTicket[],
    action: TransferAction,
    origin: TransferOrigin,
    options: Partial<Pick<TransferIntent, "destinationDirectory" | "destinationEntry" | "destinationPaneId" | "destinationContextKey" | "sourcePaneId" | "sourceContextKey" | "newName" | "newNames">> & { destinationBrowse?: TransferIntent["destinationBrowse"] | null; batchProgress?: { offset: number; total: number } } = {},
    initialKeepBoth: string[] = [],
  ) {
    const store = useFileManagementStore.getState();
    const createAction = action === "create_directory" || action === "create_file";
    if (!tickets.length && !createAction) return;
    if ((action === "rename" && ((tickets.length === 1 && !options.newName?.trim() && !options.newNames?.[tickets[0].id]?.trim()) || (tickets.length > 1 && (!options.newNames || Object.keys(options.newNames).length !== tickets.length))))
      || (createAction && !options.newName?.trim())) {
      setError(describeError(action === "rename" ? "transfer_rename_selection_invalid" : action === "create_file" ? "transfer_create_file_request_invalid" : "transfer_create_directory_request_invalid"));
      if (origin === "selection" || origin === "external" || origin === "basket") void releaseUnused(tickets.map((ticket) => ticket.id));
      return;
    }
    if (store.transferActive || store.transferOpen) {
      setError(t("fmTransferBusy"));
      if (origin === "selection" || origin === "external" || origin === "basket") void releaseUnused(tickets.map((ticket) => ticket.id));
      return;
    }
    if (useOperationQueueStore.getState().activeOperationKind) {
      setError(t("fmTransferBusy"));
      if (origin === "selection" || origin === "external" || origin === "basket") void releaseUnused(tickets.map((ticket) => ticket.id));
      return;
    }
    const destinationPaneId = options.destinationPaneId ?? (options.destinationDirectory === undefined ? pane?.id : undefined);
    const destinationSurface = destinationPaneId ? store.surfaces[destinationPaneId]?.read() : currentSurface();
    const destinationEntry = options.destinationEntry;
    const destinationDirectory = destinationEntry ? "" : options.destinationDirectory ?? destinationSurface?.routingHint ?? currentPath;
    if (!destinationEntry && !destinationDirectory.trim()) {
      setError(t("fmDestinationRequired"));
      if (origin === "selection" || origin === "external" || origin === "basket") void releaseUnused(tickets.map((ticket) => ticket.id));
      return;
    }
    const intent: TransferIntent = {
      id: crypto.randomUUID(), tickets, action, origin, destinationDirectory, destinationEntry,
      destinationBrowse: options.destinationBrowse === null ? undefined : options.destinationBrowse ?? (!destinationEntry && destinationPaneId && destinationSurface?.browse ? { sessionId: destinationSurface.browse.sessionId, pathRef: destinationSurface.browse.pathRef } : undefined),
      newName: options.newName?.trim(),
      newNames: options.newNames,
      destinationPaneId,
      destinationContextKey: options.destinationContextKey ?? transferDestinationContextKey(destinationSurface, destinationEntry) ?? undefined,
      sourcePaneId: options.sourcePaneId,
      sourceContextKey: options.sourceContextKey,
    };
    closePanel(false); setError("");
    setNotice("");
    restoreRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const sourceSummary = tickets.length <= 2
      ? tickets.map((ticket) => displayPathWithoutNamespace(ticket.path)).join(" · ")
      : `${displayPathWithoutNamespace(tickets[0]!.path)} · +${tickets.length - 1}`;
    useFileManagementStore.setState({ results: [], transferOpen: false, transferActive: true, transferRunning: true, activeTransferId: intent.id, transferTicketIds: tickets.map((ticket) => ticket.id), activeTransferTask: {
      id: intent.id, origin, intent, action, sourceSummary, destinationSummary: intent.destinationEntry ? t("fmDestination") : displayPathWithoutNamespace(destinationDirectory),
      totalItems: createAction ? null : options.batchProgress?.total ?? tickets.length,
      progressOffset: options.batchProgress?.offset ?? 0,
      phase: "preview", cancelRequested: false,
      preview: null, conflictTicketIds: [], skip: [], keepBoth: [], overwrite: []
    } });
    setTransfer(intent); setPlan(null); setConflictTicketIds([]); setSkip([]); setKeepBoth(initialKeepBoth); setOverwrite([]); setPreviewPage(0); setResultPage(0);
    void startTransfer(intent, [], initialKeepBoth, []);
  }
  function dismissNotice() {
    setError(""); setNotice("");
  }
  function closeTransfer() {
    const active = transferRef.current;
    const store = useFileManagementStore.getState();
    if (store.transferRunning) return;
    cancelRequested.current = true; clearTransferState(active ?? undefined); setSkip([]); setKeepBoth([]); setOverwrite([]);
    if (active) releaseTransient(active);
    else if (store.activeTransferTask && (store.activeTransferTask.origin === "selection" || store.activeTransferTask.origin === "external" || store.activeTransferTask.origin === "basket")) void releaseUnused(store.transferTicketIds).catch(() => {});
  }
  function cancelRunningTransfer() {
    const activeTask = useFileManagementStore.getState().activeTransferTask;
    if (!activeTask) return;
    if (!useFileManagementStore.getState().transferRunning) { closeTransfer(); return; }
    cancelRequested.current = true;
    useFileManagementStore.setState((current) => ({ activeTransferTask: current.activeTransferTask?.id === activeTask.id ? { ...current.activeTransferTask, phase: "canceling", cancelRequested: true } : current.activeTransferTask }));
    if (activeTask.executionId) void api.controlTransfer({previewId: activeTask.executionId, cancel: true}).catch((value) => {
      if (useFileManagementStore.getState().activeTransferTask?.id !== activeTask.id) return;
      cancelRequested.current = false;
      setError(describeError(value));
      useFileManagementStore.setState((current) => ({ activeTransferTask: current.activeTransferTask ? { ...current.activeTransferTask, phase: "execute", cancelRequested: false } : null }));
    });
  }
  function dispatchQueued(queue: TransferTicket[], action: "copy" | "move", all: boolean) {
    const store = useFileManagementStore.getState();
    const target = currentSurface();
    if (store.queuedTickets !== queue || !queue.length || !focused || (pane && store.activePaneId !== pane.id)
      || !target?.browse || !target.routingHint?.trim() || transferDestinationContextKey(target) !== transferDestinationContextKey(surface)) {
      setError(t("fmStale"));
      return;
    }
    if (store.transferOpen || store.pendingTransfer || store.backgroundCount >= 4) {
      setError(t("fmTransferBusy"));
      return;
    }
    const claimed = all ? queue : queue.slice(0, 1);
    const destinationDirectory = target.routingHint;
    const destinationBrowse = target.browse;
    const context = transferDestinationContextKey(target);
    useFileManagementStore.setState({ queuedTickets: queue.slice(claimed.length), backgroundCount: store.backgroundCount + 1 });
    // Queue submissions own their own callbacks and tickets. The foreground
    // inspector is free to handle other operations while execution is pending.
    void (async () => {
      let handedOff = false;
      try {
        const outcome = await orchestrateTransfer({
          tickets: claimed, action, destinationDirectory, destinationBrowse,
          skip: [], keepBoth: [], overwrite: [],
        }, {
          preview: request => api.previewTransfer(request),
          isCurrent: () => mounted.current && transferDestinationContextKey(currentSurface()) === context,
          beforeExecute: async () => {
            if (pane) await pane.beforeMutation();
            else await previewController.closeForFileOperation();
          },
          execute: plan => {
            if (plan.expandsHardLinks) setNotice(t("fmHardLinkCopies"));
            const request = {previewId:plan.id, confirmed:true};
            return store.transferPriority ? api.executeTransfer(request, undefined, true) : api.executeTransfer(request);
          },
        });
        if (outcome.kind === "conflicts") {
          const live = useFileManagementStore.getState();
          if (!live.transferActive && !live.transferOpen && !useOperationQueueStore.getState().activeOperationKind) {
            handedOff = true;
            begin(claimed,action,"selection",{destinationBrowse});
          } else {
            // No mutation was submitted. Return the exact tickets for fresh review.
            useFileManagementStore.setState({queuedTickets:[...claimed,...live.queuedTickets]});
            handedOff = true;
            setError(t("fmTaskAwaitingConflict"));
          }
          return;
        }
        if (outcome.kind !== "executed") throw Error(outcome.kind === "failed" ? outcome.errors[0] : "transfer_preview_stale");
        const { logs } = outcome.result;
        if (mounted.current) {
          setNotice(!logs.every(log => log.status === "success") ? t("fmTaskNeedsReview")
            : outcome.preview.expandsHardLinks ? t("fmHardLinkCopies") : t("fmFinished"));
          useFileManagementStore.setState({results:logs});
        }
        const directories = [outcome.preview.destinationDirectory, ...claimed.map(ticket => parentPath(ticket.path))];
        if (pane) await pane.afterMutation(directories); else await currentSurface()?.refresh();
      } catch (value) {
        if (/stale|expired|source_changed|destination_changed|target_changed|reconfirmation_required|permission_denied/i.test(String(value))) {
          // Display only. No ticket, preview or executable path is retained for replay.
          const review = { name: claimed[0].name, count: claimed.length, destination: destinationDirectory };
          useFileManagementStore.setState(s => ({transferReview: [review, ...s.transferReview].slice(0, 100)}));
        }
        if (mounted.current) setError(describeError(value));
      } finally {
        useFileManagementStore.setState(s => ({backgroundCount: Math.max(0,s.backgroundCount - 1)}));
        if (!handedOff) await releaseUnused(claimed.map(ticket => ticket.id)).catch(() => undefined);
        await useOperationQueueStore.getState().refreshOperationLogs().catch(() => undefined);
      }
    })();
  }
  async function retryFailedOperation(log: OperationLog, restart?: boolean) {
    if (restart === undefined ? !canRetryOperation(log) : !copyCheckpoint(log)) return;
    await run(async () => {
      const destinationDirectory = parentPath(log.path_after);
      const tickets = await api.captureTransfer(restart === undefined
        ? { retryLogId: log.id, action: log.operation_type, destinationDirectory }
        : { resumeLogId: log.id, restart, destinationDirectory });
      if (tickets.length !== 1) {
        await releaseUnused(tickets.map((ticket) => ticket.id));
        throw Error("transfer_retry_source_changed");
      }
      begin(tickets, log.operation_type as "copy" | "move" | "duplicate", "external", { destinationDirectory: parentPath(log.path_after) });
    });
  }
  async function startDirectoryBulkTransfer(
    source: NonNullable<ReturnType<typeof currentSurface>>,
    action: DirectoryBulkTransfer["action"],
    destinationDirectory: string,
    sourceContextKey: string
  ) {
    const selection = source.directorySelection;
    const selectionCount = source.count;
    if (!selection || selectionCount === null || selectionCount <= TRANSFER_BATCH_SIZE) {
      throw Error("directory_selection_batch_required");
    }
    directoryBulkTransfer.current = {
      selection,
      action,
      sourceContextKey,
      sourcePaneId: pane?.id,
      sourceDirectory: source.routingHint ?? currentPath,
      destinationDirectory,
      selectionCount,
      nextOffset: 0,
      captured: 0,
      processed: 0,
      succeeded: 0,
      failed: 0,
      skipped: 0,
      logs: []
    };
    await startNextDirectoryBulkBatch();
  }
  async function moveSelection() {
    if (useFileManagementStore.getState().transferActive) { setError(t("fmTransferBusy")); return; }
    await run(async () => {
      const source = currentSurface();
      const sourceContextKey = transferSourceContextKey(source ?? undefined);
      if (source?.directorySelection && (source.count ?? 0) > TRANSFER_BATCH_SIZE) {
        if (!sourceContextKey) throw Error("transfer_selection_changed");
        const result = await openFolderDialog({ directory: true, multiple: false, title: t("fmDestination") });
        const destinationDirectory = Array.isArray(result) ? result[0] : result;
        if (!destinationDirectory) return;
        if (transferSourceContextKey(currentSurface()) !== sourceContextKey) throw Error("transfer_selection_changed");
        const sameDirectory = platform === "win32"
          ? destinationDirectory.toLowerCase() === (source.routingHint ?? currentPath).toLowerCase()
          : destinationDirectory === (source.routingHint ?? currentPath);
        if (sameDirectory) { setError(t("fmDirectorySelectionSameDestination")); return; }
        await startDirectoryBulkTransfer(source, "move", destinationDirectory, sourceContextKey);
        return;
      }
      const tickets = await capturedSelection(); if (!tickets.length) return;
      const result = await openFolderDialog({ directory: true, multiple: false, title: t("fmDestination") });
      const destinationDirectory = Array.isArray(result) ? result[0] : result;
      if (!destinationDirectory) { await releaseUnused(tickets.map((ticket) => ticket.id)); return; }
      if (!sourceContextKey || transferSourceContextKey(currentSurface()) !== sourceContextKey) {
        await releaseUnused(tickets.map((ticket) => ticket.id)); throw Error("transfer_selection_changed");
      }
      begin(tickets, "move", "selection", { destinationDirectory, sourcePaneId: pane?.id, sourceContextKey });
    });
  }
  async function duplicateSelection() {
    if (useFileManagementStore.getState().transferActive) { setError(t("fmTransferBusy")); return; }
    await run(async () => {
      const source = currentSurface();
      const sourceContextKey = transferSourceContextKey(source ?? undefined);
      const tickets = await capturedSelection();
      if (!tickets.length) return;
      const destinationDirectory = parentPath(tickets[0]!.path);
      const sameDirectory = tickets.every((ticket) => {
        const ticketDirectory = parentPath(ticket.path);
        return platform === "win32"
          ? ticketDirectory.toLowerCase() === destinationDirectory.toLowerCase()
          : ticketDirectory === destinationDirectory;
      });
      if (!destinationDirectory || !sameDirectory) {
        await releaseUnused(tickets.map((ticket) => ticket.id));
        setError(t("fmDuplicateSingleFolder"));
        return;
      }
      if (!sourceContextKey || transferSourceContextKey(currentSurface()) !== sourceContextKey) {
        await releaseUnused(tickets.map((ticket) => ticket.id));
        throw Error("transfer_selection_changed");
      }
      begin(tickets, "duplicate", "selection", {
        destinationDirectory,
        sourcePaneId: pane?.id,
        sourceContextKey,
      }, tickets.map((ticket) => ticket.id));
    });
  }
  function trashSelection(action: "trash" | "system_trash" = settings.deleteDestination === "system_trash" ? "system_trash" : "trash") {
    if (useFileManagementStore.getState().transferActive) { setError(t("fmTransferBusy")); return; }
    void run(async () => {
      const source = currentSurface();
      const sourceContextKey = transferSourceContextKey(source);
      if (source?.directorySelection && (source.count ?? 0) > TRANSFER_BATCH_SIZE) {
        if (!sourceContextKey) throw Error("transfer_selection_changed");
        await startDirectoryBulkTransfer(
          source,
          action,
          source.routingHint ?? currentPath,
          sourceContextKey
        );
        return;
      }
      const tickets = await capturedSelection();
      if (!tickets.length || !sourceContextKey || transferSourceContextKey(currentSurface()) !== sourceContextKey) {
        await releaseUnused(tickets.map((ticket) => ticket.id));
        if (tickets.length) throw Error("transfer_selection_changed");
        return;
      }
      begin(tickets, action, "selection", {
        destinationDirectory: parentPath(tickets[0]!.path),
        sourcePaneId: pane?.id,
        sourceContextKey,
      });
    });
  }
  function renameSelection() {
    startRename();
  }
  function startRename(inline?: InlineRenameRequest) {
    if (useFileManagementStore.getState().transferActive) { setError(t("fmTransferBusy")); return; }
    void run(async () => {
      const sourceContextKey = transferSourceContextKey(currentSurface());
      if (inline && (pane?.id !== inline.paneId || sourceContextKey !== inline.sourceContextKey)) {
        throw Error("transfer_selection_changed");
      }
      const tickets = await capturedSelection();
      if (tickets.length !== 1 || !sourceContextKey || transferSourceContextKey(currentSurface()) !== sourceContextKey) {
        await releaseUnused(tickets.map((ticket) => ticket.id));
        throw Error("transfer_rename_selection_invalid");
      }
      closePanel(false);
      restoreRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      if (inline) {
        if (tickets[0]!.name !== inline.originalName || useFileManagementStore.getState().activePaneId !== inline.paneId) {
          await releaseUnused(tickets.map(ticket => ticket.id));
          throw Error("transfer_selection_changed");
        }
        begin(tickets, "rename", "selection", {
          destinationDirectory: parentPath(tickets[0]!.path),
          sourcePaneId: inline.paneId, sourceContextKey, newName: inline.newName,
        });
        return;
      }
      setNewName(tickets[0]!.name);
      setNameIntent({
        action: "rename",
        tickets,
        destinationDirectory: parentPath(tickets[0]!.path),
        sourcePaneId: pane?.id,
        sourceContextKey,
      });
    });
  }
  function batchRenameSelection() {
    if (!canBatchRenameBrowse || useFileManagementStore.getState().transferActive) return;
    void run(async () => {
      const current = currentSurface();
      const browseSource = current?.browseSource;
      const contextKey = transferSourceContextKey(current);
      if (!current || !range || !browseSource || current.signature !== surface?.signature ||
          current.count !== selectedBrowseEntries.length) throw Error("transfer_selection_changed");
      const selected = browseSource.entries.filter(entry => browseSource.selectedIds.has(entry.entryRef.entryId));
      const batch = selected.slice(range.start, range.end);
      if (selected.length !== selectedBrowseEntries.length || batch.some((entry, i) =>
          entry.entryRef.entryId !== selectedBrowseEntries[range.start + i]?.entryRef.entryId) ||
          !isBrowseBatchRenameSelectionEligible(
        batch.map((entry) => ({ id: entry.entryRef.entryId, entryKind: entry.entryKind })),
        Boolean(current.directorySelection)
      )
        || !contextKey) throw Error("transfer_rename_selection_invalid");
      const tickets = ranges.length > 1
        ? await api.captureTransfer({ refs: batch.map(entry => entry.entryRef) })
        : await capturedSelection();
      if (tickets.length !== batch.length || transferSourceContextKey(currentSurface()) !== contextKey) {
        await releaseUnused(tickets.map((ticket) => ticket.id));
        throw Error("transfer_selection_changed");
      }
      // Display metadata is advisory only. Ticket IDs still own preview and execution.
      const metadata = new Map<string, (typeof browseSource.entries)[number] | undefined>();
      for (const entry of browseSource.entries) {
        if (!browseSource.selectedIds.has(entry.entryRef.entryId)) continue;
        // Lossy display collisions cannot identify a ticket's timestamp.
        metadata.set(entry.displayName, metadata.has(entry.displayName) ? undefined : entry);
      }
      setBatchRenameTickets(tickets.map(ticket => {
        const entry = metadata.get(ticket.name);
        return { ...ticket, modifiedAt: entry?.modifiedAt, createdAt: entry?.createdAt };
      }));
      setBatchRenameSourceKey(contextKey);
      setBatchRenameOpen(true);
      closePanel(false);
      restoreRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    });
  }
  function closeBatchRename() {
    setBatchRenameOpen(false);
    setBatchRenameSourceKey(null);
    const ids = batchRenameTickets.map((ticket) => ticket.id);
    setBatchRenameTickets([]);
    if (ids.length) void releaseUnused(ids);
    restoreRef.current?.focus();
  }
  async function confirmBatchRename(rows: { fileId: string; name: string }[]) {
    const sourceKey = batchRenameSourceKey;
    const current = currentSurface();
    if (!sourceKey || transferSourceContextKey(current) !== sourceKey) {
      setError(t("wbSelectionChanged"));
      closeBatchRename();
      return;
    }
    const names = Object.fromEntries(rows.map((row) => [row.fileId, row.name]));
    const activeTickets = batchRenameTickets.filter((ticket) => names[ticket.id] !== undefined);
    const unusedIds = batchRenameTickets.filter((ticket) => names[ticket.id] === undefined).map((ticket) => ticket.id);
    if (unusedIds.length) await releaseUnused(unusedIds);
    setBatchRenameOpen(false);
    setBatchRenameSourceKey(null);
    setBatchRenameTickets([]);
    if (!activeTickets.length) return;
    begin(activeTickets, "rename", "selection", {
      destinationDirectory: parentPath(activeTickets[0]!.path),
      sourcePaneId: pane?.id ?? useFileManagementStore.getState().activePaneId ?? undefined,
      sourceContextKey: sourceKey,
      newNames: names,
    });
  }
  function createDirectory() {
    const current = currentSurface();
    if (!current?.browse || !current.routingHint) return;
    if (useFileManagementStore.getState().transferActive) { setError(t("fmTransferBusy")); return; }
    closePanel(false);
    restoreRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setNewName(t("fmNewFolderDefault"));
    setNameIntent({
      action: "create_directory",
      tickets: [],
      destinationDirectory: current.routingHint,
      destinationPaneId: pane?.id,
      destinationContextKey: transferDestinationContextKey(current) ?? undefined,
    });
  }
  function createEmptyFile() {
    const current = currentSurface();
    if (!current?.browse || !current.routingHint) return;
    if (useFileManagementStore.getState().transferActive) { setError(t("fmTransferBusy")); return; }
    closePanel(false);
    restoreRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setNewName("");
    setNameIntent({
      action: "create_file",
      tickets: [],
      destinationDirectory: current.routingHint,
      destinationPaneId: pane?.id,
      destinationContextKey: transferDestinationContextKey(current) ?? undefined,
    });
  }
  function cancelNameEntry() {
    const pending = nameIntent;
    playExitGhost(document.querySelector('[data-fm-dialog="name"]'));
    setNameIntent(null);
    if (pending?.action === "rename") void releaseUnused(pending.tickets.map((ticket) => ticket.id));
    restoreRef.current?.focus();
  }
  function submitNameEntry() {
    const pending = nameIntent;
    const trimmedName = newName.trim();
    if (!pending || !canSubmitName) return;
    playExitGhost(document.querySelector('[data-fm-dialog="name"]'));
    setNameIntent(null);
    begin(pending.tickets, pending.action, "selection", {
      destinationDirectory: pending.destinationDirectory,
      sourcePaneId: pending.sourcePaneId,
      sourceContextKey: pending.sourceContextKey,
      destinationPaneId: pending.destinationPaneId,
      destinationContextKey: pending.destinationContextKey,
      newName: trimmedName,
    });
  }
  function paste(forceMove = false) {
    if (isTauri() && pane) {
      void run(async () => {
        setNotice("");
        const captured = await readSystemClipboardForPaste(pane.id);
        if (!captured.tickets.length) { setNotice(t("fmSystemClipboardEmpty")); return; }
        begin(captured.tickets, forceMove ? "move" : captured.action, captured.owned ? "clipboard" : "external");
      });
      return;
    }
    const clipboard = useFileManagementStore.getState().clipboard;
    if (clipboard) begin(clipboard.tickets, forceMove ? "move" : clipboard.action, "clipboard");
  }
  async function undoLastOperation() {
    if (useOperationQueueStore.getState().activeOperationKind || useFileManagementStore.getState().transferActive) return;
    await run(async () => {
      const queue = useOperationQueueStore.getState();
      const latestBatch = await operationApi.getLatestOperationBatch();
      if (!latestBatch) {
        setNotice(t("fmUndoUnavailable"));
        return;
      }
      const eligibility = operationBatchUndoEligibility(latestBatch);
      if (eligibility.reason === "incomplete") {
        setNotice(t("fmUndoIncompleteBatch")
          .replace("{actual}", latestBatch.actual_count.toLocaleString())
          .replace("{expected}", latestBatch.expected_count.toLocaleString()));
        return;
      }
      if (!eligibility.executable) {
        setNotice(t("fmUndoBatchBlocked")
          .replace("{count}", eligibility.blockedCount.toLocaleString())
          .replace("{failed}", eligibility.failedCount.toLocaleString()));
        return;
      }
      const intent = await queue.prepareOperationRestoreIntent(eligibility.eligible.map((log) => log.id));
      if (!intent) throw Error("restore_no_executable_selected");
      const outcome = await queue.confirmOperationRestore(intent.sessionId);
      if (outcome.status !== "executed") {
        throw Error(outcome.status === "rejected" ? outcome.message : "history_restore_eligibility_changed");
      }
      const restoreSummary = useOperationQueueStore.getState().lastRestoreSummary;
      setNotice(t("fmUndoBatchResult")
        .replace("{restored}", String(restoreSummary?.restored ?? 0))
        .replace("{failed}", String((restoreSummary?.failed ?? 0) + (restoreSummary?.missing ?? 0) + (restoreSummary?.canceled ?? 0) + eligibility.failedCount))
        .replace("{unundoable}", String(eligibility.blockedCount)));
    });
  }
  const actionsRef = useRef({ collect, paste, moveSelection, renameSelection, createDirectory, trashSelection, undoLastOperation, showZipCreateDialog, showZipExtractDialog });
  actionsRef.current = { collect, paste, moveSelection, renameSelection, createDirectory, trashSelection, undoLastOperation, showZipCreateDialog, showZipExtractDialog };
  useEffect(() => {
    const handle = (event: KeyboardEvent) => {
      const store = useFileManagementStore.getState();
      if (!focused || (pane && store.activePaneId !== pane.id) || event.defaultPrevented || event.isComposing || event.keyCode === 229) return;
      // List/grid key handlers run first. Elsewhere in Files, bare F5 must
      // never fall through to WebView2's full-page reload, even in a dialog.
      const refreshFolder = platform === "win32" && event.key === "F5"
        && !event.ctrlKey && !event.metaKey && !event.altKey && !event.shiftKey;
      if (refreshFolder) event.preventDefault();
      const movePaste = isMovePaste(event, platform);
      if (event.repeat || document.querySelector('[aria-modal="true"]') || (event.altKey && !movePaste) || isFileLibraryShortcutExcludedTarget(event.target) || busyRef.current || store.transferActive) return;
      if (refreshFolder) {
        if (!store.transferOpen) void currentSurface()?.refresh().catch((cause) => {
          if (mounted.current) setError(`${t("fmRefreshFailed")} ${readableError(cause)}`);
        });
        return;
      }
      for (const action of ["copy", "cut", "paste", "rename", "basket"] as const) {
        if (!matchesFileShortcut(event, `${action}Shortcut`, settings, platform)) continue;
        const destination = currentSurface();
        if (!destination || action !== "paste" && destination.count === 0) return;
        if (action === "paste" && !isTauri() && !useFileManagementStore.getState().clipboard?.tickets.length) return;
        event.preventDefault();
        if (action === "paste") actionsRef.current.paste(false);
        else if (action === "rename") actionsRef.current.renameSelection();
        else actionsRef.current.collect(action);
        return;
      }
      const key = movePaste ? "v" : event.key.toLowerCase();
      if ((event.ctrlKey || event.metaKey) && !event.shiftKey && key === "z") { event.preventDefault(); void actionsRef.current.undoLastOperation(); return; }
      if (!event.ctrlKey && !event.metaKey && key === "f2") { event.preventDefault(); actionsRef.current.renameSelection(); return; }
      const trashKey = event.metaKey ? platform === "darwin" && key === "backspace" : key === "delete";
      if (trashKey && !event.shiftKey && !event.ctrlKey) {
        event.preventDefault();
        actionsRef.current.trashSelection();
        return;
      }
      if ((event.ctrlKey || event.metaKey) && event.shiftKey && key === "n") { event.preventDefault(); actionsRef.current.createDirectory(); return; }
      if (!(event.ctrlKey || event.metaKey) || event.shiftKey || !["c", "x", "v"].includes(key)) return;
      const destination = currentSurface();
      if (key !== "v" && (!destination || destination.count === 0)) return;
      if (key === "v" && !destination) return;
      if (key === "v" && !isTauri() && !useFileManagementStore.getState().clipboard?.tickets.length) return;
      event.preventDefault(); if (key === "v") actionsRef.current.paste(movePaste); else actionsRef.current.collect(key === "x" ? "cut" : "copy");
    };
    window.addEventListener("keydown", handle); return () => window.removeEventListener("keydown", handle);
  }, [focused, pane?.id, settings, platform, t]);
  useEffect(() => {
    const action = state.pendingAction; if (!action || !focused) return;
    useFileManagementStore.setState({ pendingAction: null });
    if (typeof action === "object") { startRename(action); return; }
    if (action === "paste") paste(); else if (action === "move") moveSelection(); else if (action === "rename") renameSelection(); else if (action === "trash" || action === "system_trash") trashSelection(action); else if (action === "create_directory") createDirectory(); else if (action === "create_file") createEmptyFile(); else if (action === "copy_other" || action === "move_other") transferToTarget(action === "move_other" ? "move" : "copy"); else if (action === "zip_create") showZipCreateDialog(); else if (action === "zip_extract") showZipExtractDialog(); else collect(action);
  }, [state.pendingAction, focused]);
  function transferToTarget(action: TransferAction) {
    if (useFileManagementStore.getState().transferActive) { setError(t("fmTransferBusy")); return; }
    if (!pane?.targetPaneId) return;
    const destinationSurface = useFileManagementStore.getState().surfaces[pane.targetPaneId]?.read();
    const source = currentSurface();
    if (!destinationSurface?.browse || !destinationSurface.routingHint || !source) { setError(t("wbUnsupportedDrop")); return; }
    const targetPaneId = pane.targetPaneId; const destination = destinationSurface.routingHint;
    const sourceContextKey = transferSourceContextKey(source);
    const destinationContextKey = transferDestinationContextKey(destinationSurface);
    void run(async () => {
      const tickets = await capturedSelection();
      const currentTarget = useFileManagementStore.getState().surfaces[targetPaneId]?.read();
      if (useFileManagementStore.getState().transferActive || useFileManagementStore.getState().transferOpen || useFileManagementStore.getState().activePaneId !== pane.id || currentSurface()?.visible === false || !sourceContextKey || transferSourceContextKey(currentSurface()) !== sourceContextKey || transferDestinationContextKey(currentTarget) !== destinationContextKey) { await releaseUnused(tickets.map((ticket) => ticket.id)); throw Error(t("wbSelectionChanged")); }
      pane.activateTarget();
      useFileManagementStore.setState({ pendingTransfer: { paneId: targetPaneId, sourcePaneId: pane.id, sourceContextKey, destinationContextKey: destinationContextKey ?? undefined, tickets, action, destination } });
    });
  }
  useEffect(() => {
    // Claim the live handoff once. An effect replay can still hold a rendered
    // snapshot after the first invocation has cleared it and started the preview.
    const pending = useFileManagementStore.getState().pendingTransfer;
    if (!pane || !focused || !pending || pending.paneId !== pane.id) return;
    useFileManagementStore.setState({ pendingTransfer: null });
    const target = useFileManagementStore.getState().surfaces[pending.paneId]?.read();
    const savedPlaceStillExists = pending.destinationSavedPlace
      ? places.some((place) => place.id === pending.destinationSavedPlace?.id && place.routingHint === pending.destinationSavedPlace?.routingHint && place.favorite && !place.unavailable)
      : true;
    const destinationStillCurrent = pending.destinationSavedPlace
      ? pending.destinationContextKey === JSON.stringify({ savedPlace: pending.destinationSavedPlace })
      : transferDestinationContextKey(target, pending.destinationEntry, pending.destinationBrowse) === pending.destinationContextKey;
    if (useFileManagementStore.getState().transferActive || useFileManagementStore.getState().transferOpen || !savedPlaceStillExists || !destinationStillCurrent) {
      void releaseUnused(pending.tickets.map((ticket) => ticket.id)); setError(t("wbSelectionChanged")); return;
    }
    begin(pending.tickets, pending.action, pending.external ? "external" : "selection", {
      sourcePaneId: pending.sourcePaneId, sourceContextKey: pending.sourceContextKey,
      destinationPaneId: pending.paneId, destinationContextKey: pending.destinationContextKey,
      destinationBrowse: pending.destinationSavedPlace ? null : pending.destinationBrowse,
      destinationDirectory: pending.destination, destinationEntry: pending.destinationEntry, newName: pending.newName,
    });
  }, [state.pendingTransfer, focused, pane?.id, places]);
  async function go(path: string) {
    await run(async () => {
      if (platform !== "win32" && platform !== "darwin") throw Error("workspace_platform_not_supported");
      previewController.close("escape");
      const admitted = await controller.openBrowse({ platform: platform === "win32" ? "windows" : "macos", routingHint: path, displayHint: path });
      if (!admitted) throw Error("browse_admission_superseded"); closePanel();
    });
  }
  const pageControls = (count: number, page: number, change: (page: number) => void) => <PageControls count={count} page={page} change={change} previous={t("fmPrevious")} next={t("fmNext")}/>;
  const selected = surface?.count === null ? t("fmAllResults") : String(surface?.count ?? 0);
  const disabled = busy || state.transferActive || !surface || surface.count === 0;
  const directorySelectionLimit = Boolean(surface?.directorySelection && (surface.count ?? 0) > TRANSFER_BATCH_SIZE);
  const selectionActionDisabled = disabled;
  const boundedSelectionActionDisabled = disabled || directorySelectionLimit;
  const zipSelectionEligible = Boolean(surface?.count && surface.count > 0 && !directorySelectionLimit);
  const pasteDisabled = busy || state.transferActive || !surface || (!isTauri() && !state.clipboard?.tickets.length);
  const conflictRows = plan?.rows.filter((row) => conflictTicketIds.includes(row.ticketId)) ?? [];
  const nameConflict = (transfer?.action === "rename" && !transfer.newNames) || transfer?.action === "create_directory" || transfer?.action === "create_file";
  const conflictsResolved = conflictTicketIds.length > 0 && conflictTicketIds.every((id) => skip.includes(id) || keepBoth.includes(id) || overwrite.includes(id));
  const panelTitle = t(state.basketOpen ? "fmBasket" : panel === "places" ? "fmPlaces" : panel === "results" ? "fmResultsSummary" : panel === "tasks" ? "fmTasks" : "fmMore");
  const resultDestination = parentPath(state.results.find((log) => log.status === "success" && log.path_after)?.path_after ?? "");
  const resultsSummary = `${t("fmResults")} · ${state.results.filter((log) => log.status === "success").length}/${state.results.length}`;
  const taskAttentionCount = operationTaskBatches.reduce((count, batch) => count + batch.pending + batch.failed, 0)
    + operationTaskBatches.filter((batch) => batch.logs.some((log) => log.status === "manual_review")).length;
  const rawLiveTaskProgress = state.activeTransferTask?.phase === "execute" && activeOperationKind === "execute" ? operationProgress : null;
  // Only the outer operation index spans pages. The backend counts files
  // and bytes separately within the current operation.
  const liveTaskProgress = rawLiveTaskProgress && state.activeTransferTask?.totalItems != null && rawLiveTaskProgress.total > 0
    ? {
      ...rawLiveTaskProgress,
      processed: state.activeTransferTask.progressOffset + rawLiveTaskProgress.processed,
      total: state.activeTransferTask.totalItems
    }
    : rawLiveTaskProgress;
  const currentTransferLabel = displayPathWithoutNamespace(liveTaskProgress?.currentPath ?? "");
  const liveArchiveProgress = !state.activeTransferTask && activeOperationKind === "execute"
    && (operationProgress?.phase === "preparing" || operationProgress?.phase === "compressing" || operationProgress?.phase === "extracting")
    ? operationProgress
    : null;
  const [transferRate, setTransferRate] = useState<number | null>(null);
  const rateSample = useRef<{ batchId: string; at: number; bytes: number; rate: number | null } | null>(null);
  useEffect(() => {
    const progress = liveTaskProgress;
    if (!progress || progress.phase !== "copying" || progress.processedBytes === undefined || progress.totalBytes === undefined || progress.totalBytes <= progress.processedBytes) {
      rateSample.current = null;
      setTransferRate(null);
      return;
    }
    const at = performance.now();
    const previous = rateSample.current;
    if (previous?.batchId === progress.batchId && progress.processedBytes < previous.bytes) {
      rateSample.current = { batchId: progress.batchId, at, bytes: progress.processedBytes, rate: null };
      setTransferRate(null);
    } else if (previous?.batchId === progress.batchId && at - previous.at >= 350) {
      const instantRate = (progress.processedBytes - previous.bytes) / ((at - previous.at) / 1000);
      const rate = instantRate > 0 ? previous.rate === null ? instantRate : previous.rate * 0.65 + instantRate * 0.35 : null;
      rateSample.current = { batchId: progress.batchId, at, bytes: progress.processedBytes, rate };
      setTransferRate(rate);
    } else if (previous?.batchId !== progress.batchId) {
      rateSample.current = { batchId: progress.batchId, at, bytes: progress.processedBytes, rate: null };
      setTransferRate(null);
    }
    const stallTimeout = window.setTimeout(() => {
      rateSample.current = null;
      setTransferRate(null);
    }, 1500);
    return () => window.clearTimeout(stallTimeout);
  }, [liveTaskProgress?.batchId, liveTaskProgress?.phase, liveTaskProgress?.processedItems, liveTaskProgress?.processedBytes, liveTaskProgress?.totalBytes, liveTaskProgress?.totalItems]);
  const taskOperationStatus = (log: OperationLog, live: boolean) => log.status === "success" ? t("fmTaskCompleted")
    : log.status === "skipped" ? t("fmTaskSkipped")
      : log.status === "manual_review" || log.status === "pending" && !live ? t("fmTaskNeedsReview")
        : log.status === "pending" ? t("fmTaskActive") : t("fmTaskFailed");
  const taskPhaseLabel = (phase?: string) => {
    const keys: Record<string, string> = {
      prepared: "fmTaskPhasePrepared", source_claimed: "fmTaskPhaseSourceClaimed", copying: "fmTaskPhaseCopying",
      cloning: "fmTaskPhaseCloning",
      compressing: "fmTaskPhaseCompressing", extracting: "fmTaskPhaseExtracting",
      target_committed: "fmTaskPhaseTargetCommitted", source_cleanup_pending: "fmTaskPhaseCleanupPending",
      preparing: "fmTaskPhasePreparing", verify_source: "fmTaskPhaseVerifying",
      verify_staging: "fmTaskPhaseVerifying", verify_target: "fmTaskPhaseVerifying",
      publishing: "fmTaskPhasePublishing", source_retirement: "fmTaskPhaseSourceRetirement",
      manual_review: "fmTaskNeedsReview", rolled_back: "fmTaskPhaseRolledBack", completed: "fmTaskCompleted"
    };
    const key = (keys[phase ?? ""] ?? "fmTaskPhaseUnknown") as Parameters<typeof t>[0];
    return t(key);
  };
  const taskProgressDetails = (progress: typeof liveTaskProgress, archive = false) => {
    if (!progress) return "";
    const parts: string[] = [];
    // Archive progress uses processed/total for bytes, not selected items.
    if (!archive && progress.total > 0) {
      parts.push(`${progress.processed}/${progress.total} ${t("fmTaskItems")}`);
    }
    if (progress.processedItems !== undefined) {
      parts.push(progress.totalItems === undefined
        ? progress.processedItems + " " + t("fmTaskFiles")
        : progress.processedItems + "/" + progress.totalItems + " " + t("fmTaskFiles"));
    }
    if (progress.processedBytes !== undefined) {
      parts.push(progress.totalBytes === undefined
        ? formatBytes(progress.processedBytes) + " " + t("fmTaskBytesTransferred")
        : formatBytes(progress.processedBytes) + " / " + formatBytes(progress.totalBytes));
      if (progress.phase === "copying" && progress.totalBytes !== undefined && progress.processedBytes < progress.totalBytes) {
        if (transferRate !== null && transferRate > 0) {
          parts.push(`${t("fmTaskSpeed")}: ${formatBytes(transferRate)}/s`);
          parts.push(`${t("fmTaskEta")}: ${formatTransferEta((progress.totalBytes - progress.processedBytes) / transferRate)}`);
        } else {
          parts.push(`${t("fmTaskEta")}: ${t("fmTaskEtaComputing")}`);
        }
      }
    } else {
      parts.push(t("fmTaskBytesUnknown"));
    }
    return parts.join(" · ");
  };
  const taskProgressBar = (progress: typeof liveTaskProgress) => {
    const label = progress?.phase ? taskPhaseLabel(progress.phase) : t("fmExecuting");
    const meter = (done: number, total: number) => {
      const value = Math.max(0, Math.min(done, total));
      return <div className="fm-progress-meter">
        <progress aria-label={label} max={total} value={value}/>
        <span aria-hidden="true">{Math.floor(value / total * 100)}%</span>
      </div>;
    };
    if (progress?.processedBytes !== undefined && progress.totalBytes !== undefined && progress.totalBytes > 0) {
      return meter(progress.processedBytes, progress.totalBytes);
    }
    if (progress?.processedItems !== undefined && progress.totalItems !== undefined && progress.totalItems > 0) {
      return meter(progress.processedItems, progress.totalItems);
    }
    if (progress && !progress.phase && progress.total > 0) return meter(progress.processed, progress.total);
    return <progress aria-label={label}/>;
  };
  const archiveDetails = liveArchiveProgress && <>
      <div className="fm-task-heading"><strong>{taskPhaseLabel(liveArchiveProgress.phase)}</strong><button className={buttonGhost} disabled={operationCanceling} onClick={() => void useOperationQueueStore.getState().cancelOperations()}>{operationCanceling ? t("fmCancelPending") : t("fmCancelRunning")}</button></div>
      {taskProgressBar(liveArchiveProgress)}
      <span className="fm-path" title={displayPathWithoutNamespace(liveArchiveProgress.currentPath ?? "")}>{displayPathWithoutNamespace(liveArchiveProgress.currentPath ?? "")}</span>
      <p className="fm-muted">{taskProgressDetails(liveArchiveProgress, true)}</p>
    </>;

  const resolution = (id: string, value: string) => {
    setSkip((current) => value === "skip" ? [...new Set([...current, id])] : current.filter((item) => item !== id));
    setKeepBoth((current) => value === "both" ? [...new Set([...current, id])] : current.filter((item) => item !== id));
    setOverwrite((current) => value === "overwrite" ? [...new Set([...current, id])] : current.filter((item) => item !== id));
  };
  function applyConflictResolution(value: "skip" | "both" | "overwrite") {
    if (value === "skip") {
      setSkip((current) => [...new Set([...current.filter((id) => !conflictTicketIds.includes(id)), ...conflictTicketIds])]);
      setKeepBoth((current) => current.filter((id) => !conflictTicketIds.includes(id)));
      setOverwrite((current) => current.filter((id) => !conflictTicketIds.includes(id)));
    } else if (value === "both") {
      setKeepBoth((current) => [...new Set([...current.filter((id) => !conflictTicketIds.includes(id)), ...conflictTicketIds])]);
      setSkip((current) => current.filter((id) => !conflictTicketIds.includes(id)));
      setOverwrite((current) => current.filter((id) => !conflictTicketIds.includes(id)));
    } else {
      setOverwrite((current) => [...new Set([...current.filter((id) => !conflictTicketIds.includes(id)), ...conflictTicketIds])]);
      setSkip((current) => current.filter((id) => !conflictTicketIds.includes(id)));
      setKeepBoth((current) => current.filter((id) => !conflictTicketIds.includes(id)));
    }
  }
  function retryNameConflict() {
    if (!transfer || !["rename", "create_directory", "create_file"].includes(transfer.action)) return;
    const name = newName.trim();
    if (!name) return;
    const retry = { ...transfer, newName: name };
    setTransfer(retry);
    setPlan(null);
    setConflictTicketIds([]);
    void startTransfer(retry, [], [], []);
  }
  const placeGroup = (favorite: boolean) => <section className="fm-place-group">
    <h3>{t(favorite ? "fmFavorites" : "fmRecent")}</h3>
    <ul className="fm-places">{places.filter((place) => place.favorite === favorite).map((place) => <li key={place.id}>
      <button className={cn(buttonGhost, "fm-place-link")} disabled={busy || place.unavailable} data-file-drop-target-kind={place.favorite && !place.unavailable ? "saved-place" : undefined} data-file-drop-place-id={place.favorite && !place.unavailable ? place.id : undefined} data-file-drop-path={place.favorite && !place.unavailable ? place.routingHint : undefined} data-file-drop-label={place.favorite && !place.unavailable ? place.name : undefined} onClick={() => void go(place.routingHint)}>
        {favorite ? <Star size={14}/> : <FolderOpen size={14}/>}<span><strong>{place.name}</strong><small title={displayPathWithoutNamespace(place.routingHint)}>{place.unavailable ? t("fmUnavailable") : displayPathWithoutNamespace(place.routingHint)}</small></span>
      </button>
      <button className={buttonGhost} disabled={busy} aria-label={`${t(place.favorite ? "fmUnfavorite" : "fmRemove")} ${place.name}`} onClick={() => void run(async () => setPlaces(await api.fileLibraryPlaces({ removeId: place.id })))}><X size={14}/></button>
    </li>)}</ul>
    {!places.some((place) => place.favorite === favorite) && <p className="fm-muted">{t("fmEmptyPlaces")}</p>}
  </section>;
  const selectedOrganizeFileEntries = selectedBrowseEntries.filter((entry) => entry.entryKind === "file");
  const canOrganizeSelectedBrowseFiles = Boolean(
    surface?.browse
      && !surface.directorySelection
      && selectedOrganizeFileEntries.length === surface.count
      && selectedOrganizeFileEntries.length > 0
      && selectedOrganizeFileEntries.length === selectedBrowseEntries.length
      && selectedOrganizeFileEntries.length <= 100
  );
  // A filter or unsupported selection must never fall back to the whole folder.
  const browseSource = surface?.browseSource;
  const selectionRequired = Boolean(surface?.browse && (
    surface.count || surface.directorySelection || browseSource?.queryText.trim() ||
    (browseSource && browseSource.queryEntryKind !== "all") || browseSource?.enumerationState === "loading" ||
    browseSource?.enumerationState === "failed"
  ));
  const needsFileSelection = selectionRequired && !canOrganizeSelectedBrowseFiles;
  const activeBrowseFolderPath = surface?.browse ? surface.routingHint?.trim() ?? "" : "";
  function openOrganizeFromWorkspace(bindSelection: boolean) {
    if (bindSelection && needsFileSelection) return;
    closePanel(false);
    if (activeBrowseFolderPath) {
      requestOrganizeScopeHandoff(activeBrowseFolderPath);
    }
    if (bindSelection && canOrganizeSelectedBrowseFiles && surface?.browse) {
      const folderTitle = activeBrowseFolderPath.replace(/\\/g, "/").split("/").filter(Boolean).at(-1) || undefined;
      void useOrganizationPlanStore.getState().createPlan(
        {
          kind: "one_off",
          version: 1,
          sessionId: surface.browse.sessionId,
          pathRef: surface.browse.pathRef,
          entries: selectedOrganizeFileEntries.map((entry) => entry.entryRef)
        },
        selectedOrganizeFileEntries.length,
        folderTitle
      );
    }
    setView("organize");
  }
  function openCleanupFromWorkspace() {
    closePanel(false);
    if (activeBrowseFolderPath) {
      requestCleanupScopeHandoff(activeBrowseFolderPath);
    }
    setView("cleanup");
  }
  const compactDock = docked && (platform === "win32" || platform === "darwin");
  const [tabCtaSlot, setTabCtaSlot] = useState<HTMLElement | null>(null);
  const [moreSlot, setMoreSlot] = useState<HTMLElement | null>(null);
  useLayoutEffect(() => {
    if (!docked) {
      setTabCtaSlot(null);
      setMoreSlot(null);
      return;
    }
    const syncSlots = () => {
      setTabCtaSlot(document.querySelector<HTMLElement>("[data-wb-tab-cta]"));
      setMoreSlot(document.querySelector<HTMLElement>('[data-wb-more-slot="active"]'));
    };
    syncSlots();
    const raf = window.requestAnimationFrame(syncSlots);
    // Browse mode can replace the command-bar host while the active pane and
    // platform stay the same. Rebind a portal if its former More slot detached.
    const observer = new MutationObserver(syncSlots);
    observer.observe(document.documentElement, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ["data-wb-tab-cta", "data-wb-more-slot"]
    });
    return () => {
      window.cancelAnimationFrame(raf);
      observer.disconnect();
    };
  }, [docked, focused, pane?.wideMultiPane, platform]);

  useEffect(() => {
    if (!isBrowserMockEnabled() || useOperationQueueStore.getState().operationLogs.length > 0) return;
    void useOperationQueueStore.getState().refreshOperationLogs().catch(() => undefined);
  }, []);

  useEffect(() => {
    if (!focused) return;
    const handleSpotlightBatchRename = () => {
      try { window.sessionStorage.removeItem(BATCH_RENAME_REQUEST_EVENT); } catch { /* ignore */ }
      if (selectedBrowseEntries.length < 2 && surface?.browseSource && surface.browseSource.currentPageCount >= 2) {
        surface.browseSource.selectCurrentPage();
        window.setTimeout(() => batchRenameSelection(), 60);
      } else {
        batchRenameSelection();
      }
    };
    if (window.sessionStorage?.getItem(BATCH_RENAME_REQUEST_EVENT) === "1") {
      handleSpotlightBatchRename();
    }
    window.addEventListener(BATCH_RENAME_REQUEST_EVENT, handleSpotlightBatchRename);
    return () => window.removeEventListener(BATCH_RENAME_REQUEST_EVENT, handleSpotlightBatchRename);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focused, selectedBrowseEntries.length]);

  const taskBadgeCount = state.transferReview.length + state.backgroundCount + state.queuedTickets.length + (taskAttentionCount > 0 ? taskAttentionCount : operationTaskBatches.length);
  const quickActions = compactDock && surface?.browse && (
    <div className="fm-quick-actions" role="group" aria-label={t("fmActions")}>
      {(["copy", "cut", "paste", "rename"] as const).map(action => {
        const label = t(({ copy: "fmCopy", cut: "fmCut", paste: "fmPaste", rename: "fmRename" } as const)[action]);
        const Icon = { copy: Copy, cut: Scissors, paste: ClipboardPaste, rename: Pencil }[action];
        const unavailable = action === "paste" ? pasteDisabled
          : action === "rename" ? boundedSelectionActionDisabled || surface.count !== 1 : disabled;
        return <button key={action} type="button" className={buttonGhost}
          disabled={unavailable} aria-label={label}
          aria-keyshortcuts={fileLibraryMenuAriaKeyShortcuts(action, platform)}
          title={`${label} · ${fileLibraryMenuShortcut(action, platform)}`}
          onClick={() => {
            if (action === "rename") renameSelection();
            else if (action === "paste") paste();
            else collect(action);
          }}>
          <Icon size={15} aria-hidden="true" />
        </button>;
      })}
    </div>
  );
  const organizeCtaButton = (
    <button type="button" className="fm-organize-cta" data-fm-primary-organize disabled={needsFileSelection} title={needsFileSelection ? t("fmOrganizePickHint") : undefined} onClick={() => openOrganizeFromWorkspace(true)}>
      {(!compactDock || platform === "darwin") && <Sparkles size={13} aria-hidden="true" />}
      <span>{needsFileSelection ? t("fmOrganizePickFiles") : canOrganizeSelectedBrowseFiles ? t("fmOrganizeSelected").replace("{count}", String(selectedOrganizeFileEntries.length)) : t("fmOrganizeCurrentFolder")}</span>
    </button>
  );
  const moreTriggerButton = (
    <button className={cn(buttonGhost, "fm-more-trigger")} aria-label={t("fmMore")} title={t("fmMore")} aria-expanded={panel === "more"} aria-controls={panelId} onClick={(event) => panel === "more" ? closePanel() : openPanel("more", event.currentTarget)}>
      <MoreHorizontal size={16}/>
      {!compactDock && t("fmMore")}
      {!compactDock && state.basketTotal > 0 && <CountBadge className="fm-count" value={state.basketTotal} />}
    </button>
  );
  const basicActions = <>
      <button className={buttonGhost} disabled={busy || state.transferActive || !surface?.browse || !surface.routingHint} title={t("fmShortcutNewFolder")} aria-label={t("fmNewFolder")} data-fm-primary-action onClick={createDirectory}><FolderPlus size={14}/><span className="fm-action-label">{t("fmNewFolder")}</span></button>
      <button className={buttonGhost} disabled={busy || state.transferActive || !surface?.browse || !surface.routingHint} aria-label={t("fmNewFile")} data-fm-primary-action data-fm-group-end onClick={createEmptyFile}><FilePlus2 size={14}/><span className="fm-action-label">{t("fmNewFile")}</span></button>
      <button className={buttonGhost} disabled={disabled} aria-label={t("fmCopy")} title={directorySelectionLimit ? t("fmDirectorySelectionBatchInfo") : t("fmCopy")} data-fm-primary-action onClick={() => collect("copy")}><Copy size={14}/><span className="fm-action-label">{t("fmCopy")}</span></button>
      <button className={buttonGhost} disabled={disabled} aria-label={t("fmCut")} title={directorySelectionLimit ? t("fmDirectorySelectionBatchInfo") : t("fmCut")} data-fm-primary-action onClick={() => collect("cut")}><Scissors size={14}/><span className="fm-action-label">{t("fmCut")}</span></button>
      <button className={buttonGhost} disabled={pasteDisabled} aria-label={`${t("fmPaste")}${state.clipboard?.tickets.length ? ` (${state.clipboard.tickets.length})` : ""}`} title={t("fmPaste")} data-fm-primary-action data-fm-group-end onClick={() => paste()}><ClipboardPaste size={14}/><span className="fm-action-label">{t("fmPaste")}</span>{state.clipboard?.tickets.length ? ` (${state.clipboard.tickets.length})` : ""}</button>
  </>;
  // Keep feedback outside the docked toolbar's flex layout.
  const feedback = focused && (error || notice) ? (
    <div className="fm-notice" role={error ? "alert" : "status"} aria-atomic="true">
      <span>{error || notice}</span>
      <button type="button" className={buttonGhost} aria-label={t("fmDismiss")} onClick={dismissNotice}><X size={14}/></button>
    </div>
  ) : null;
  const feedbackHost = feedback && docked ? tabCtaSlot?.closest(".wb-workbench") : null;
  return <section className="fm-workflow" aria-label={t("fmActions")} data-file-management data-compact-dock={compactDock || undefined}>
    <div className="fm-toolbar fm-primary-toolbar">
      <span className="fm-selection" data-has-selection={!disabled} aria-live="polite">{t("fmSelection")} <strong>{selected}</strong></span>
      {directorySelectionLimit ? <span className="fm-muted" role="status">{t("fmDirectorySelectionBatchInfo")}</span> : null}
      {!compactDock ? basicActions : null}
      <button className={cn(buttonGhost, "fm-basket-trigger")} aria-label={t("fmBasket")} aria-expanded={state.basketOpen} onClick={(event) => state.basketOpen ? closePanel() : openPanel("basket", event.currentTarget)}><Grid2X2 size={13.5}/><span>{t(compactDock ? "fmWorkspaceBasket" : "fmBasket")}</span>{(compactDock || state.basketTotal > 0) && <CountBadge className="fm-count fm-soft-badge" value={state.basketTotal} />}</button>
      <button ref={tasksTriggerRef} className={cn(buttonGhost, "fm-result-trigger fm-tasks-trigger")} aria-label={t("fmTasks")} aria-expanded={panel === "tasks"} onClick={(event) => panel === "tasks" ? closePanel() : openPanel("tasks", event.currentTarget)}><Clock3 size={13.5}/><span>{t("fmTasks")}</span>{(compactDock || taskBadgeCount > 0) && <CountBadge className="fm-count fm-soft-badge" value={taskBadgeCount} />}</button>
      {compactDock && moreSlot && focused ? createPortal(moreTriggerButton, moreSlot) : moreTriggerButton}
      {!!state.results.length && <button className={cn(buttonGhost, "fm-result-trigger fm-op-results-trigger")} aria-expanded={panel === "results"} onClick={(event) => panel === "results" ? closePanel() : openPanel("results", event.currentTarget)}>{state.results.some((log) => log.status !== "success") ? <AlertTriangle size={14}/> : <Check size={14}/>}<span>{resultsSummary}</span></button>}
      {docked && tabCtaSlot && focused ? createPortal(<>{quickActions}{organizeCtaButton}</>, tabCtaSlot) : organizeCtaButton}
    </div>
    {feedbackHost ? createPortal(feedback, feedbackHost) : feedback}
      {focused && !panelOpen && state.activeTransferTask && state.transferRunning && <aside className="fm-task-progress" role="status" aria-live="polite">
      <div className="fm-task-heading"><strong>{liveTaskProgress?.phase ? taskPhaseLabel(liveTaskProgress.phase) : state.activeTransferTask.phase === "preview" ? t("fmPreparing") : liveTaskProgress ? `${liveTaskProgress.processed}/${liveTaskProgress.total} · ${t("fmTaskItems")}` : state.activeTransferTask.phase === "canceling" ? t("fmCancelPending") : t("fmExecuting")}</strong><button className={buttonGhost} disabled={state.activeTransferTask.cancelRequested} onClick={cancelRunningTransfer}>{state.activeTransferTask.cancelRequested ? t("fmCancelPending") : t("fmCancelRunning")}</button></div>
      {taskProgressBar(liveTaskProgress)}
      <span className="fm-path" title={currentTransferLabel || state.activeTransferTask.sourceSummary}>{currentTransferLabel || `${state.activeTransferTask.sourceSummary} → ${state.activeTransferTask.destinationSummary}`}</span>
      <p className="fm-muted">{taskProgressDetails(liveTaskProgress) || t("fmTaskBytesUnknown")}</p>
      <div className="fm-toolbar"><button className={buttonGhost} onClick={() => openPanel("tasks", tasksTriggerRef.current ?? undefined)}>{t("fmTaskDetails")}</button><button className={buttonGhost} onClick={() => setView("restore")}>{t("fmHistory")}</button></div>
    </aside>}
    {focused && !panelOpen && liveArchiveProgress && <aside className="fm-task-progress" role="status" aria-live="polite">
      {archiveDetails}
      <div className="fm-toolbar"><button className={buttonGhost} onClick={() => openPanel("tasks", tasksTriggerRef.current ?? undefined)}>{t("fmTaskDetails")}</button><button className={buttonGhost} onClick={() => setView("restore")}>{t("fmHistory")}</button></div>
    </aside>}
    {panelMounted && <div ref={panelRef} id={panelId} data-fm-panel data-panel-kind={panel} data-closing={panelClosing ? "true" : undefined} aria-hidden={panelClosing ? true : undefined} inert={panelClosing ? true : undefined} className="fm-panel" role="region" aria-label={panelTitle}>
      <div className="fm-panel-heading"><h2>{panelTitle}{state.basketOpen ? ` (${state.basketTotal})` : ""}</h2><button className={buttonGhost} aria-label={t("fmDismiss")} onClick={() => dismissPanel()}><X size={16}/></button></div>
      <div className="fm-panel-body">
      {panel === "more" && <div className="fm-more-actions">
      {compactDock && <>{basicActions}<hr /></>}
      <button className={buttonGhost} disabled={selectionActionDisabled} title={directorySelectionLimit ? t("fmDirectorySelectionBatchRequired") : undefined} onClick={moveSelection}><FolderInput size={14}/>{t("fmMove")}</button>
      <button className={buttonGhost} disabled={boundedSelectionActionDisabled} title={directorySelectionLimit ? t("fmDirectorySelectionBatchInfo") : undefined} onClick={duplicateSelection}><Copy size={14}/>{t("fmDuplicate")}</button>
      <button className={buttonGhost} disabled={boundedSelectionActionDisabled || surface?.count !== 1} title={t("fmShortcutRename")} onClick={renameSelection}><Pencil size={14}/>{t("fmRename")}</button>
      {ranges.length > 1 && surface && !surface.directorySelection && <select
        aria-label={language === "zh" ? "选择本次重命名范围" : "Choose rename batch"}
        title={language === "zh" ? "仅审核并执行所选批次，后续批次需重新选择" : "Only this batch is reviewed and executed. Reselect after each operation."}
        disabled={busy || state.transferActive} value={ranges.indexOf(range)}
        onChange={event => setRenameRange({ signature: surface.signature, index: Number(event.target.value) })}>
        {ranges.map(({ start, end }, index) => <option key={start} value={index}>{start + 1}–{end} / {selectedBrowseEntries.length}</option>)}
      </select>}
      {selectedBrowseEntries.length > 1 ? <button className={buttonGhost} disabled={busy || state.transferActive || !canBatchRenameBrowse} title={!canBatchRenameBrowse ? t("libraryBatchRenameSelectionUnavailable") : undefined} onClick={batchRenameSelection}><ListOrdered size={14}/>{t("libraryBatchRename")} · {range ? range.end - range.start : selectedBrowseEntries.length}</button> : null}
      <button className={buttonGhost} disabled={!zipSelectionEligible || busy || state.transferActive} title={directorySelectionLimit ? t("fmDirectorySelectionBatchInfo") : undefined} onClick={showZipCreateDialog}><Package size={14}/>{t("fmCompressSelection")}</button>
      {selectedZip ? <button className={buttonGhost} disabled={busy || state.transferActive} onClick={showZipExtractDialog}><FolderOpen size={14}/>{t("fmExtractZip")}</button> : null}
      <button className={buttonGhost} disabled={selectionActionDisabled} title={directorySelectionLimit ? t("fmDirectorySelectionBatchRequired") : t("fmShortcutTrash")} onClick={() => trashSelection()}><Trash2 size={14}/>{t(settings.deleteDestination === "system_trash" ? "fmSystemDelete" : "fmSafeDelete")}</button>
            <div className="fm-drop-mode relative"><span>{t("fmExternalDropAction")}</span><select aria-label={t("fmExternalDropAction")} tabIndex={-1} aria-hidden="true" className="pointer-events-none absolute h-px w-px overflow-hidden opacity-0" value={state.externalDropAction} disabled={state.transferActive} onChange={(event) => useFileManagementStore.setState({ externalDropAction: event.target.value as TransferAction })}><option value="copy">{t("fmCopy")}</option><option value="move">{t("fmMove")}</option></select><div className="zc-seg" role="group" aria-label={t("fmExternalDropAction")}>{(["copy", "move"] as const).map((act) => <button key={act} type="button" disabled={state.transferActive} aria-pressed={state.externalDropAction === act} onClick={() => useFileManagementStore.setState({ externalDropAction: act })}>{t(act === "copy" ? "fmCopy" : "fmMove")}</button>)}</div></div>
        <hr/>
        <button className={buttonGhost} disabled={selectionActionDisabled} onClick={() => collect("basket")}><PackagePlus size={16}/>{t("fmAddBasket")}</button>
        <button className={buttonGhost} onClick={() => openPanel("basket")}><Package size={16}/>{t("fmBasket")} ({state.basketTotal})<ChevronRight size={14}/></button>
        <button className={buttonGhost} onClick={() => openPanel("places")}><Star size={16}/>{t("fmPlaces")}<ChevronRight size={14}/></button>
        <hr/>
        {/* ADR-0016: the two AI jobs are discoverable from the current folder. */}
        <span className="fm-muted" data-fm-ai-jobs="true">{t("fmAiJobs")}</span>
        <button className={buttonGhost} data-fm-open-organize onClick={() => openOrganizeFromWorkspace(false)}><Sparkles size={16}/>{t("fmOrganizeHere")}</button>
        <button className={buttonGhost} data-fm-open-cleanup onClick={openCleanupFromWorkspace}><Brush size={16}/>{t("fmCleanupHere")}</button>
        <hr/>
        {surface?.browseSource ? <button className={buttonGhost} disabled={busy || surface.browseSource.currentPageCount === 0} onClick={() => { surface.browseSource?.selectCurrentPage(); closePanel(); }}>{t("fmSelectPageCount").replace("{count}", surface.browseSource.currentPageCount.toLocaleString())}</button> : null}
        <button className={buttonGhost} disabled={busy || !surface?.selectAll} onClick={() => { surface?.selectAll?.(); closePanel(); }}>{t(surface?.selectionScope === "directory" ? "fmSelectDirectory" : surface?.selectionScope === "loaded" ? "fmSelectLoaded" : "fmSelectAll")}</button>
        {surface?.browseSource ? <button className={buttonGhost} disabled={busy || surface.browseSource.loadedCount === 0} onClick={() => { surface.browseSource?.invertSelection(); closePanel(); }}>{t("fmInvertSelection")}</button> : null}
        <button className={buttonGhost} disabled={disabled} onClick={() => { surface?.clear(); closePanel(); }}>{t("fmClearSelection")}</button>
      </div>}
      {panel === "places" && <>
        <form className="fm-location-form" onSubmit={(event) => { event.preventDefault(); void go(locationInput); }}><label>{t("fmGoFolder")}<input value={locationInput} onChange={(event) => setLocationInput(event.target.value)} placeholder={t("fmPathHint")} /></label><button className={buttonSecondary} disabled={busy || !locationInput.trim()}>{t("fmGo")}</button></form>
        <button className={buttonSecondary} disabled={busy || !surface?.browse} onClick={() => void run(async () => { setPlaces(await api.fileLibraryPlaces({ ...surface!.browse!, favorite: true })); })}><Star size={14}/>{t("fmFavoriteCurrent")}</button>
        {placeGroup(true)}{placeGroup(false)}
      </>}
      {panel === "tasks" && <>
        <p className="fm-muted">{t("fmTaskCenterDescription")}</p>
        {archiveDetails && <section className="fm-task-entry" aria-label={t("fmTaskActive")}>{archiveDetails}</section>}
        {state.activeTransferTask && <section className="fm-task-entry" aria-label={t("fmTaskActive")}>
          <div className="fm-task-heading"><strong>{t(state.activeTransferTask.phase === "awaiting_conflict" ? "fmTaskAwaitingConflict" : state.activeTransferTask.cancelRequested ? "fmCancelPending" : state.activeTransferTask.phase === "execute" ? "fmExecuting" : "fmPreparing")}</strong>
            {state.activeTransferTask.totalItems !== null && <span>{state.activeTransferTask.totalItems} {t("fmTaskItems")}</span>}
          </div>
          <p>{t(taskActionKeys[state.activeTransferTask.action])}</p>
          <p className="fm-path" title={state.activeTransferTask.sourceSummary}>{t("fmSource")}: {state.activeTransferTask.sourceSummary || "—"}</p>
          <p className="fm-path" title={state.activeTransferTask.destinationSummary}>{t("fmDestination")}: {state.activeTransferTask.destinationSummary || "—"}</p>
          {liveTaskProgress && taskProgressBar(liveTaskProgress)}
          {liveTaskProgress && <p>{`${liveTaskProgress.phase ? taskPhaseLabel(liveTaskProgress.phase) : `${liveTaskProgress.processed}/${liveTaskProgress.total}`} · ${currentTransferLabel}`}</p>}
          <p className="fm-muted">{taskProgressDetails(liveTaskProgress) || t("fmTaskBytesUnknown")}</p>
          {state.transferOpen && <p role="status">{t("fmTaskAwaitingConflict")}</p>}
          {state.transferRunning && <button className={buttonSecondary} disabled={state.activeTransferTask.cancelRequested} onClick={cancelRunningTransfer}>{state.activeTransferTask.cancelRequested ? t("fmCancelPending") : t("fmCancelRunning")}</button>}
        </section>}
        <ScheduledTransfers foreground={state.activeTransferTask?.executionId} pending={state.backgroundCount}/>
        <TransferQueue selectionCount={surface?.count ?? 0} destination={surface?.browse ? surface.routingHint : undefined}
          busy={busy || state.transferOpen || state.backgroundCount >= 4} capture={capturedSelection} run={run} dispatch={dispatchQueued} />
        {!operationTaskBatches.length && !liveArchiveProgress && !state.activeTransferTask && !state.backgroundCount && !state.transferReview.length && !state.queuedTickets.length && <p className="fm-empty">{t("fmTaskNoHistory")}</p>}
        <ul className="fm-task-list">{operationTaskBatches.map((batch) => {
          const live = activeOperationKind === "execute" && operationProgress?.batchId === batch.id;
          const firstOperation = batch.logs[0];
          const operationLabel = firstOperation && isSystemTrashOperation(firstOperation)
            ? t("fmSystemDelete")
            : firstOperation?.operation_type === "move_to_trash"
              ? t("fmSafeDelete")
              : firstOperation ? operationTypeLabel(firstOperation, t) : t("historyOperationSourceUnknown");
          const status = taskBatchStatus(batch, live);
          const firstName = firstOperation?.name_after || firstOperation?.name_before;
          return <li key={batch.id} className="fm-task-entry" data-task-status={status}>
            <div className="fm-task-heading">
              <strong>{t(status)}</strong>
              <span>{formatCount(t, batch.total, { zero: "historyBatchItemsZero", one: "historyBatchItemsOne", other: "historyBatchItemsOther" })}</span>
            </div>
            <p className="fm-path" title={displayPathWithoutNamespace(firstOperation?.source_path ?? "")}>{operationLabel}{firstName && ` · ${firstName}`}</p>
            <details><summary>{t("fmTaskCompleted")} {batch.success}/{batch.total}{batch.failed > 0 && ` · ${t("fmTaskFailed")} ${batch.failed}`}{batch.skipped > 0 && ` · ${t("fmTaskSkipped")} ${batch.skipped}`}</summary>
              <ul className="fm-task-items">{batch.logs.map((log) => <li key={log.id}>
                <div className="fm-task-heading"><strong>{log.name_after || log.name_before}</strong><span>{taskOperationStatus(log, live)}</span></div>
                <p className="fm-path" title={displayPathWithoutNamespace(log.path_before)}>{t("fmSource")}: {displayPathWithoutNamespace(log.path_before)}</p>
                <p className="fm-path" title={displayPathWithoutNamespace(log.path_after)}>{t("fmDestination")}: {displayPathWithoutNamespace(log.path_after)}</p>
                <p className="fm-muted">{taskPhaseLabel(log.operation_phase)}</p>
                {log.error_message && <p role="alert" className="fm-item-error">{localizedStableError(log.error_message, t)}</p>}
                {copyCheckpoint(log) > 0 && <>
                  <p className="fm-muted">{language === "zh"
                    ? `已持久化 ${Math.floor(copyCheckpoint(log) / 1048576)} MiB。继续前会核验来源、目录和暂存内容。重新开始会保留旧暂存文件。`
                    : `${Math.floor(copyCheckpoint(log) / 1048576)} MiB saved. Resume verifies the source, folder and staged bytes. Restart preserves the old staging file.`}</p>
                  <button className={buttonSecondary} disabled={busy || state.transferActive} onClick={() => void retryFailedOperation(log, false)}>{language === "zh" ? "核验并继续复制" : "Verify and resume copy"}</button>
                  <button className={buttonSecondary} disabled={busy || state.transferActive} onClick={() => void retryFailedOperation(log, true)}>{language === "zh" ? "从头重新复制" : "Restart copy"}</button>
                </>}
                {canRetryOperation(log) && <button className={buttonSecondary} disabled={busy || state.transferActive} onClick={() => void retryFailedOperation(log)}>{t("fmRetrySafe")}</button>}
              </li>)}</ul>
            </details>
          </li>;
        })}</ul>
      </>}
      {state.basketOpen && <>
        <div className="fm-toolbar"><button className={buttonSecondary} disabled={busy || state.transferActive || !state.basketTotal} onClick={() => beginBasketTransfer("copy")}>{t("fmCopyBasket")}</button><button className={buttonSecondary} disabled={busy || state.transferActive || !state.basketTotal} onClick={() => beginBasketTransfer("move")}>{t("fmMoveBasket")}</button><button className={buttonGhost} disabled={busy || state.transferActive || !state.basketTotal} onClick={() => void run(async () => { await api.basketClear(); setBasketPage(0); await refreshBasket(0); })}>{t("fmClearBasket")}</button><button className={buttonGhost} disabled={busy || state.transferActive || !state.basket.some((entry) => entry.status !== "available")} onClick={() => void run(async () => { const invalid = state.basket.filter((entry) => entry.status !== "available"); await api.basketRemove({ entryIds: invalid.map((entry) => entry.id) }); await refreshBasket(basketPage); })}>{t("fmRemoveUnavailable")}</button></div>
        <p className="fm-muted">{t("fmBasketPersistent")}</p>
        {state.basketTotal === 2 && <BasketComparison entries={state.basket} disabled={busy || state.transferActive} t={t} />}
        {!state.basketTotal && <p className="fm-empty">{t("fmEmptyBasket")}</p>}
        <ul className="fm-basket">{state.basket.map((entry) => <li key={entry.id}><File size={16}/><div className="min-w-0"><strong>{entry.name}</strong><p className="fm-path" title={displayPathWithoutNamespace(entry.path)}>{displayPathWithoutNamespace(entry.path)}</p><BasketMetadata entry={entry}/><p className="fm-item-status">{entry.status === "available" ? t("fmBasketStatusAvailable") : entry.status === "changed" ? t("fmBasketStatusChanged") : entry.status === "offline" ? t("fmBasketStatusOffline") : t("fmBasketStatusUnavailable")}</p></div><button className={buttonGhost} disabled={busy || state.transferActive} aria-label={`${t("fmRemove")} ${entry.name}`} onClick={() => void run(async () => { await api.basketRemove({ entryIds: [entry.id] }); await refreshBasket(basketPage); })}><X size={14}/></button></li>)}</ul>
        {pageControls(state.basketTotal, basketPage, setBasketPage)}
      </>}
      {panel === "results" && <>
        {state.activeTransferTask && state.transferRunning && <div className="fm-progress fm-task-details" role="status"><strong>{liveTaskProgress?.phase ? taskPhaseLabel(liveTaskProgress.phase) : state.activeTransferTask.phase === "preview" ? t("fmPreparing") : t("fmExecuting")}</strong>{taskProgressBar(liveTaskProgress)}<span>{liveTaskProgress ? `${liveTaskProgress.phase ? taskPhaseLabel(liveTaskProgress.phase) : `${liveTaskProgress.processed}/${liveTaskProgress.total}`} · ${currentTransferLabel}` : state.activeTransferTask.sourceSummary}</span><button className={buttonGhost} onClick={() => setView("restore")}>{t("fmHistory")}</button></div>}
        <p className="fm-muted">{resultsSummary}</p>
        <ul className="fm-results">{state.results.slice(resultPage * PAGE_SIZE, (resultPage + 1) * PAGE_SIZE).map((log) => <li key={log.id}><strong>{log.name_after || log.name_before}</strong><span className="fm-item-status">{taskOperationStatus(log, false)}</span><p className="fm-path" title={displayPathWithoutNamespace(log.path_after || log.path_before)}>{displayPathWithoutNamespace(log.path_after || log.path_before)}</p>{log.error_message && <p role="alert" className="fm-item-error">{localizedStableError(log.error_message, t)}</p>}</li>)}</ul>
        {pageControls(state.results.length, resultPage, setResultPage)}
        <div className="fm-toolbar"><button className={buttonSecondary} onClick={() => setView("restore")}>{t("fmHistory")}</button><button className={buttonGhost} disabled={!resultDestination} onClick={() => void go(resultDestination)}>{t("fmOpenDestination")}</button><button className={buttonGhost} onClick={() => { useFileManagementStore.setState({ results: [] }); closePanel(); }}>{t("fmDismiss")}</button></div>
        <p className="fm-muted">{t("fmRestoreHelp")}</p>
      </>}
      </div>
      {panel === "tasks" && <div className="fm-toolbar fm-task-actions"><button className={buttonSecondary} onClick={() => setView("restore")}>{t("fmHistory")}</button><button className={buttonGhost} onClick={() => void useOperationQueueStore.getState().refreshOperationLogs().catch((value) => setError(describeError(value)))}>{t("browseRefresh")}</button></div>}
    </div>}
    {zipCreateOpen && <ModalPortal restoreFocus={() => panelTriggerRef.current} onEscape={() => setZipCreateOpen(false)}><div data-confirm-backdrop="true" className="fixed inset-0 grid place-items-center bg-[var(--zc-overlay)] p-4"><section data-confirm-card="true" className="fm-dialog" role="dialog" aria-modal="true" aria-labelledby={pane ? `fm-zip-create-title-${pane.id}` : "fm-zip-create-title"}>
      <header className="fm-dialog-header"><h2 id={pane ? `fm-zip-create-title-${pane.id}` : "fm-zip-create-title"}>{t("fmChooseZipOutput")}</h2></header>
      <form className="grid gap-3" onSubmit={(event) => void submitZipCreate(event)}>
        <label className="grid gap-1 text-sm">{t("fmZipOutputFolder")}<span className="fm-path" title={displayPathWithoutNamespace(zipOutputDirectory)}>{displayPathWithoutNamespace(zipOutputDirectory) || t("fmChooseZipOutputFolder")}</span><button type="button" className={buttonSecondary} onClick={() => void chooseZipOutputDirectory()}>{t("fmChooseZipOutputFolder")}</button></label>
        <label className="grid gap-1 text-sm">{t("fmZipFilename")}<input value={zipOutputName} onChange={(event) => { setZipOutputName(event.target.value); setZipOutputError(""); }} /></label>
        {zipOutputError && <p role="alert" className="fm-item-error">{zipOutputError}</p>}
        <div className="fm-dialog-actions"><button type="button" className={buttonGhost} onClick={() => setZipCreateOpen(false)}>{t("fmCancel")}</button><button type="submit" className={buttonPrimary} disabled={!zipOutputDirectory.trim() || !zipOutputName.trim()}>{t("fmCreateZip")}</button></div>
      </form>
    </section></div></ModalPortal>}
    {zipExtractOpen && <ModalPortal restoreFocus={() => panelTriggerRef.current} onEscape={() => setZipExtractOpen(false)}><div data-confirm-backdrop="true" className="fixed inset-0 grid place-items-center bg-[var(--zc-overlay)] p-4"><section data-confirm-card="true" className="fm-dialog" role="dialog" aria-modal="true" aria-labelledby={pane ? `fm-zip-extract-title-${pane.id}` : "fm-zip-extract-title"}>
      <header className="fm-dialog-header"><h2 id={pane ? `fm-zip-extract-title-${pane.id}` : "fm-zip-extract-title"}>{t("fmExtractZip")}</h2></header>
      <form className="grid gap-3" onSubmit={(event) => void submitZipExtract(event)}>
        <label className="grid gap-1 text-sm">{t("fmExtractDestination")}<select value={zipExtractTarget} onChange={(event) => setZipExtractTarget(event.target.value as ZipExtractTarget)}><option value="here">{t("fmExtractHere")}</option><option value="same_name_folder">{t("fmExtractSameNameFolder")}</option><option value="chosen_directory">{t("fmExtractChooseFolder")}</option></select></label>
        <label className="grid gap-1 text-sm">{t("fmZipConflicts")}<select value={zipConflictPolicy} onChange={(event) => setZipConflictPolicy(event.target.value as "skip" | "keep_both")}><option value="skip">{t("fmZipSkipConflicts")}</option><option value="keep_both">{t("fmZipKeepBoth")}</option></select></label>
        <div className="fm-dialog-actions"><button type="button" className={buttonGhost} onClick={() => setZipExtractOpen(false)}>{t("fmCancel")}</button><button type="submit" className={buttonPrimary}>{t("fmExtractZip")}</button></div>
      </form>
    </section></div></ModalPortal>}
    {nameIntent && <ModalPortal initialFocusRef={nameInputRef} restoreFocus={() => restoreRef.current?.isConnected ? restoreRef.current : panelTriggerRef.current} onEscape={cancelNameEntry}><div data-confirm-backdrop="true" data-fm-dialog="name" className="fixed inset-0 grid place-items-center bg-[var(--zc-overlay)] p-4"><section data-confirm-card="true" className="fm-dialog" role="dialog" aria-modal="true" aria-labelledby={pane ? `fm-name-title-${pane.id}` : "fm-name-title"}>
      <header className="fm-dialog-header"><h2 id={pane ? `fm-name-title-${pane.id}` : "fm-name-title"}>{t(nameIntent.action === "rename" ? "fmRename" : nameIntent.action === "create_file" ? "fmNewFile" : "fmNewFolder")}</h2></header>
      <form onSubmit={(event) => { event.preventDefault(); submitNameEntry(); }}>
        <div className="fm-dialog-body"><label className="fm-destination">{t(nameIntent.action === "rename" ? "fmNewName" : nameIntent.action === "create_file" ? "fmFileName" : "fmFolderName")}<input ref={nameInputRef} value={newName} onChange={(event) => setNewName(event.target.value)} /></label></div>
        <footer className="fm-dialog-footer"><button type="button" className={buttonSecondary} onClick={cancelNameEntry}>{t("fmCancel")}</button><button type="submit" className={buttonPrimary} disabled={!canSubmitName}>{t(nameIntent.action === "rename" ? "fmRename" : nameIntent.action === "create_file" ? "fmNewFile" : "fmNewFolder")}</button></footer>
      </form>
    </section></div></ModalPortal>}
    {focused && transfer && state.transferOpen && plan && <ModalPortal initialFocusRef={nameConflict ? nameInputRef : undefined} restoreFocus={() => restoreRef.current?.isConnected ? restoreRef.current : panelTriggerRef.current} onEscape={closeTransfer}><div data-confirm-backdrop="true" data-fm-dialog="conflict" className="fixed inset-0 grid place-items-center bg-[var(--zc-overlay)] p-4"><section data-confirm-card="true" className="fm-dialog fm-conflict-dialog" role="dialog" aria-modal="true" aria-labelledby={pane ? `fm-conflict-title-${pane.id}` : "fm-conflict-title"} aria-busy={state.transferRunning}>
      <header className="fm-dialog-header">
        <div className="fm-dialog-title"><AlertTriangle size={21}/><div>
          <h2 id={pane ? `fm-conflict-title-${pane.id}` : "fm-conflict-title"}>{t(nameConflict ? "fmConflict" : "fmConflictsTitle")}</h2>
          <p className="fm-muted">{conflictTicketIds.length} · {t("fmConflictsPaused")}</p>
        </div></div>
        {!nameConflict && <p className="fm-muted">{t("fmNoOverwrite")}</p>}
        {!nameConflict && <div className="fm-toolbar fm-conflict-all">
          <span>{t("fmApplyToAll")}</span>
          <button className={buttonSecondary} disabled={state.transferRunning} onClick={() => applyConflictResolution("skip")}>{t("fmSkip")}</button>
          {transfer.action !== "rename" ? <button className={buttonSecondary} disabled={state.transferRunning} onClick={() => applyConflictResolution("both")}>{t("fmKeepBothShort")}</button> : null}
          {["copy", "move", "duplicate"].includes(transfer.action) ? <button className={buttonSecondary} disabled={state.transferRunning} onClick={() => applyConflictResolution("overwrite")}>{t("fmOverwrite")}</button> : null}
        </div>}
      </header>
      <div className="fm-dialog-body">
        {nameConflict ? <label className="fm-destination">{t(transfer.action === "rename" ? "fmNewName" : transfer.action === "create_file" ? "fmFileName" : "fmFolderName")}<input ref={nameInputRef} value={newName} onChange={(event) => setNewName(event.target.value)} /></label> : <ul className="fm-preview fm-conflicts">{conflictRows.map((row) => {
          const ticket = transfer.tickets.find((item) => item.id === row.ticketId);
          if (!ticket) return null;
          const value = skip.includes(ticket.id) ? "skip" : keepBoth.includes(ticket.id) ? "both" : overwrite.includes(ticket.id) ? "overwrite" : "";
          return <li key={ticket.id}>
            <div className="fm-preview-file"><File size={17}/><div><strong>{ticket.relativePath || ticket.name}</strong><p className="fm-path" title={displayPathWithoutNamespace(ticket.path)}>{displayPathWithoutNamespace(ticket.path)}</p><p className="fm-item-error">{t("fmConflict")}</p></div></div>
            <select aria-label={`${ticket.name} · ${t("fmResolution")}`} disabled={state.transferRunning} value={value} onChange={(event) => resolution(ticket.id, event.target.value)}>
              <option value="">{t("fmChooseResolution")}</option>
              <option value="skip">{t("fmSkip")}</option>
              {transfer.action !== "rename" ? <option value="both">{t("fmKeepBothShort")}</option> : null}
              {["copy", "move", "duplicate"].includes(transfer.action) ? <option value="overwrite">{t("fmOverwrite")}</option> : null}
            </select>
          </li>;
        })}</ul>}
      </div>
      <footer className="fm-dialog-footer">
        <p className="fm-muted">{t(nameConflict ? "fmConflictsRepreview" : "fmConflictsRepreview")}</p>
        <div className="fm-toolbar fm-confirm-bar">
          <button className={buttonSecondary} disabled={state.transferRunning} onClick={closeTransfer}>{t("fmCancel")}</button>
          <button className={buttonPrimary} disabled={(nameConflict ? !newName.trim() : !conflictsResolved) || state.transferRunning} onClick={() => nameConflict ? retryNameConflict() : void startTransfer(transfer, skip, keepBoth, overwrite)}>{nameConflict ? t(transfer.action === "rename" ? "fmRename" : transfer.action === "create_file" ? "fmNewFile" : "fmNewFolder") : t("fmApplyChoices")}</button>
        </div>
      </footer>
    </section></div></ModalPortal>}
    {focused && batchRenameOpen && batchRenameTickets.length > 1 && batchRenameSourceKey ? <BatchRenameDialog
      key={`browse-batch-rename-${batchRenameTickets.map((ticket) => ticket.id).join("|")}`}
      files={batchRenameTickets}
      t={t}
      onClose={closeBatchRename}
      restoreFocus={() => restoreRef.current?.isConnected ? restoreRef.current : panelTriggerRef.current}
      previewMatches={(preview, _fileId, newName) => Boolean(preview
        && preview.operation_type === "rename"
        && preview.status === "pending"
        && preview.new_name === newName
        && preview.is_executable !== false
        && !preview.blocking_reason)}
      getPreviews={async (rows) => {
        const names: Record<string, string> = {};
        const ticketIds = rows.map((row) => {
          const ticket = batchRenameTickets.find((item) => item.id === row.fileId);
          if (!ticket) throw Error("transfer_reference_expired");
          names[ticket.id] = row.name;
          return ticket.id;
        });
        const first = batchRenameTickets.find((ticket) => ticket.id === ticketIds[0]);
        if (!first) throw Error("transfer_reference_expired");
        const result = await api.previewTransfer({
          ticketIds,
          action: "rename",
          destinationDirectory: parentPath(first.path),
          newNames: names,
        });
        const previews: Record<string, OperationPreview> = {};
        const errors: Record<string, string> = {};
        for (const ticketId of ticketIds) {
          const row = result.rows.find((item) => item.ticketId === ticketId);
          if (row?.preview) previews[ticketId] = row.preview;
          else errors[ticketId] = row?.error ?? "transfer_preview_incomplete";
        }
        return { previews, errors };
      }}
      getPreview={async (fileId, newName) => {
        const ticket = batchRenameTickets.find((item) => item.id === fileId);
        if (!ticket) throw Error("transfer_reference_expired");
        const result = await api.previewTransfer({
          ticketIds: [ticket.id],
          action: "rename",
          destinationDirectory: parentPath(ticket.path),
          newName,
        });
        const row = result.rows.find((item) => item.ticketId === ticket.id);
        if (row?.error) throw Error(row.error);
        if (!row?.preview) throw Error("transfer_preview_incomplete");
        return row.preview;
      }}
      onContinue={(rows) => void confirmBatchRename(rows.map(({ fileId, name }) => ({ fileId, name })))}
    /> : null}
  </section>;
}
