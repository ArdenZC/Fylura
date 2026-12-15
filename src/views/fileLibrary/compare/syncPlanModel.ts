import { fileManagementApi } from "../../../api/fileManagementApi";
import type { BrowseSourceOwner } from "../browse/browseSourceOwner";
import { transferDestinationContextKey, transferSourceContextKey, useFileManagementStore } from "../management/fileManagementStore";
import { releaseTransferTickets } from "../management/transferTicketOwnership";
import type { BrowsePresentationEntry } from "../presentation/contracts";
import type { ComparisonRow } from "./compareFolders";

export type Side = "left" | "right";
export const SYNC_LIMIT = 1000;
function eligible(entry?: BrowsePresentationEntry) {
  return entry?.entryKind === "file" && !entry.isHidden && (entry.materialization === "local" || entry.materialization === "boundary_readable")
    && Number.isSafeInteger(entry.size) && entry.size! >= 0;
}

/** A proposed exact-name copy set only. Backend Transfer resolves actual collisions and file identity. */
export function syncCandidates(rows: readonly ComparisonRow[], side: Side) {
  const candidates: { entry: BrowsePresentationEntry; changed: boolean }[] = [];
  let blocked = 0;
  const opposite = side === "left" ? "right" : "left";
  // A display spelling cannot prove the target volume distinguishes case or normalization.
  const spellings = new Map<string, number>();
  const fold = (name: string) => name.normalize("NFC").toLowerCase();
  for (const { name } of rows) spellings.set(fold(name), (spellings.get(fold(name)) ?? 0) + 1);
  for (const row of rows) {
    const entry = row[side];
    if (!entry || row.status === "same" || row.status === "directory") continue;
    const changed = row.status === "different" && eligible(row[opposite]);
    if (!eligible(entry) || spellings.get(fold(row.name)) !== 1 || row.name.includes("\uFFFD") ||
      (!changed && (row.status !== side || row[opposite]))) {
      blocked++;
      continue;
    }
    candidates.push({ entry, changed });
  }
  return { candidates, blocked };
}

export function syncSelection(candidates: ReturnType<typeof syncCandidates>["candidates"], changed: boolean, excluded: ReadonlySet<string>) {
  const selected = candidates.filter(item => (changed || !item.changed) && !excluded.has(item.entry.entryRef.entryId));
  return {
    selected,
    bytes: selected.reduce((sum, { entry }) => sum + BigInt(entry.size!), 0n),
    conflicts: selected.filter(item => item.changed).length
  };
}

export function current(id: string, snapshot: BrowseSourceOwner) {
  const surface = useFileManagementStore.getState().surfaces[id]?.read();
  const source = surface?.browseSource;
  if (!surface?.visible || !surface.browse || !source || !source.browse || !source.collection ||
      source.sessionId !== snapshot.sessionId || source.currentPathRef?.id !== snapshot.currentPathRef?.id ||
      source.collection.provenance.enumerationId !== snapshot.collection?.provenance.enumerationId ||
      source.entries !== snapshot.entries || source.pendingChange || source.admissionLoading || source.showLocationPicker ||
      source.changeState === "refreshing" || source.query.text || source.query.entryKind !== "all" || source.skippedEntries ||
      source.enumerationState !== "complete") return;
  return surface;
}

export async function prepareSyncCopy(
  sources: BrowseSourceOwner[], paneIds: string[], index: number,
  selected: ReturnType<typeof syncSelection>["selected"], stillOpen: () => boolean, activate: (id: string) => void
) {
  const sourcePaneId = paneIds[index], paneId = paneIds[1-index];
  const source = current(sourcePaneId, sources[index]);
  const target = current(paneId, sources[1-index]);
  const sourceContextKey = transferSourceContextKey(source);
  if (!source?.browse || !target?.browse) return;
  const destinationBrowse = { ...target.browse, syncSource: source.browse };
  const destinationContextKey = transferDestinationContextKey(target, undefined, destinationBrowse);
  const valid = () => {
    const state = useFileManagementStore.getState();
    return stillOpen() && !state.transferActive && !state.transferOpen && !state.pendingTransfer && !state.pendingAction &&
      transferSourceContextKey(current(sourcePaneId, sources[index])) === sourceContextKey &&
      transferDestinationContextKey(current(paneId, sources[1-index]), undefined, destinationBrowse) === destinationContextKey;
  };
  const refs = selected.map(({ entry }) => entry.entryRef);
  const loaded = new Set(sources[index].entries);
  if (!sourceContextKey || !destinationContextKey || !target?.routingHint || sourcePaneId === paneId ||
      target.routingHint === source?.routingHint || !refs.length || refs.length > SYNC_LIMIT ||
      new Set(refs.map(ref => ref.entryId)).size !== refs.length ||
      selected.some(({ entry }) => !loaded.has(entry) || !eligible(entry) || entry.entryRef.browseSessionId !== sources[index].sessionId) ||
      !valid()) return;
  // Never consult the current selection for capture. Its context only invalidates a stale handoff.
  const tickets = await fileManagementApi.captureTransfer({ refs });
  if (!valid() || tickets.length !== refs.length || tickets.some(ticket => ticket.isDirectory) ||
      new Set(tickets.map(ticket => ticket.id)).size !== refs.length) {
    await releaseTransferTickets(tickets);
    return;
  }
  activate(paneId);
  useFileManagementStore.setState({ pendingTransfer: { paneId, sourcePaneId, sourceContextKey, destinationContextKey, tickets,
    action: "copy" as const, destinationBrowse, destination: target.routingHint } });
  return true;
}
