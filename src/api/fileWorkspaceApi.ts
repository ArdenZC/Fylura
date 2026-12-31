import { invokeCommand } from "./core";
import { parsePreviewSnapshot } from "./fileWorkspacePreviewWire";
import type {
  BrowseCancelRequest,
  BrowseEntryRef,
  BrowseNextPageRequest,
  BrowseOpenRequest,
  BrowseOpenResponse,
  BrowsePage,
  BrowseReleasePageRequest,
  BrowseReleasePathRequest,
  BrowseRetainPathRequest,
  BrowseRestoreRequest,
  BrowseSessionRequest,
  BrowseSelectionSnapshotInfo,
  BrowseSelectionSnapshotReleaseRequest,
  BrowseSelectionSnapshotRequest,
  BrowseStartEnumerationRequest,
  ChangePendingRequest,
  ChangePendingResponse,
  ChangeRefreshRequest,
  ChangeStartRequest,
  ChangeStartResponse,
  LocationDescriptor,
  LocationBrowseRequest,
  PreviewAssetArtifact,
  PreviewAssetRequest,
  PreviewCreateRequest,
  PreviewSessionRequest,
  PreviewSnapshot,
  PreviewSwitchSourceRequest,
  ReadEligibilityRequest,
  ReadEligibilityResponse,
  ThumbnailArtifact,
  ThumbnailCancelRequest,
  ThumbnailRequest
} from "../types/fileWorkspace";

export interface FileWorkspaceApi {
  browseOpen(request: BrowseOpenRequest): Promise<BrowseOpenResponse>;
  browseRestore(request: BrowseRestoreRequest): Promise<BrowseOpenResponse>;
  locationBrowse(request: LocationBrowseRequest): Promise<BrowseOpenResponse>;
  browseStartEnumeration(request: BrowseStartEnumerationRequest): Promise<BrowsePage>;
  browseSelectionSnapshotCreate?(request: BrowseSelectionSnapshotRequest): Promise<BrowseSelectionSnapshotInfo>;
  browseSelectionSnapshotRelease?(request: BrowseSelectionSnapshotReleaseRequest): Promise<void>;
  browseNextPage(request: BrowseNextPageRequest): Promise<BrowsePage>;
  browseCancel(request: BrowseCancelRequest): Promise<void>;
  browseReleasePage(request: BrowseReleasePageRequest): Promise<void>;
  browseReleasePath(request: BrowseReleasePathRequest): Promise<void>;
  browseRetainPath(request: BrowseRetainPathRequest): Promise<void>;
  browseDispose(request: BrowseSessionRequest): Promise<void>;
  locationList(): Promise<LocationDescriptor[]>;
  changeStart(request: ChangeStartRequest): Promise<ChangeStartResponse>;
  changePending(request: ChangePendingRequest): Promise<ChangePendingResponse | null>;
  changeRefresh(request: ChangeRefreshRequest): Promise<BrowsePage>;
  changeDispose(request: ChangePendingRequest): Promise<void>;
  readEligibility(request: ReadEligibilityRequest): Promise<ReadEligibilityResponse>;
  thumbnailRequest(request: ThumbnailRequest): Promise<ThumbnailArtifact>;
  thumbnailCancel(request: ThumbnailCancelRequest): Promise<boolean>;
  previewCreate(request: PreviewCreateRequest): Promise<PreviewSnapshot>;
  previewSnapshot(request: PreviewSessionRequest): Promise<PreviewSnapshot>;
  previewStart(request: PreviewSessionRequest): Promise<PreviewSnapshot>;
  previewCancel(request: PreviewSessionRequest): Promise<boolean>;
  previewDispose(request: PreviewSessionRequest): Promise<boolean>;
  previewSwitchSource(request: PreviewSwitchSourceRequest): Promise<PreviewSnapshot>;
  previewAssetRequest(request: PreviewAssetRequest): Promise<PreviewAssetArtifact>;
}

function command<T>(name: string, request?: unknown): Promise<T> {
  return invokeCommand<T>(name, request === undefined ? undefined : { request });
}

// The two v1 binary responses share framing, not a content type or grant.
// Validate the exact view before copying the payload to an owned, transferable buffer.
const frameMagic = { thumbnail: [0x5a, 0x43, 0x54, 0x48], preview_asset: [0x5a, 0x43, 0x41, 0x53] };
const headerBytes = 13;
const maxArtifactBytes = 16 * 1024 * 1024;

function decodeFrame(payload: ArrayBuffer | Uint8Array, kind: keyof typeof frameMagic) {
  const bytes = payload instanceof Uint8Array ? payload : new Uint8Array(payload);
  const invalid = kind + "_ipc_payload_invalid";
  if (bytes.byteLength < headerBytes || bytes[4] !== 1
    || frameMagic[kind].some((value, index) => bytes[index] !== value)) throw new Error(invalid);
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const length = view.getUint32(5, true);
  const size = view.getUint32(9, true);
  if (!length || length > 4096 || size > maxArtifactBytes || headerBytes + length + size !== bytes.byteLength)
    throw new Error(invalid);
  const start = headerBytes + length;
  const badMetadata = kind === "thumbnail" ? "thumbnail_ipc_metadata_invalid" : "preview_asset_media_type_invalid";
  let metadata: string;
  try {
    metadata = new TextDecoder("utf-8", { fatal: true }).decode(bytes.subarray(headerBytes, start));
  } catch {
    throw new Error(badMetadata);
  }
  if (!metadata || (kind === "preview_asset" && /[\u0000-\u001f\u007f]/.test(metadata))) throw new Error(badMetadata);
  return { metadata, bytes: bytes.slice(start) };
}

function decodeThumbnailIpcResponse(payload: ArrayBuffer | Uint8Array): ThumbnailArtifact {
  const { metadata: cacheKey, bytes } = decodeFrame(payload, "thumbnail");
  return { cacheKey, bytes };
}

function decodePreviewAssetIpcResponse(payload: ArrayBuffer | Uint8Array): PreviewAssetArtifact {
  const { metadata: mediaType, bytes } = decodeFrame(payload, "preview_asset");
  return { mediaType, bytes };
}

type ComparisonResult = "same" | "different" | "unknown";
async function compareFiles(pair: { left: BrowseEntryRef; right: BrowseEntryRef } | { basketEntryIds: [string, string] }, signal?: AbortSignal) {
  signal?.throwIfAborted();
  const requestId = crypto.randomUUID();
  const cancel = () => { void command("file_workspace_cancel_compare", { requestId }).catch(() => undefined); };
  signal?.addEventListener("abort", cancel, { once: true });
  try {
    const result = await command<unknown>("file_workspace_compare_content", { ...pair, requestId });
    signal?.throwIfAborted();
    if (result !== "same" && result !== "different" && result !== "unknown") throw new Error("comparison_result_invalid");
    return result;
  } finally {
    signal?.removeEventListener("abort", cancel);
  }
}

export const fileWorkspaceApi: FileWorkspaceApi & {
  browseBranch(request: Pick<BrowseStartEnumerationRequest, "sessionId" | "pathRef">): Promise<BrowseOpenResponse>;
  compareContent(left: BrowseEntryRef, right: BrowseEntryRef, signal?: AbortSignal): Promise<ComparisonResult>;
  compareBasket(basketEntryIds: [string, string], signal?: AbortSignal): Promise<ComparisonResult>;
} = {
  compareContent: (left, right, signal) => compareFiles({ left, right }, signal),
  compareBasket: (basketEntryIds, signal) => compareFiles({ basketEntryIds }, signal),
  browseOpen: (request) => command("file_workspace_browse_open", request),
  browseBranch: (request) => command("file_workspace_browse_open", request),
  browseRestore: (request) => command("file_workspace_browse_restore", request),
  locationBrowse: (request) => command("file_workspace_location_browse", request),
  browseStartEnumeration: (request) => command("file_workspace_browse_start_enumeration", request),
  browseSelectionSnapshotCreate: (request) => command("file_workspace_browse_selection_snapshot_create", request),
  browseSelectionSnapshotRelease: (request) => command("file_workspace_browse_selection_snapshot_release", request),
  browseNextPage: (request) => command("file_workspace_browse_next_page", request),
  browseCancel: (request) => command("file_workspace_browse_cancel_enumeration", request),
  browseReleasePage: (request) => command("file_workspace_browse_release_page", request),
  browseReleasePath: (request) => command("file_workspace_browse_release_path", request),
  browseRetainPath: (request) => command("file_workspace_browse_retain_path", request),
  browseDispose: (request) => command("file_workspace_browse_dispose", request),
  locationList: () => command("file_workspace_location_list"),
  changeStart: (request) => command("file_workspace_change_start", request),
  changePending: (request) => command("file_workspace_change_pending", request),
  changeRefresh: (request) => command("file_workspace_change_refresh", request),
  changeDispose: (request) => command("file_workspace_change_dispose", request),
  readEligibility: (request) => command("file_workspace_read_eligibility", request),
  thumbnailRequest: async (request) => decodeThumbnailIpcResponse(
    await command<ArrayBuffer>("file_workspace_thumbnail_request", request)
  ),
  thumbnailCancel: (request) => command("file_workspace_thumbnail_cancel", request),
  previewCreate: async (request) => parsePreviewSnapshot(
    await command("file_workspace_preview_create", request)
  ),
  previewSnapshot: async (request) => parsePreviewSnapshot(
    await command("file_workspace_preview_snapshot", request)
  ),
  previewStart: async (request) => parsePreviewSnapshot(
    await command("file_workspace_preview_start", request)
  ),
  previewCancel: (request) => command("file_workspace_preview_cancel", request),
  previewDispose: (request) => command("file_workspace_preview_dispose", request),
  previewSwitchSource: async (request) => parsePreviewSnapshot(
    await command("file_workspace_preview_switch_source", request)
  ),
  previewAssetRequest: async (request) => decodePreviewAssetIpcResponse(
    await command<ArrayBuffer>("file_workspace_preview_asset_request", request)
  )
};

export function preloadPreviewNeighbor(
  request: Pick<PreviewAssetRequest, "previewId" | "requestId" | "sourceVersion"> & { source: PreviewSwitchSourceRequest["source"] }
): Promise<boolean> {
  return command("file_workspace_preview_preload", request);
}

export function openPreviewExternal(
  request: Pick<PreviewAssetRequest, "previewId" | "requestId" | "sourceVersion">
): Promise<void> {
  return command("file_workspace_preview_open_external", request);
}

export function browseMarkKeys(entryRefs: import("../types/fileWorkspace").BrowseEntryRef[]): Promise<(string | null)[]> {
  return invokeCommand("file_workspace_browse_mark_keys", { request: { entryRefs } });
}

/** Reveal uses only a live source-owned ref; it never accepts a renderer path. */
export function revealBrowseEntry(entryRef: import("../types/fileWorkspace").BrowseEntryRef): Promise<void> {
  return invokeCommand("file_workspace_browse_reveal", { request: { entryRef } });
}

/** Explicit OS launch; paths and application selection remain backend-owned. */
export function launchBrowseEntry(entryRef: import("../types/fileWorkspace").BrowseEntryRef, action: "open" | "open_with" = "open"): Promise<void> {
  return invokeCommand("file_workspace_browse_launch", { request: { entryRef, action } });
}

/** Opens the native Windows Shell menu for current backend-owned Browse refs. */
export function openBrowseWindowsShellMenu(
  entryRefs: readonly import("../types/fileWorkspace").BrowseEntryRef[],
): Promise<{ selected: boolean }> {
  return invokeCommand("file_workspace_browse_shell_menu", { request: { entryRefs } });
}
