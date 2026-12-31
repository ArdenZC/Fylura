import type { TransferBrowseDestination } from "../../../api/fileManagementApi";
import { create } from "zustand";
import { useEffect, useId, useRef } from "react";
import type { EntryRef, BrowseEntryRef, BrowsePathRef } from "../../../types/fileWorkspace";
import type { LibrarySelectionV1, OperationLog } from "../../../types/domain";
import type { PersistentBasketEntry, TransferTicket, TransferAction, TransferPreview } from "../../../api/fileManagementApi";
import { usePane } from "../workbench/PaneContext";
import type { BrowseSourceOwner } from "../browse/browseSourceOwner";
import type { BrowseSelectionSnapshotInfo } from "../../../types/fileWorkspace";

export const TRANSFER_BATCH_SIZE = 1000;

export interface InlineRenameRequest {
  kind: "inline_rename";
  paneId: string;
  sourceContextKey: string;
  originalName: string;
  newName: string;
}

export interface ManagementSurface {
  browseSource?: BrowseSourceOwner;
  folderFilterRef?: { readonly current: HTMLInputElement | null };
  previewEntry?: (entry: BrowseSourceOwner["entries"][number], trigger: HTMLElement) => void;
  directorySelection?: (BrowseSelectionSnapshotInfo & { sessionId: string; pathRefId: string; revision: number; excludedEntryIds: ReadonlySet<string> }) | null;
  signature: string;
  count: number | null;
  hasDirectorySelection?: boolean;
  selection?: LibrarySelectionV1;
  refs?: EntryRef[];
  browse?: { sessionId: string; pathRef: BrowsePathRef };
  routingHint?: string;
  visible?: boolean;
  refresh: () => Promise<void>;
  clear: () => void;
  selectAll?: () => void;
  selectionScope?: "loaded" | "all" | "directory";
}
/**
 * Transfer guards use only the selected source references and their owning
 * Browse location. The render signature also contains enumeration/watcher
 * projection state, which may advance without changing the user's selection.
 */
export function transferSourceContextKey(surface: ManagementSurface | undefined) {
  if (!surface) return null;
  const refs = surface.refs?.map((ref) => JSON.stringify(ref)).sort() ?? null;
  return JSON.stringify({
    browseSessionId: surface.browse?.sessionId ?? null,
    browsePathId: surface.browse?.pathRef.id ?? null,
    routingHint: surface.routingHint ?? null,
    selection: surface.selection ?? null,
    directorySelection: surface.directorySelection ? {
      snapshotId: surface.directorySelection.snapshotId,
      revision: surface.directorySelection.revision,
      count: surface.directorySelection.count
    } : null,
    refs,
  });
}

/**
 * A destination transfer is bound to the current Browse location and, for a
 * drop-on-folder action, the exact captured folder entry. Selection and async
 * enumeration state do not define the destination directory.
 */
export function transferDestinationContextKey(
  surface: ManagementSurface | undefined,
  destinationEntry?: BrowseEntryRef,
  destinationBrowse?: TransferBrowseDestination,
) {
  if (!surface) return null;
  return JSON.stringify({
    browseSessionId: surface.browse?.sessionId ?? null,
    browsePathId: surface.browse?.pathRef.id ?? null,
    routingHint: surface.routingHint ?? null,
    destinationEntry: destinationEntry ?? null,
    destinationBrowse: destinationBrowse ?? null,
  });
}

export interface PendingPaneTransfer {
  paneId: string; sourcePaneId?: string; sourceContextKey?: string;
  destinationContextKey?: string;
  tickets: TransferTicket[]; action: TransferAction; destination: string; newName?: string;
  destinationEntry?: BrowseEntryRef; destinationBrowse?: TransferBrowseDestination;
  destinationSavedPlace?: { id: string; routingHint: string }; external?: boolean;
}
export interface ManagementTransferIntent {
  id: string;
  tickets: TransferTicket[];
  action: TransferAction;
  newName?: string;
  newNames?: Record<string, string>;
  origin: "selection" | "clipboard" | "basket" | "external";
  destinationDirectory: string;
  destinationBrowse?: TransferBrowseDestination;
  destinationEntry?: BrowseEntryRef;
  destinationPaneId?: string;
  destinationContextKey?: string;
  sourcePaneId?: string;
  sourceContextKey?: string;
}
export interface ActiveTransferTask {
  executionId?: string;
  id: string;
  origin: ManagementTransferIntent["origin"];
  intent: ManagementTransferIntent;
  action: TransferAction;
  sourceSummary: string;
  destinationSummary: string;
  totalItems: number | null;
  progressOffset: number;
  phase: "preview" | "execute" | "awaiting_conflict" | "canceling";
  cancelRequested: boolean;
  preview: TransferPreview | null;
  conflictTicketIds: string[];
  skip: string[];
  keepBoth: string[];
  overwrite: string[];
}
interface ManagementState {
  owner: string | null;
  surface: (() => ManagementSurface) | null;
  surfaces: Record<string, { owner: string; read: () => ManagementSurface }>;
  activePaneId: string | null;
  activatePane: (paneId: string) => void;
  pendingTransfer: PendingPaneTransfer | null;
  basket: PersistentBasketEntry[];
  basketTotal: number;
  clipboard: { action: TransferAction; tickets: TransferTicket[] } | null;
  results: OperationLog[];
  statuses: Record<string, string>;
  basketOpen: boolean;
  transferOpen: boolean;
  transferActive: boolean;
  transferRunning: boolean;
  activeTransferId: string | null;
  transferTicketIds: string[];
  transferPriority?: boolean;
  backgroundCount: number;
  transferReview: { name: string; count: number; destination: string }[];
  queuedTickets: TransferTicket[];
  activeTransferTask: ActiveTransferTask | null;
  externalDropAction: TransferAction;
  pendingAction: "copy" | "cut" | "paste" | "move" | "basket" | "rename" | "trash" | "system_trash" | "create_directory" | "create_file" | "copy_other" | "move_other" | "zip_create" | "zip_extract" | InlineRenameRequest | null;
  requestAction: (action: ManagementState["pendingAction"]) => void;
}
/** Shared tickets, clipboard and outcomes; every source projection has an explicit pane owner. */
export const useFileManagementStore = create<ManagementState>((set, get) => ({
  owner: null, surface: null, surfaces: {}, activePaneId: null, pendingTransfer: null, transferOpen: false,
  transferActive: false, transferRunning: false, activeTransferId: null, activeTransferTask: null, externalDropAction: "copy",
  backgroundCount: 0, transferReview: [], queuedTickets: [], basket: [], basketTotal: 0, clipboard: null, results: [], statuses: {}, basketOpen: false, transferTicketIds: [], pendingAction: null,
  activatePane: (activePaneId) => {
    const entry = get().surfaces[activePaneId];
    set({ activePaneId, owner: entry?.owner ?? null, surface: entry?.read ?? null, basketOpen: false });
  },
  requestAction: (pendingAction) => set({ pendingAction })
}));
export function useFileManagementSurface(surface: ManagementSurface, enabled = true) {
  const owner = useId(); const pane = usePane(); const paneId = pane?.id;
  const latest = useRef(surface); latest.current = { ...surface, routingHint: pane?.routingHint, visible: pane?.visible ?? true };
  useEffect(() => {
    if (!enabled) return;
    const read = () => latest.current;
    if (!paneId) {
      useFileManagementStore.setState({ owner, surface: read });
      return () => { if (useFileManagementStore.getState().owner === owner) useFileManagementStore.setState({ owner: null, surface: null }); };
    }
    useFileManagementStore.setState((state) => ({ surfaces: { ...state.surfaces, [paneId]: { owner, read } },
      ...(state.activePaneId === paneId || pane?.focused ? { owner, surface: read, activePaneId: paneId } : {}) }));
    return () => {
      useFileManagementStore.setState((state) => {
        if (state.surfaces[paneId]?.owner !== owner) return {};
        const surfaces = { ...state.surfaces }; delete surfaces[paneId];
        return { surfaces, ...(state.owner === owner ? { owner: null, surface: null } : {}) };
      });
    };
  }, [enabled, owner, paneId]);
  // Selection updates notify projections without briefly unregistering the live source.
  useEffect(() => {
    if (!paneId) {
      if (useFileManagementStore.getState().owner === owner) useFileManagementStore.setState({ surface: () => latest.current });
      return;
    }
    useFileManagementStore.setState((state) => {
      const entry = state.surfaces[paneId]; if (entry?.owner !== owner) return {};
      return { surfaces: { ...state.surfaces, [paneId]: { ...entry } }, ...(state.activePaneId === paneId ? { owner, surface: entry.read } : {}) };
    });
  }, [owner, paneId, surface.signature, pane?.routingHint, pane?.focused]);
}
