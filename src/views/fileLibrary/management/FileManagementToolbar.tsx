import type { PanePlaces } from "../workbench/PathBar";
import { useEffect, useLayoutEffect, useState } from "react";
import { createPortal } from "react-dom";
import { BATCH_RENAME_REQUEST_EVENT } from "../../../components/spotlight/commandRegistry";
import { Brush, Clock3, Copy, Grid2X2, Scissors, ClipboardPaste, FolderInput, PackagePlus, Sparkles, Star, X, FolderOpen, MoreHorizontal, Package, File, FilePlus2, Check, AlertTriangle, ChevronRight, FolderPlus, Pencil, Trash2, ListOrdered } from "lucide-react";
import { fileManagementApi as api, type TransferAction } from "../../../api/fileManagementApi";
import { useOperationQueueStore } from "../../../store/useOperationQueueStore";
import { useOrganizationPlanStore } from "../../../store/useOrganizationPlanStore";
import { requestCleanupScopeHandoff, requestOrganizeScopeHandoff } from "../../../utils/workspaceHandoff";
import { buttonGhost, buttonSecondary, cn } from "../../../utils/tw";
import { BasketComparison, BasketMetadata } from "./BasketComparison";
import { displayPathWithoutNamespace, localizedStableError } from "../../../utils/viewHelpers";
import { isBrowserMockEnabled } from "../../../utils/runtimeMode";
import { CountBadge } from "../../../components/motion/CountBadge";
import { fileLibraryMenuAriaKeyShortcuts, fileLibraryMenuShortcut } from "../library/LibraryContextMenu";
import { useFileManagementStore } from "./fileManagementStore";
import { PAGE_SIZE, parentPath } from "./useManagementPane";
import { useManagementPane } from "./useManagementPane";
import { useTransferReview } from "./useTransferReview";
import { useNameActions } from "./useNameActions";
import { useArchiveActions } from "./useArchiveActions";
import { useTaskProgress } from "./useTaskProgress";
import { useFileActions } from "./useFileActions";
import "./fileManagement.css";

export function FileManagementToolbar({ docked = false, panePlaces }: {
  docked?: boolean;
  panePlaces?: PanePlaces | null;
} = {}) {
  const ctx = useManagementPane(panePlaces);
  const transfer = useTransferReview(ctx);
  const names = useNameActions(ctx, transfer.begin);
  const archive = useArchiveActions(ctx);
  const tasks = useTaskProgress(ctx, transfer);
  const actions = useFileActions(ctx, transfer, names, archive);
  const {
    t, language, platform, setView, settings, pane, state, surface, focused, panelId, basketPage,
    setBasketPage, resultPage, setResultPage, busy, error, setError, notice, places, setPlaces,
    locationInput, setLocationInput, panel, panelClosing, panelRef, tasksTriggerRef, panelOpen,
    panelMounted, closePanel, dismissPanel, openPanel, operationTaskBatches, selectedBrowseEntries,
    selectedZip, refreshBasket, describeError, run, pageControls, selected, disabled,
    directorySelectionLimit, boundedSelectionActionDisabled,
    zipSelectionEligible, pasteDisabled,
  } = ctx;
  const {
    dismissNotice, cancelRunningTransfer, beginBasketTransfer,
  } = transfer;
  const {
    renameSelection, createDirectory, createEmptyFile, batchRenameSelection, ranges, range,
    setRenameRange, canBatchRenameBrowse,
  } = names;
  const {
    showZipCreateDialog, showZipExtractDialog,
  } = archive;
  const {
    taskAttentionCount, liveTaskProgress, taskPhaseLabel, taskProgressBar, currentTransferLabel,
    taskProgressDetails, liveArchiveProgress, archiveDetails, taskOperationStatus,
  } = tasks;
  const {
    go, paste, collect, moveSelection, duplicateSelection, trashSelection,
  } = actions;
  const panelTitle = t(state.basketOpen ? "fmBasket" : panel === "places" ? "fmPlaces" : panel === "results" ? "fmResultsSummary" : panel === "tasks" ? "fmTasks" : "fmMore");
  const resultDestination = parentPath(state.results.find((log) => log.status === "success" && log.path_after)?.path_after ?? "");
  const resultsSummary = `${t("fmResults")} · ${state.results.filter((log) => log.status === "success").length}/${state.results.length}`;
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
      <button className={buttonGhost} disabled={disabled} title={directorySelectionLimit ? t("fmDirectorySelectionBatchRequired") : undefined} onClick={moveSelection}><FolderInput size={14}/>{t("fmMove")}</button>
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
      <button className={buttonGhost} disabled={disabled} title={directorySelectionLimit ? t("fmDirectorySelectionBatchRequired") : t("fmShortcutTrash")} onClick={() => trashSelection()}><Trash2 size={14}/>{t(settings.deleteDestination === "system_trash" ? "fmSystemDelete" : "fmSafeDelete")}</button>
            <div className="fm-drop-mode relative"><span>{t("fmExternalDropAction")}</span><select aria-label={t("fmExternalDropAction")} tabIndex={-1} aria-hidden="true" className="pointer-events-none absolute h-px w-px overflow-hidden opacity-0" value={state.externalDropAction} disabled={state.transferActive} onChange={(event) => useFileManagementStore.setState({ externalDropAction: event.target.value as TransferAction })}><option value="copy">{t("fmCopy")}</option><option value="move">{t("fmMove")}</option></select><div className="zc-seg" role="group" aria-label={t("fmExternalDropAction")}>{(["copy", "move"] as const).map((act) => <button key={act} type="button" disabled={state.transferActive} aria-pressed={state.externalDropAction === act} onClick={() => useFileManagementStore.setState({ externalDropAction: act })}>{t(act === "copy" ? "fmCopy" : "fmMove")}</button>)}</div></div>
        <hr/>
        <button className={buttonGhost} disabled={disabled} onClick={() => collect("basket")}><PackagePlus size={16}/>{t("fmAddBasket")}</button>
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
      {tasks.dialogs}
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
    {archive.dialogs}
    {names.dialogs}
    {transfer.dialogs}
  </section>;
}
