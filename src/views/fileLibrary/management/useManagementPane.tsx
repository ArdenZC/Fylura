import type { PanePlaces } from "../workbench/PathBar";
import { isTauri } from "@tauri-apps/api/core";
import { usePane } from "../workbench/PaneContext";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { fileManagementApi as api, type TransferTicket, type SavedPlace } from "../../../api/fileManagementApi";
import { useChromeContext, useI18nContext, useNavigationContext, useSettingsContext } from "../../../contexts/AppContexts";
import { useOperationQueueStore } from "../../../store/useOperationQueueStore";
import { groupOperationLogs } from "../../history/historyModel";
import { buttonGhost } from "../../../utils/tw";
import { localizedStableError, readableError } from "../../../utils/viewHelpers";
import { playOverlayEnter, playOverlayExit, prefersReducedMotion } from "../../../utils/motion";
import { useFileLibraryExperience } from "../FileLibraryExperienceProvider";
import { usePreviewExperience } from "../preview/PreviewExperienceProvider";
import { TRANSFER_BATCH_SIZE, transferSourceContextKey, useFileManagementStore } from "./fileManagementStore";
import { releaseTransferTickets } from "./transferTicketOwnership";
import { useShallow } from "zustand/react/shallow";

export const PAGE_SIZE = 40;
export function parentPath(path: string) {
  const trimmed = path.replace(/[\\/]+$/, "");
  if (/^[a-z]:$/i.test(trimmed)) return `${trimmed}\\`;
  const separator = Math.max(trimmed.lastIndexOf("/"), trimmed.lastIndexOf("\\"));
  if (separator < 0) return "";
  if (separator === 0) return trimmed.slice(0, 1);
  if (separator === 2 && /^[a-z]:$/i.test(trimmed.slice(0, separator))) return trimmed.slice(0, 3);
  return trimmed.slice(0, separator);
}
function PageControls({ count, page, change, previous, next }: { count: number; page: number; change: (page: number) => void; previous: string; next: string }) {
  if (count <= PAGE_SIZE) return null;
  return <div className="fm-toolbar"><button className={buttonGhost} disabled={page <= 0} onClick={() => change(page - 1)}>{previous}</button><span className="text-xs">{page * PAGE_SIZE + 1}–{Math.min((page + 1) * PAGE_SIZE, count)} / {count}</span><button className={buttonGhost} disabled={(page + 1) * PAGE_SIZE >= count} onClick={() => change(page + 1)}>{next}</button></div>;
}

// The basket is window-wide. Only the latest requested page may publish.
let basketRequest = 0;

export function useManagementPane(panePlaces?: PanePlaces | null) {
  const { t, language } = useI18nContext(); const { platform } = useChromeContext(); const { setView } = useNavigationContext();
  const { settings } = useSettingsContext();
  const { controller } = useFileLibraryExperience(); const { controller: previewController } = usePreviewExperience();
  const pane = usePane();
  const state = useFileManagementStore(useShallow((store) => ({
    source: pane ? store.surfaces[pane.id] : store.surface,
    pendingAction: store.pendingAction, pendingTransfer: store.pendingTransfer,
    clipboard: store.clipboard, externalDropAction: store.externalDropAction,
    basket: store.basket, basketOpen: store.basketOpen, basketTotal: store.basketTotal,
    results: store.results, backgroundCount: store.backgroundCount,
    queuedTickets: store.queuedTickets, transferReview: store.transferReview,
    transferRunning: store.transferRunning, transferActive: store.transferActive,
    transferOpen: store.transferOpen, activeTransferTask: store.activeTransferTask,
  })));
  const currentSurface = () => pane ? useFileManagementStore.getState().surfaces[pane.id]?.read() : useFileManagementStore.getState().surface?.();
  const surface = typeof state.source === "function" ? state.source() : state.source?.read();
  const focused = !pane || pane.focused && pane.visible;
  const mounted = useRef(true);
  const busyRef = useRef(false);
  const panelId = pane ? `fm-auxiliary-panel-${pane.id}` : "fm-auxiliary-panel";
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);
  useEffect(() => { if (!focused) closePanel(false); }, [focused]);
  const [basketPage, setBasketPage] = useState(0); const [resultPage, setResultPage] = useState(0);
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

  function closePanel(restore = true) {
    cancelPanelClose();
    useFileManagementStore.setState({ basketOpen: false });
    setPanel(null);
    if (restore) panelTriggerRef.current?.focus();
  }


  function dismissPanel(restore = true) {
    if (!panelOpen && !panelClosing) return;
    if (prefersReducedMotion() || panelCloseTimerRef.current !== null) {
      if (panelCloseTimerRef.current === null) closePanel(restore);
      return;
    }
    if (restore) panelTriggerRef.current?.focus({ preventScroll: true });
    setPanelClosing(true);
    panelCloseTimerRef.current = window.setTimeout(() => {
      panelCloseTimerRef.current = null;
      closePanel(false);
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
  const [newName, setNewName] = useState("");
  const nameInputRef = useRef<HTMLInputElement | null>(null);
  const operationLogs = useOperationQueueStore((store) => store.operationLogs);
  const operationProgress = useOperationQueueStore((store) => store.operationProgress);
  const activeOperationKind = useOperationQueueStore((store) => store.activeOperationKind);
  const operationCanceling = useOperationQueueStore((store) => store.isOperationCanceling);
  const operationTaskBatches = useMemo(() => groupOperationLogs(operationLogs).slice(0, 12), [operationLogs]);
  const selectedBrowseEntries = surface?.browseSource?.selectedEntries ?? surface?.browseSource?.entries.filter((entry) =>
    surface.browseSource?.selectedIds.has(entry.entryRef.entryId)
  ) ?? [];
  const selectedZip = selectedBrowseEntries.length === 1
    && selectedBrowseEntries[0].entryKind === "file"
    && /\.zip$/i.test(selectedBrowseEntries[0].displayName);
  const restoreRef = useRef<HTMLElement | null>(null);
  const refreshBasket = useCallback(async (page = basketPage) => {
    const generation = ++basketRequest;
    const loaded = await api.basketPage({ offset: page * PAGE_SIZE, limit: PAGE_SIZE });
    if (generation !== basketRequest || !mounted.current) return;
    if (page && page * PAGE_SIZE >= loaded.total) { setBasketPage(Math.max(0, Math.ceil(loaded.total / PAGE_SIZE) - 1)); return; }
    useFileManagementStore.setState({ basket: loaded.entries, basketTotal: loaded.total });
  }, [basketPage]);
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
    if (!focused) return;
    void refreshBasket().catch((value) => { if (mounted.current) setError(describeError(value)); });
  }, [focused, refreshBasket, describeError]);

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
  const releaseUnused = releaseTransferTickets;
  const pageControls = (count: number, page: number, change: (page: number) => void) => <PageControls count={count} page={page} change={change} previous={t("fmPrevious")} next={t("fmNext")}/>;
  const selected = surface?.count === null ? t("fmAllResults") : String(surface?.count ?? 0);
  const disabled = busy || state.transferActive || !surface || surface.count === 0;
  const directorySelectionLimit = Boolean(surface?.directorySelection && (surface.count ?? 0) > TRANSFER_BATCH_SIZE);
  const boundedSelectionActionDisabled = disabled || directorySelectionLimit;
  const zipSelectionEligible = Boolean(surface?.count && surface.count > 0 && !directorySelectionLimit);
  const pasteDisabled = busy || state.transferActive || !surface || (!isTauri() && !state.clipboard?.tickets.length);
  return {
    t, language, platform, setView, settings, controller, previewController, pane, state,
    currentSurface, surface, focused, panelId, basketPage, setBasketPage, resultPage, setResultPage,
    busy, error, setError, notice, setNotice, places, setPlaces, currentPath, locationInput,
    setLocationInput, panel, setPanel, panelClosing, panelRef, panelTriggerRef, tasksTriggerRef,
    panelOpen, panelMounted, closePanel, dismissPanel, openPanel, newName, setNewName, nameInputRef,
    operationProgress, activeOperationKind, operationCanceling, operationTaskBatches,
    selectedBrowseEntries, selectedZip, restoreRef, mounted, busyRef, refreshBasket, describeError,
    run, capturedSelection, releaseUnused, pageControls, selected, disabled,
    directorySelectionLimit, boundedSelectionActionDisabled,
    zipSelectionEligible, pasteDisabled,
  };
}

export type ManagementPane = ReturnType<typeof useManagementPane>;
