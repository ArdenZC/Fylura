import { useLayoutEffect, useMemo, useState } from "react";
import { fileManagementApi as api, type TransferTicket } from "../../../api/fileManagementApi";
import type { OperationPreview } from "../../../types/domain";
import { buttonPrimary, buttonSecondary } from "../../../utils/tw";
import { ModalPortal } from "../../../components/modal/ModalPortal";
import { playExitGhost } from "../../../utils/motion";
import { transferDestinationContextKey, transferSourceContextKey, useFileManagementStore, type InlineRenameRequest } from "./fileManagementStore";
import { BatchRenameDialog } from "../library/BatchRenameDialog";
import { isBrowseBatchRenameSelectionEligible, renameRanges } from "../library/batchRenameModel";
import { parentPath, type ManagementPane } from "./useManagementPane";
import type { useTransferReview } from "./useTransferReview";

interface NameIntent {
  action: "rename" | "create_directory" | "create_file";
  tickets: TransferTicket[];
  destinationDirectory: string;
  sourcePaneId?: string;
  sourceContextKey?: string;
  destinationPaneId?: string;
  destinationContextKey?: string;
}

export function useNameActions(ctx: ManagementPane, begin: ReturnType<typeof useTransferReview>["begin"]) {
  const {
    t, pane, currentSurface, surface, focused, setError, panelTriggerRef, closePanel, newName,
    setNewName, nameInputRef, selectedBrowseEntries, restoreRef, run, capturedSelection,
    releaseUnused,
  } = ctx;
  const [nameIntent, setNameIntent] = useState<NameIntent | null>(null);
  const [batchRenameOpen, setBatchRenameOpen] = useState(false);
  const [batchRenameTickets, setBatchRenameTickets] = useState<(TransferTicket & { modifiedAt?: number; createdAt?: number })[]>([]);
  const [batchRenameSourceKey, setBatchRenameSourceKey] = useState<string | null>(null);
  const renameTarget = nameIntent?.action === "rename" ? nameIntent.tickets[0] : undefined;
  const canSubmitName = Boolean(newName.trim()) && newName.trim() !== renameTarget?.name;
  useLayoutEffect(() => {
    if (!renameTarget) return;
    const { name, isDirectory } = renameTarget;
    const dot = name.lastIndexOf(".");
    const hasExtension = !isDirectory && dot > 0 && dot < name.length - 1;
    nameInputRef.current?.setSelectionRange(0, hasExtension ? dot : name.length);
  }, [renameTarget]);
  const [renameRange, setRenameRange] = useState<{ signature: string; index: number }>();
  const ranges = renameRanges(selectedBrowseEntries.length);
  const range = ranges[renameRange && renameRange.signature === surface?.signature ? renameRange.index : 0];
  const canBatchRenameBrowse = !!range && isBrowseBatchRenameSelectionEligible(
    selectedBrowseEntries.slice(range.start, range.end).map((entry) => ({ id: entry.entryRef.entryId, entryKind: entry.entryKind })),
    Boolean(surface?.directorySelection)
  );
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
  function createItem(action: "create_directory" | "create_file") {
    const current = currentSurface();
    if (!current?.browse || !current.routingHint) return;
    if (useFileManagementStore.getState().transferActive) { setError(t("fmTransferBusy")); return; }
    closePanel(false);
    restoreRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setNewName(action === "create_directory" ? t("fmNewFolderDefault") : "");
    setNameIntent({
      action,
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
  const createDirectory = () => createItem("create_directory");
  const createEmptyFile = () => createItem("create_file");
  const byId = useMemo(() => new Map(batchRenameTickets.map((ticket) => [ticket.id, ticket])), [batchRenameTickets]);
  const dialogs = <>
    {nameIntent && <ModalPortal initialFocusRef={nameInputRef} restoreFocus={() => restoreRef.current?.isConnected ? restoreRef.current : panelTriggerRef.current} onEscape={cancelNameEntry}><div data-confirm-backdrop="true" data-fm-dialog="name" className="fixed inset-0 grid place-items-center bg-[var(--zc-overlay)] p-4"><section data-confirm-card="true" className="fm-dialog" role="dialog" aria-modal="true" aria-labelledby={pane ? `fm-name-title-${pane.id}` : "fm-name-title"}>
      <header className="fm-dialog-header"><h2 id={pane ? `fm-name-title-${pane.id}` : "fm-name-title"}>{t(nameIntent.action === "rename" ? "fmRename" : nameIntent.action === "create_file" ? "fmNewFile" : "fmNewFolder")}</h2></header>
      <form onSubmit={(event) => { event.preventDefault(); submitNameEntry(); }}>
        <div className="fm-dialog-body"><label className="fm-destination">{t(nameIntent.action === "rename" ? "fmNewName" : nameIntent.action === "create_file" ? "fmFileName" : "fmFolderName")}<input ref={nameInputRef} value={newName} onChange={(event) => setNewName(event.target.value)} /></label></div>
        <footer className="fm-dialog-footer"><button type="button" className={buttonSecondary} onClick={cancelNameEntry}>{t("fmCancel")}</button><button type="submit" className={buttonPrimary} disabled={!canSubmitName}>{t(nameIntent.action === "rename" ? "fmRename" : nameIntent.action === "create_file" ? "fmNewFile" : "fmNewFolder")}</button></footer>
      </form>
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
          const ticket = byId.get(row.fileId);
          if (!ticket) throw Error("transfer_reference_expired");
          names[ticket.id] = row.name;
          return ticket.id;
        });
        const first = byId.get(ticketIds[0]);
        if (!first) throw Error("transfer_reference_expired");
        const result = await api.previewTransfer({
          ticketIds,
          action: "rename",
          destinationDirectory: parentPath(first.path),
          newNames: names,
        });
        const previews: Record<string, OperationPreview> = {};
        const errors: Record<string, string> = {};
        const results = new Map(result.rows.map((row) => [row.ticketId, row]));
        for (const ticketId of ticketIds) {
          const row = results.get(ticketId);
          if (row?.preview) previews[ticketId] = row.preview;
          else errors[ticketId] = row?.error ?? "transfer_preview_incomplete";
        }
        return { previews, errors };
      }}
      getPreview={async (fileId, newName) => {
        const ticket = byId.get(fileId);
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
  </>;
  return {
    renameSelection, createDirectory, startRename, createEmptyFile, batchRenameSelection, ranges,
    range, setRenameRange, canBatchRenameBrowse, dialogs,
  };
}
