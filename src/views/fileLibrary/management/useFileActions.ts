import { isMovePaste, matchesFileShortcut } from "../../../utils/hotkeys";
import { isTauri } from "@tauri-apps/api/core";
import { readSystemClipboardForPaste, writeSystemClipboardForCopy } from "./systemClipboardTransfer";
import { useEffect, useRef } from "react";
import { openFolderDialog } from "../../../utils/openFolderDialog";
import { fileManagementApi as api, type TransferAction } from "../../../api/fileManagementApi";
import { operationApi } from "../../../api/operationApi";
import { useOperationQueueStore } from "../../../store/useOperationQueueStore";
import { operationBatchUndoEligibility } from "../../history/historyModel";
import { readableError } from "../../../utils/viewHelpers";
import { isFileLibraryShortcutExcludedTarget } from "../fileLibraryInteraction";
import { TRANSFER_BATCH_SIZE, transferDestinationContextKey, transferSourceContextKey, useFileManagementStore } from "./fileManagementStore";
import { parentPath, type ManagementPane } from "./useManagementPane";
import type { useTransferReview } from "./useTransferReview";
import type { useNameActions } from "./useNameActions";
import type { useArchiveActions } from "./useArchiveActions";


export function useFileActions(ctx: ManagementPane, transfer: ReturnType<typeof useTransferReview>, names: ReturnType<typeof useNameActions>, archive: ReturnType<typeof useArchiveActions>) {
  const {
    t, platform, settings, controller, previewController, pane, state, currentSurface, focused,
    basketPage, setError, setNotice, places, currentPath, closePanel, mounted,
    busyRef, refreshBasket, describeError, run, capturedSelection, releaseUnused,
  } = ctx;
  const {
    startDirectoryBulkTransfer, begin,
  } = transfer;
  const {
    renameSelection, createDirectory, startRename, createEmptyFile,
  } = names;
  const {
    showZipCreateDialog, showZipExtractDialog,
  } = archive;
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
  return {
    go, paste, collect, moveSelection, duplicateSelection, trashSelection,
  };
}
