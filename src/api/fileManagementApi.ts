import { invokeCommand } from "./core";
import type { EntryRef, BrowseEntryRef, BrowsePathRef } from "../types/fileWorkspace";
import type { LibrarySelectionV1, OperationPreview, ExecuteOperationResult } from "../types/domain";
export type TransferAction = "copy" | "move" | "duplicate" | "rename" | "trash" | "system_trash" | "create_directory" | "create_file";
export interface ImageCopyInput {
  previewId:string; requestId:string; sourceVersion:string; assetToken:string;
  name:string;
  edit:{turns:number;crop:[number,number,number,number];marks:string|null};
}
export interface TransferTicket { id: string; name: string; path: string; isDirectory: boolean; relativePath?: string }
export interface PersistentBasketEntry {
  id: string; name: string; path: string; isDirectory: boolean;
  status: "available" | "changed" | "unavailable" | "offline";
  size?: number | null; modifiedMs?: number | null; revision?: string;
}
export interface PersistentBasketPage { entries: PersistentBasketEntry[]; total: number; membershipRevision?: string | null }
export interface TransferPreviewRequest {
  ticketIds: string[];
  action: TransferAction;
  destinationDirectory: string;
  destinationEntry?: BrowseEntryRef;
  destinationBrowse?: TransferBrowseDestination;
  newName?: string;
  newNames?: Record<string, string>;
  keepBoth?: string[];
  overwrite?: string[];
  skip?: string[];
}
export interface TransferPreviewRow { ticketId: string; preview: OperationPreview | null; error: string | null; skipped: boolean }
export interface TransferPreview { expandsHardLinks?: boolean; id: string; destinationDirectory: string; rows: TransferPreviewRow[] }
export interface SavedPlace { id: string; name: string; routingHint: string; favorite: boolean; visitedAt: number; unavailable: boolean; current?: boolean }
export type KnownLocationKind = "folder" | "volume" | "cloud_provider";
export type VolumeAvailability = "unknown" | "available" | "connected_unverified" | "permission_required" | "offline";
export interface VolumeState { identity: string | null; kind: "unknown" | "local" | "removable" | "network" | "cloud_provider"; readOnly: boolean | null; availableBytes: number | null; totalBytes: number | null; canEject: boolean; availability?: VolumeAvailability }
export interface KnownLocation { id: string; kind: KnownLocationKind; displayName: string; path: string; available: boolean; volume?: VolumeState | null }
export interface TransferBrowseDestination { sessionId: string; pathRef: BrowsePathRef; syncSource?: { sessionId: string; pathRef: BrowsePathRef; folder?: BrowseEntryRef } }
export type SystemClipboardRequest = { kind: "read"; ticketIds?: string[] } | { kind: "write"; ticketIds: string[]; moveFiles: boolean };
export interface SystemClipboardTransfer { tickets: TransferTicket[]; action: "copy" | "move"; owned: boolean }
export interface TransferControlStatus { waiting: boolean; pauseRequested: boolean; paused: boolean; limitMib: number }
export interface TreeSyncItem {
  path: string;
  directory: boolean;
  present: [boolean, boolean];
  state: "first" | "changedLeft" | "changedRight" | "deletedLeft" | "deletedRight" | "both" | "conflict" | "deleteConflict" | "unknown";
}
export type TreeSyncScan = {items: TreeSyncItem[]; visible: [number, number]; hidden: [number, number]; mirrorAllowed: boolean};
export type TreeSyncProgress = { cursor: string; phase: "enumerating" | "hashing" | "revalidating"; observed: number; verified: number; verifiedBytes: number };
export type TreeSyncRoot = Pick<TransferBrowseDestination, "sessionId" | "pathRef">;
export interface TransferTask extends TransferControlStatus {
  previewId: string;
  source: string;
  destination: string;
  completed: number;
  total: number;
  priority: boolean;
}
// The start page, folder tree and capacity indicator mount together. Only
// share an outstanding read. A later refresh must always query the OS again.
let pendingLocations: Promise<KnownLocation[]> | undefined;
let pendingPlaces: Promise<SavedPlace[]> | undefined;

export const fileManagementApi = {
  transferTasks(): Promise<TransferTask[]> {
    return invokeCommand("file_workspace_transfer_tasks", {});
  },
  controlTransfer(request: { previewId: string; cancel?: boolean; priority?: boolean; pause?: boolean; limitMib?: number }): Promise<TransferControlStatus> {
    return invokeCommand("file_workspace_transfer_control", { request });
  },
  scanTree(id: string, roots: [TreeSyncRoot, TreeSyncRoot]): Promise<TreeSyncScan | TreeSyncProgress> {
    return invokeCommand("file_workspace_sync_plan", { request: { kind: "scan", id, roots } });
  },
  resumeTree(id: string, cursor: string): Promise<TreeSyncScan | TreeSyncProgress> {
    return invokeCommand("file_workspace_sync_plan", { request: { kind: "resume", id, cursor } });
  },
  previewTreeStep(id: string, index: number, source: number, mirror: boolean): Promise<TransferPreview> {
    return invokeCommand("file_workspace_sync_plan", { request: { kind: "preview", id, index, source, mirror } });
  },
  disposeTree(id: string): Promise<void> {
    return invokeCommand("file_workspace_sync_plan", { request: { kind: "dispose", id } });
  },
  basketPage(request: { offset: number; limit: number }): Promise<PersistentBasketPage> {
    return invokeCommand("file_workspace_basket_page", { request });
  },
  basketAdd(request: { ticketIds: string[] }): Promise<number> {
    return invokeCommand("file_workspace_basket_add", { request });
  },
  basketCapture(request: { entryIds: string[] }): Promise<TransferTicket[]> {
    return invokeCommand("file_workspace_basket_capture", { request });
  },
  basketRemove(request: { entryIds: string[] }): Promise<number> {
    return invokeCommand("file_workspace_basket_remove", { request });
  },
  basketClear(): Promise<number> {
    return invokeCommand("file_workspace_basket_clear");
  },
  basketReconcileMoves(request: { moves: { entryId: string; operationLogId: string }[] }): Promise<number> {
    return invokeCommand("file_workspace_basket_reconcile_moves", { request });
  },
  ejectVolume(request: { locationId: string; identity: string }): Promise<void> {
    return invokeCommand("file_workspace_eject_volume", { request });
  },
  systemClipboard(request: SystemClipboardRequest): Promise<SystemClipboardTransfer> {
    return invokeCommand("file_workspace_system_clipboard", { request });
  },
  nativeDragOut(request: { ticketIds: string[] }): Promise<void> {
    return invokeCommand("file_workspace_native_drag_out", { request });
  },
  captureTransfer(request: { refs?: EntryRef[]; selection?: LibrarySelectionV1; releaseIds?: string[]; externalPaths?: string[] } | { releaseIds?: never; retryLogId: string; action: string; destinationDirectory: string } | { releaseIds?: never; resumeLogId: string; restart: boolean; destinationDirectory: string }): Promise<TransferTicket[]> {
    return invokeCommand("file_workspace_transfer_capture", { request });
  },
  captureTransferSelectionPage(request: { sessionId: string; snapshotId: string; offset: number; excludedEntryIds?: string[]; advanceSnapshot?: boolean }): Promise<TransferTicket[]> {
    return invokeCommand("file_workspace_transfer_capture_selection_page", { request });
  },
  previewImageCopy(imageCopy:ImageCopyInput):Promise<TransferPreview>{
    return invokeCommand("file_workspace_transfer_preview", {request:{imageCopy}});
  },
  previewTransfer(request: TransferPreviewRequest): Promise<TransferPreview> {
    return invokeCommand("file_workspace_transfer_preview", { request });
  },
  executeTransfer(request: { previewId: string; confirmed: boolean }, duplicateReview?: {
    groupId: string; revision: number; keepFileId: string; copyFileId: string;
  }, priority?: boolean): Promise<ExecuteOperationResult> {
    return invokeCommand("file_workspace_transfer_execute", duplicateReview ? { request, duplicateReview } : priority ? { request, priority } : { request });
  },
  createZip(request: { ticketIds: string[]; outputPath: string; compressionLevel?: number }): Promise<ExecuteOperationResult> {
    return invokeCommand("file_workspace_zip_create", { request });
  },
  extractZip(request: { ticketId: string; target: "here" | "same_name_folder" | "chosen_directory"; destinationDirectory?: string; conflictPolicy: "skip" | "keep_both" }): Promise<ExecuteOperationResult> {
    return invokeCommand("file_workspace_zip_extract", { request });
  },
  fileLibraryPlaces(request: { sessionId?: string; pathRef?: BrowsePathRef; favorite?: boolean; removeId?: string } = {}): Promise<SavedPlace[]> {
    // Only the empty request is read-only. Opening a path also records a visit.
    if (Object.keys(request).length) {
      pendingPlaces = undefined;
      return invokeCommand<SavedPlace[]>("file_workspace_places", { request }).finally(() => {
        // A read started during this operation may still describe the old list.
        pendingPlaces = undefined;
      });
    }
    if (pendingPlaces) return pendingPlaces;
    const read = invokeCommand<SavedPlace[]>("file_workspace_places", { request });
    pendingPlaces = read;
    const clear = () => {
      if (pendingPlaces === read) pendingPlaces = undefined;
    };
    void read.then(clear, clear);
    return read;
  },
  /**
   * Read-only projection of well-known folders and mounted volumes. It is not a
   * place, a scan root or an index authorization; opening one still uses the
   * existing user-intent Browse admission.
   */
  fileLibraryKnownLocations(): Promise<KnownLocation[]> {
    return pendingLocations ??= invokeCommand<KnownLocation[]>("file_workspace_known_locations")
      .finally(() => { pendingLocations = undefined; });
  }
};
