import { useEffect, useRef } from "react";
import { File, AlertTriangle } from "lucide-react";
import { fileManagementApi as api, type PersistentBasketEntry, type TransferAction, type TransferPreview, type TransferTicket } from "../../../api/fileManagementApi";
import type { OperationLog } from "../../../types/domain";
import { useOperationQueueStore } from "../../../store/useOperationQueueStore";
import { libraryPathFromJournal } from "../../../store/operationQueue/renameSelectionRefresh";
import { groupOperationLogs } from "../../history/historyModel";
import { buttonPrimary, buttonSecondary } from "../../../utils/tw";
import { observeTransfer } from "./operationTiming";
import { displayPathWithoutNamespace, localizedStableError, readableError } from "../../../utils/viewHelpers";
import { ModalPortal } from "../../../components/modal/ModalPortal";
import { playExitGhost } from "../../../utils/motion";
import { TRANSFER_BATCH_SIZE, transferDestinationContextKey, transferSourceContextKey, useFileManagementStore, type ManagementSurface, type ManagementTransferIntent } from "./fileManagementStore";
import { orchestrateTransfer } from "./transferOrchestrator";
import { parentPath, type ManagementPane } from "./useManagementPane";
import { taskBatchStatus, copyCheckpoint, canRetryOperation } from "./useTaskProgress";

type TransferOrigin = "selection" | "clipboard" | "basket" | "external";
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
  destinationPaneId?: string;
  destinationContextKey?: string;
  destinationDirectory: string;
  destinationBrowse: TransferIntent["destinationBrowse"] | null;
  activePane: ReturnType<typeof useFileManagementStore.getState>["activePaneId"];
  membershipRevision: string;
  members: string[];
  action: "copy" | "move";
  total: number;
  nextOffset: number;
  processed: number;
  succeeded: number;
  failed: number;
  skipped: number;
  logs: OperationLog[];
}
type TransferIntent = ManagementTransferIntent;

export function useTransferReview(ctx: ManagementPane) {
  const {
    t, previewController, pane, state, currentSurface, surface, focused, basketPage, setResultPage,
    setError, setNotice, currentPath, setPanel, panelTriggerRef, closePanel, newName,
    setNewName, nameInputRef, activeOperationKind, operationCanceling,
    restoreRef, mounted, refreshBasket, describeError, run, releaseUnused,
  } = ctx;
  const basketTransferEntries = useRef<PersistentBasketEntry[]>([]);
  const directoryBulkTransfer = useRef<DirectoryBulkTransfer | null>(null);
  const basketBulkTransfer = useRef<BasketBulkTransfer | null>(null);
  const cancelRequested = useRef(false); const executionSent = useRef(false);
  const task = state.activeTransferTask;
  const transfer = task?.intent;
  const plan = task?.preview;
  const { conflictTicketIds = [], skip = [], keepBoth = [], overwrite = [] } = task ?? {};
  useEffect(() => {
    const task = useFileManagementStore.getState().activeTransferTask;
    if (!focused || !task?.cancelRequested || task.phase !== "canceling" || activeOperationKind !== "execute" || operationCanceling) return;
    useFileManagementStore.setState((current) => ({
      activeTransferTask: current.activeTransferTask?.id === task.id
        ? { ...current.activeTransferTask, phase: "execute", cancelRequested: false }
        : current.activeTransferTask
    }));
  }, [focused, activeOperationKind, operationCanceling, state.activeTransferTask]);
  function beginBasketTransfer(action: "copy" | "move") {
    void run(async () => {
      if (useFileManagementStore.getState().transferActive) throw Error("transfer_busy");
      const total = useFileManagementStore.getState().basketTotal;
      if (!total) return;
      const target = currentSurface();
      const destination = {
        activePane: useFileManagementStore.getState().activePaneId,
        destinationDirectory: target?.routingHint ?? currentPath,
        destinationPaneId: pane?.id,
        destinationContextKey: transferDestinationContextKey(target) ?? undefined,
        destinationBrowse: target?.browse ? { sessionId: target.browse.sessionId, pathRef: target.browse.pathRef } : null,
      };
      const snapshot = await validateBasketForBulk(total);
      if (!mounted.current || useFileManagementStore.getState().transferActive || basketBulkTransfer.current) throw Error("transfer_busy");
      cancelRequested.current = false;
      basketBulkTransfer.current = {
        ...destination, ...snapshot, action,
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
  function recordBulkBatch(bulk: DirectoryBulkTransfer | BasketBulkTransfer | null, logs: OperationLog[], attempted: number, skipped = 0, failedWithoutLogs = 0, summary?: { succeeded: number; failed: number; skipped: number }) {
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
  async function finishBulk(source: typeof directoryBulkTransfer | typeof basketBulkTransfer, errorValue?: unknown) {
    const bulk = source.current;
    if (!bulk) return;
    source.current = null;
    const directory = "selectionCount" in bulk;
    const total = directory ? bulk.selectionCount : bulk.total;
    if (!directory) basketTransferEntries.current = [];
    useFileManagementStore.setState({ results: bulk.logs });
    try {
      const affectedSurface = directory && bulk.sourcePaneId
        ? useFileManagementStore.getState().surfaces[bulk.sourcePaneId]?.read()
        : currentSurface();
      const directories = directory ? [bulk.sourceDirectory, bulk.destinationDirectory]
        : [affectedSurface?.routingHint ?? currentPath];
      affectedSurface?.clear();
      if (pane) await pane.afterMutation(directories.filter(Boolean));
      else await affectedSurface?.refresh();
      if (!directory) await refreshBasket(basketPage);
      await useOperationQueueStore.getState().refreshOperationLogs();
    } catch (value) {
      errorValue ??= value;
    }
    const unprocessed = Math.max(0, total - bulk.processed);
    const failed = bulk.failed + unprocessed;
    setNotice(t(errorValue || failed ? "fmBulkTransferPartial" : "fmBulkTransferFinished")
      .replace("{processed}", String(bulk.processed))
      .replace("{total}", String(total))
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
        await finishBulk(directoryBulkTransfer, new Error("transfer_cancelled"));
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
      await finishBulk(directoryBulkTransfer);
    } catch (value) {
      await finishBulk(directoryBulkTransfer, value);
    }
  }
  function memberKey(entry: PersistentBasketEntry) {
    return JSON.stringify([entry.id, entry.path, entry.isDirectory, entry.revision, entry.size, entry.modifiedMs]);
  }
  function destinationCurrent(bulk: BasketBulkTransfer) {
    const store = useFileManagementStore.getState();
    const target = bulk.destinationPaneId ? store.surfaces[bulk.destinationPaneId]?.read() : currentSurface();
    return mounted.current && basketBulkTransfer.current === bulk && bulk.activePane === store.activePaneId
      && (transferDestinationContextKey(target) ?? undefined) === bulk.destinationContextKey
      && (target?.routingHint ?? currentPath) === bulk.destinationDirectory;
  }
  async function validateBasketForBulk(total: number) {
    const members: string[] = [];
    const ids = new Set<string>();
    let membershipRevision = "";
    for (let offset = 0; offset < total; offset += 100) {
      const limit = Math.min(100, total - offset);
      const page = await api.basketPage({ offset, limit });
      if (!offset) membershipRevision = page.membershipRevision ?? "";
      if (!membershipRevision || page.total !== total || page.entries.length !== limit) throw Error("basket_changed");
      for (const entry of page.entries) {
        if (entry.status !== "available") throw Error("basket_entry_unavailable");
        if (ids.has(entry.id)) throw Error("basket_changed");
        ids.add(entry.id);
        members.push(memberKey(entry));
      }
    }
    return { members, membershipRevision };
  }
  async function checkBasketRevision(bulk: BasketBulkTransfer) {
    const snapshot = await api.basketPage({ offset: 0, limit: 1 });
    if (snapshot.total !== bulk.total || snapshot.membershipRevision !== bulk.membershipRevision || !destinationCurrent(bulk)) throw Error("basket_changed");
  }
  async function startNextBasketBulkBatch() {
    const bulk = basketBulkTransfer.current;
    if (!bulk) return;
    try {
      if (transferCancelRequested()) {
        await finishBulk(basketBulkTransfer, new Error("transfer_cancelled"));
        return;
      }
      if (bulk.nextOffset >= bulk.total) {
        await finishBulk(basketBulkTransfer);
        return;
      }
      await checkBasketRevision(bulk);
      const offset = bulk.nextOffset;
      const count = Math.min(TRANSFER_BATCH_SIZE, bulk.total - offset);
      const entries: PersistentBasketEntry[] = [];
      for (let pageOffset = offset; pageOffset < offset + count; pageOffset += 100) {
        const page = await api.basketPage({ offset: pageOffset, limit: Math.min(100, offset + count - pageOffset) });
        if (page.total !== bulk.total) throw Error("basket_changed");
        entries.push(...page.entries);
      }
      if (entries.length !== count || entries.some((entry, i) => memberKey(entry) !== bulk.members[offset + i]) || !destinationCurrent(bulk)) throw Error("basket_changed");
      if (entries.some((entry) => entry.status !== "available")) throw Error("basket_entry_unavailable");
      const tickets = await api.basketCapture({ entryIds: entries.map((entry) => entry.id) });
      if (tickets.length !== count || !destinationCurrent(bulk) || transferCancelRequested()
          || tickets.some((ticket, i) => ticket.path !== entries[i]?.path || ticket.isDirectory !== entries[i]?.isDirectory)) {
        await releaseUnused(tickets.map((ticket) => ticket.id));
        throw Error("basket_changed");
      }
      basketTransferEntries.current = entries;
      bulk.nextOffset += count;
      begin(tickets, bulk.action, "basket", {
        destinationDirectory: bulk.destinationDirectory, destinationPaneId: bulk.destinationPaneId,
        destinationBrowse: bulk.destinationBrowse, destinationContextKey: bulk.destinationContextKey,
        batchProgress: { offset: bulk.processed, total: bulk.total }
      });
    } catch (value) {
      await finishBulk(basketBulkTransfer, value);
    }
  }
  function transferContextIsCurrent(intent: TransferIntent) {
    const store = useFileManagementStore.getState();
    const ids = new Set(store.transferTicketIds);
    if (!mounted.current || transferCancelRequested() || !store.transferActive || store.activeTransferId !== intent.id || !intent.tickets.every((ticket) => ids.has(ticket.id))) return false;
    if (intent.origin === "basket" && basketBulkTransfer.current && !destinationCurrent(basketBulkTransfer.current)) return false;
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
    useFileManagementStore.setState((current) => ({ transferRunning: true, transferOpen: false, activeTransferTask: current.activeTransferTask?.id === intent.id ? { ...current.activeTransferTask, intent, phase: "preview", cancelRequested: false, preview: null, conflictTicketIds: [], skip: nextSkip, keepBoth: nextKeepBoth, overwrite: nextOverwrite } : current.activeTransferTask }));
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
    const owner = Symbol("transfer");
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
          if (isBasketBulk() && basketBulkTransfer.current) await checkBasketRevision(basketBulkTransfer.current);
          useFileManagementStore.setState((current) => ({ activeTransferTask: current.activeTransferTask?.id === intent.id ? { ...current.activeTransferTask, phase: "execute" } : current.activeTransferTask }));
        },
        execute: async (acceptedPlan) => {
          executionPreview.current = acceptedPlan;
          if (acceptedPlan.expandsHardLinks) setNotice(t("fmHardLinkCopies"));
          if (useOperationQueueStore.getState().activeOperationKind) throw Error("operation_already_running");
          useOperationQueueStore.setState({ operationOwner: owner, activeOperationKind: "execute", isOperationCanceling: false, operationProgress: null });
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
          recordBulkBatch(directoryBulkTransfer.current, [], intent.tickets.length, skipped, intent.tickets.length - skipped);
          continueDirectoryBulk = true;
        } else if (isBasketBulk()) {
          const skipped = outcome.preview.rows.filter((row) => row.skipped).length;
          recordBulkBatch(basketBulkTransfer.current, [], intent.tickets.length, skipped, intent.tickets.length - skipped);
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
          recordBulkBatch(directoryBulkTransfer.current, [], intent.tickets.length, intent.tickets.length);
          continueDirectoryBulk = true;
        } else if (isBasketBulk()) {
          recordBulkBatch(basketBulkTransfer.current, [], intent.tickets.length, intent.tickets.length);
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
        // Preserve exact spelling even on case-sensitive Windows directories.
        const root = ticket ? libraryPathFromJournal(ticket.path) : "";
        const belongs = (path?: string) => {
          if (!root || !path) return false;
          const candidate = libraryPathFromJournal(path);
          return candidate === root || (ticket?.isDirectory && candidate.startsWith(root.endsWith("/") ? root : root + "/"));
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
        recordBulkBatch(directoryBulkTransfer.current,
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
        recordBulkBatch(basketBulkTransfer.current,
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
            recordBulkBatch(directoryBulkTransfer.current, [], intent.tickets.length, 0, intent.tickets.length);
            continueDirectoryBulk = true;
          } else {
            recordBulkBatch(basketBulkTransfer.current, [], intent.tickets.length, 0, intent.tickets.length);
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
      if (useOperationQueueStore.getState().operationOwner === owner) {
        useOperationQueueStore.setState({ operationOwner: null, activeOperationKind: null, isOperationCanceling: false, operationProgress: null });
      }
      executionSent.current = false;
      const current = useFileManagementStore.getState();
      if (!preserveConflict && current.transferActive && current.activeTransferId === intent.id) {
        clearTransferState(intent);
      }
      if (finishBulkError !== undefined) {
        if (directoryBulkTransfer.current) await finishBulk(directoryBulkTransfer, finishBulkError);
        else if (basketBulkTransfer.current) await finishBulk(basketBulkTransfer, finishBulkError);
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
    if (store.transferActive || store.transferOpen || useOperationQueueStore.getState().activeOperationKind) {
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
    setResultPage(0);
    void startTransfer(intent, [], initialKeepBoth, []);
  }
  function dismissNotice() {
    setError(""); setNotice("");
  }
  function closeTransfer() {
    const active = transfer;
    const store = useFileManagementStore.getState();
    if (store.transferRunning || store.activeTransferId !== active?.id) return;
    cancelRequested.current = true;
    clearTransferState(active);
    if (active) releaseTransient(active);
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
  const conflictRows = plan?.rows.filter((row) => conflictTicketIds.includes(row.ticketId)) ?? [];
  const nameConflict = (transfer?.action === "rename" && !transfer.newNames) || transfer?.action === "create_directory" || transfer?.action === "create_file";
  const conflictsResolved = conflictTicketIds.length > 0 && conflictTicketIds.every((id) => skip.includes(id) || keepBoth.includes(id) || overwrite.includes(id));

  // The active task owns the choices across pane switches. Never apply a
  // delayed interaction from a dismissed conflict to a replacement task.
  function choose(ids: string[], value: string) {
    useFileManagementStore.setState(({ activeTransferTask: current }) => {
      if (!current || current.id !== transfer?.id || current.phase !== "awaiting_conflict") return {};
      const changed = new Set(ids);
      const update = (previous: string[], choice: string) => [
        ...previous.filter((id) => !changed.has(id)), ...(value === choice ? ids : []),
      ];
      return { activeTransferTask: {
        ...current, skip: update(current.skip, "skip"), keepBoth: update(current.keepBoth, "both"),
        overwrite: update(current.overwrite, "overwrite"),
      }};
    });
  }
  function retryNameConflict() {
    if (!transfer || !["rename", "create_directory", "create_file"].includes(transfer.action)) return;
    const name = newName.trim();
    if (!name) return;
    const retry = { ...transfer, newName: name };
    void startTransfer(retry, [], [], []);
  }
  const dialogs = <>
    {focused && transfer && state.transferOpen && plan && <ModalPortal initialFocusRef={nameConflict ? nameInputRef : undefined} restoreFocus={() => restoreRef.current?.isConnected ? restoreRef.current : panelTriggerRef.current} onEscape={closeTransfer}><div data-confirm-backdrop="true" data-fm-dialog="conflict" className="fixed inset-0 grid place-items-center bg-[var(--zc-overlay)] p-4"><section data-confirm-card="true" className="fm-dialog fm-conflict-dialog" role="dialog" aria-modal="true" aria-labelledby={pane ? `fm-conflict-title-${pane.id}` : "fm-conflict-title"} aria-busy={state.transferRunning}>
      <header className="fm-dialog-header">
        <div className="fm-dialog-title"><AlertTriangle size={21}/><div>
          <h2 id={pane ? `fm-conflict-title-${pane.id}` : "fm-conflict-title"}>{t(nameConflict ? "fmConflict" : "fmConflictsTitle")}</h2>
          <p className="fm-muted">{conflictTicketIds.length} · {t("fmConflictsPaused")}</p>
        </div></div>
        {!nameConflict && <p className="fm-muted">{t("fmNoOverwrite")}</p>}
        {!nameConflict && <div className="fm-toolbar fm-conflict-all">
          <span>{t("fmApplyToAll")}</span>
          <button className={buttonSecondary} disabled={state.transferRunning} onClick={() => choose(conflictTicketIds, "skip")}>{t("fmSkip")}</button>
          {transfer.action !== "rename" ? <button className={buttonSecondary} disabled={state.transferRunning} onClick={() => choose(conflictTicketIds, "both")}>{t("fmKeepBothShort")}</button> : null}
          {["copy", "move", "duplicate"].includes(transfer.action) ? <button className={buttonSecondary} disabled={state.transferRunning} onClick={() => choose(conflictTicketIds, "overwrite")}>{t("fmOverwrite")}</button> : null}
        </div>}
      </header>
      <div className="fm-dialog-body">
        {nameConflict ? <label className="fm-destination">{t(transfer.action === "rename" ? "fmNewName" : transfer.action === "create_file" ? "fmFileName" : "fmFolderName")}<input ref={nameInputRef} value={newName} onChange={(event) => setNewName(event.target.value)} /></label> : <ul className="fm-preview fm-conflicts">{conflictRows.map((row) => {
          const ticket = transfer.tickets.find((item) => item.id === row.ticketId);
          if (!ticket) return null;
          const value = skip.includes(ticket.id) ? "skip" : keepBoth.includes(ticket.id) ? "both" : overwrite.includes(ticket.id) ? "overwrite" : "";
          return <li key={ticket.id}>
            <div className="fm-preview-file"><File size={17}/><div><strong>{ticket.relativePath || ticket.name}</strong><p className="fm-path" title={displayPathWithoutNamespace(ticket.path)}>{displayPathWithoutNamespace(ticket.path)}</p><p className="fm-item-error">{t("fmConflict")}</p></div></div>
            <select aria-label={`${ticket.name} · ${t("fmResolution")}`} disabled={state.transferRunning} value={value} onChange={(event) => choose([ticket.id], event.target.value)}>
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
  </>;
  return {
    startDirectoryBulkTransfer, begin, dismissNotice, cancelRunningTransfer, dispatchQueued,
    retryFailedOperation, beginBasketTransfer, dialogs,
  };
}
