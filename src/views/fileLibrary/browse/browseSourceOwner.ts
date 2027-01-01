import { usePane } from "../workbench/PaneContext";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type SetStateAction } from "react";
import { openFolderDialog } from "../../../utils/openFolderDialog";
import { displayPathWithoutNamespace } from "../../../utils/viewHelpers";
import { fileWorkspaceApi } from "../../../api/fileWorkspaceApi";
import { useAppStore } from "../../../store/useAppStore";
import type { Translator } from "../../../types/ui";
import type { VolumeAvailability } from "../../../api/fileManagementApi";
import type {
  BrowseEntry,
  BrowseEntryRef,
  BrowseOpenResponse,
  BrowsePage,
  BrowsePathRef,
  BrowseQueryEntryKind,
  BrowseQuerySpecV1,
  BrowseSelectionSnapshotInfo,
  LocationAvailability,
  LocationDescriptor,
  LocationRef,
  NavigationTarget,
  WorkspacePlatform
} from "../../../types/fileWorkspace";
import { admittedBrowseTarget, type FileLibraryExperienceController, type FileLibraryExperienceState } from "../fileLibraryExperience";
import { adaptBrowseEntry, adaptBrowsePageCollection } from "../presentation/adapters";
import type {
  BrowsePresentationCollectionContext,
  BrowsePresentationEntry
} from "../presentation/contracts";
import { mountedLocations, networkAvailabilityFromBrowseError } from "../navigation/mountedLocations";
import { browseEntrySnapshot, createBrowseRows, emptyBrowseSnapshot, projectBrowseSelection } from "./browseEntrySnapshot";
import { filteredSelection, invertLoadedSelection, mergeMarqueeSelection } from "./browseSelection";
import { useBrowseSearchFocus, type SearchFocusState } from "./useBrowseSearchFocus";

export const BROWSE_PAGE_SIZE = 32;

// Keep the first paint small. Amortize immutable snapshot publication as a
// directory grows, up to the workspace provider's page limit.
export function nextBrowsePageSize(loaded: number) {
  if (loaded < 256) return BROWSE_PAGE_SIZE;
  if (loaded < 1024) return 64;
  if (loaded < 4096) return 128;
  return 256;
}
export const QUERY_SCAN_PAGE_BATCH = 8;

export type BrowseEnumerationState = "idle" | "loading" | "loading_more" | "partial" | "complete" | "failed";
export type BrowseLocationState = "idle" | "loading" | "ready" | "failed";
export type BrowseChangeState = "unavailable" | "starting" | "watching" | "checking" | "refreshing" | "failed";
export type BrowseSelectionIntent = "replace" | "toggle" | "range";

export interface BrowseBreadcrumb {
  readonly sessionId: string;
  readonly pathRef: BrowsePathRef;
  readonly label: string;
}

export interface BrowseSourceOwner {
  readonly locations: readonly LocationDescriptor[];
  readonly locationState: BrowseLocationState;
  readonly locationError: boolean;
  readonly admissionError: boolean;
  readonly admissionLoading: boolean;
  readonly enumerationState: BrowseEnumerationState;
  readonly enumerationError: boolean;
  readonly showLocationPicker: boolean;
  readonly browse: BrowseOpenResponse | null;
  readonly target: Extract<NavigationTarget, { kind: "browse" }> | null;
  readonly sessionId: string | null;
  readonly currentPathRef: BrowsePathRef | null;
  readonly breadcrumbs: readonly BrowseBreadcrumb[];
  readonly entries: readonly BrowsePresentationEntry[];
  readonly visibleEntries: readonly BrowsePresentationEntry[];
  readonly visibleFocusedIndex: number;
  readonly selectedEntries: readonly BrowsePresentationEntry[];
  readonly collection: BrowsePresentationCollectionContext | null;
  readonly query: BrowseQuerySpecV1;
  readonly queryText: string;
  readonly queryEntryKind: BrowseQueryEntryKind;
  readonly isQueryActive: boolean;
  readonly browseSortAvailable: true;
  readonly skippedEntries: number;
  readonly setSort: (sort: BrowseQuerySpecV1["sort"]) => void;
  readonly selectIds: (ids: readonly string[], intent?: "replace" | "add") => void;
  readonly completion: BrowsePage["completion"] | null;
  readonly knownCount: number | null;
  readonly hasMore: boolean;
  readonly loadedCount: number;
  readonly currentPageCount: number;
  readonly currentPageIds: readonly string[];
  readonly selectedIds: ReadonlySet<string>;
  /** A plain row selection is already actionable. Checking it only changes its presentation. */
  readonly checkSelectedRow?: () => void;
  readonly selectedEntryRefs: readonly BrowseEntryRef[];
  readonly directorySelection: (BrowseSelectionSnapshotInfo & {
    sessionId: string;
    pathRefId: string;
    queryKey: string;
    includeHidden: boolean;
    revision: number;
    excludedEntryIds: ReadonlySet<string>;
  }) | null;
  readonly focusedId: string | null;
  readonly searchFocus: SearchFocusState | null;
  readonly selectedCount: number;
  readonly pendingChange: FileLibraryExperienceState["workspace"]["pendingChange"];
  readonly canWatch: boolean;
  readonly changeState: BrowseChangeState;
  readonly changeError: boolean;
  readonly loadLocations: () => Promise<void>;
  readonly openLocationPicker: () => void;
  readonly chooseFolder: () => Promise<boolean>;
  readonly openKnownLocation: (path: string, displayName?: string) => Promise<boolean | {
    opened: boolean;
    sessionId?: string;
    error?: string;
  }>;
  readonly activateLocation: (location: LocationDescriptor) => Promise<boolean>;
  readonly refreshEnumeration: () => Promise<void>;
  readonly loadNextPage: () => Promise<void>;
  /** `from` anchors the new chain at an ancestor column instead of the current folder. */
  readonly navigateInto: (entry: BrowsePresentationEntry, from?: BrowseBreadcrumb) => boolean;
  readonly navigateToBreadcrumb: (breadcrumb: BrowseBreadcrumb) => boolean;
  readonly selectEntry: (entryId: string, intent: BrowseSelectionIntent) => void;
  readonly selectAllLoaded: () => void;
  readonly selectCurrentPage: () => void;
  readonly selectAllDirectory: () => void;
  readonly invertSelection: () => void;
  readonly clearSelection: () => void;
  readonly setFocusedId: (entryId: string | null) => void;
  /** Moves only the current-generation loaded focus, requesting one owner page at the edge. */
  readonly moveFocus: (direction: "previous" | "next") => Promise<boolean>;
  readonly setQueryText: (text: string) => void;
  readonly setQueryEntryKind: (kind: BrowseQueryEntryKind) => void;
}

type BrowseController = Pick<FileLibraryExperienceController, "browseLocation" | "openBrowse" | "navigate" | "setBrowseQuery"> & {
  workspace: FileLibraryExperienceController["workspace"];
};

export function browseBreadcrumbKey(sessionId: string, pathRef: BrowsePathRef) {
  return `${sessionId}:${pathRef.id}`;
}

export function createBrowseBreadcrumb(
  sessionId: string,
  pathRef: BrowsePathRef,
  label: string
): BrowseBreadcrumb {
  return { sessionId, pathRef, label: displayPathWithoutNamespace(label) };
}

export function appendBrowseBreadcrumb(
  chain: readonly BrowseBreadcrumb[],
  breadcrumb: BrowseBreadcrumb
): BrowseBreadcrumb[] {
  const existingIndex = chain.findIndex((item) =>
    item.sessionId === breadcrumb.sessionId && item.pathRef.id === breadcrumb.pathRef.id
  );
  if (existingIndex >= 0) return [...chain.slice(0, existingIndex + 1)];
  return [...chain, breadcrumb];
}

export function browseBreadcrumbChainForPath(
  chains: ReadonlyMap<string, readonly BrowseBreadcrumb[]>,
  sessionId: string,
  pathRef: BrowsePathRef
) {
  const chain = chains.get(browseBreadcrumbKey(sessionId, pathRef));
  return chain === undefined ? null : [...chain];
}

export function browseEnumerationStateForPage(page: Pick<BrowsePage, "completion">) {
  return page.completion === "complete" ? "complete" : "partial";
}

export interface BrowseNextPageScanResult {
  readonly pages: readonly BrowsePage[];
  readonly entries: readonly BrowseEntry[];
  readonly stale: boolean;
  readonly failed: boolean;
}

/**
 * Advances the owning Browse enumeration only far enough to find the next
 * visible query page or the end of a bounded search lookup batch.
 */
export async function scanNextBrowsePages({
  loadPage,
  scanEmptyPages,
  continueAfterPage,
  isCurrent,
  isPageAcceptable = () => true
}: {
  loadPage: (moreInBatch: boolean) => Promise<BrowsePage | null>;
  scanEmptyPages: boolean;
  continueAfterPage?: (page: BrowsePage, rows: number, pages: number) => boolean;
  isCurrent: () => boolean;
  isPageAcceptable?: (page: BrowsePage) => boolean;
}): Promise<BrowseNextPageScanResult> {
  const pages: BrowsePage[] = [];
  const entries: BrowseEntry[] = [];
  const maxPages = scanEmptyPages ? QUERY_SCAN_PAGE_BATCH : 1;
  for (let turn = 0; turn < maxPages; turn += 1) {
    if (!isCurrent()) return { pages, entries, stale: true, failed: false };
    const page = await loadPage(turn + 1 < maxPages);
    if (!isCurrent()) return { pages, entries, stale: true, failed: false };
    if (page === null) return { pages, entries, stale: false, failed: true };
    if (!isPageAcceptable(page)) return { pages, entries, stale: true, failed: false };
    pages.push(page);
    entries.push(...page.entries);
    if (!scanEmptyPages || page.completion === "complete") break;
    if (continueAfterPage ? !continueAfterPage(page, entries.length, pages.length) : page.entries.length > 0) break;
  }
  return { pages, entries, stale: false, failed: false };
}

export function useBrowseSourceOwner({
  controller,
  state,
  t,
  platform = "browser",
  showHidden = true
}: {
  controller: BrowseController;
  state: FileLibraryExperienceState;
  t: Translator;
  platform?: NodeJS.Platform | "browser";
  showHidden?: boolean;
}): BrowseSourceOwner {
  const visible = usePane()?.visible ?? true;
  useEffect(() => { void controller.workspace.setObservationActive?.(visible); }, [controller.workspace, visible]);
  const locations = state.workspace.locations;
  const browse = state.workspace.browse;
  const target = admittedBrowseTarget(state.workspace);
  const sessionId = target?.location.kind === "ephemeral" ? target.location.browseSessionId : null;
  const currentPathRef = target?.pathRef ?? null;
  const targetKey = target === null
    ? null
    : `${sessionId ?? "managed"}:${target.pathRef.id}`;
  const canWatch = browse?.location.capabilities.canWatch === true;
  const [locationState, setLocationState] = useState<BrowseLocationState>(state.workspace.locationsLoaded ? "ready" : "idle");
  const [locationError, setLocationError] = useState(false);
  const [admissionError, setAdmissionError] = useState(false);
  const [admissionLoading, setAdmissionLoading] = useState(false);
  const admissionLoadingRef = useRef(false);
  const [enumerationState, setEnumerationState] = useState<BrowseEnumerationState>("idle");
  const [enumerationError, setEnumerationError] = useState(false);
  const [showLocationPicker, setShowLocationPicker] = useState(target === null);
  const [activePage, setActivePage] = useState<BrowsePage | null>(null);
  const [snapshot, setSnapshot] = useState(emptyBrowseSnapshot);
  const { entries, indexOf } = snapshot;
  const pageMerger = useRef<ReturnType<typeof createBrowsePageMerger> | null>(null);
  const clearEntries = useCallback(() => {
    pageMerger.current = null;
    setSnapshot(emptyBrowseSnapshot);
  }, []);
  const initialBrowseQuery = state.workspace.session.presentation.browseQuery ?? { text: null, entryKind: "all" as const };
  const [query, setQuery] = useState<BrowseQuerySpecV1>(
    () => initialBrowseQuery
  );
  const queryRef = useRef(query);
  const [{ ids: selectedIds, plain }, setSelection] = useState(() => ({ ids: new Set<string>(), plain: false }));
  const selectionRevision = useRef(0);
  const setSelectedIds = useCallback((update: SetStateAction<Set<string>>, plain = false) => {
    selectionRevision.current++;
    setSelection(({ ids }) => ({ ids: typeof update === "function" ? update(ids) : update, plain }));
  }, []);
  const checkSelectedRow = useCallback(() => {
    setSelection(current => current.plain ? { ...current, plain: false } : current);
  }, []);
  const [directorySelection, setDirectorySelection] = useState<(BrowseSelectionSnapshotInfo & {
    sessionId: string;
    pathRefId: string;
    queryKey: string;
    includeHidden: boolean;
    revision: number;
    excludedEntryIds: ReadonlySet<string>;
  }) | null>(null);
  const directorySelectionRef = useRef<typeof directorySelection>(null);
  directorySelectionRef.current = directorySelection;
  const [focusedId, publishFocus] = useState<string | null>(null);
  const { state: searchFocus, begin: beginSearch, pageSize: searchPageSize, observe: observeSearch, finish: stopSearch } = useBrowseSearchFocus();
  const setFocusedId = useCallback((id: string | null) => {
    stopSearch();
    publishFocus(id);
  }, [stopSearch]);
  const loadingPageRef = useRef<BrowsePage | null>(null);
  const [changeState, setChangeState] = useState<BrowseChangeState>("unavailable");
  const [changeError, setChangeError] = useState(false);
  const generationRef = useRef(0);
  const manualRefreshRef = useRef(0);
  const activeTargetKeyRef = useRef<string | null>(null);
  const [queryTargetKey, setQueryTargetKey] = useState<string | null>(null);
  const activeEnumerationKeyRef = useRef<string | null>(null);
  const consumedAdmissionPageRef = useRef<BrowsePage | null>(null);
  const activeChangeTargetKeyRef = useRef<string | null>(null);
  const filterSelectionRef = useRef<{
    target: string;
    query: BrowseQuerySpecV1;
    generation?: number;
    rows: BrowsePresentationEntry[];
  } | null>(null);
  const selectionAnchorRef = useRef<string | null>(null);
  const locationLoadStartedRef = useRef(false);
  const breadcrumbChainsRef = useRef<Map<string, readonly BrowseBreadcrumb[]>>(new Map());
  const breadcrumbSessionRef = useRef<string | null>(null);
  const snapshotRef = useRef(snapshot);
  const focusedIdRef = useRef(focusedId);
  const hasMoreRef = useRef(false);
  snapshotRef.current = snapshot;
  focusedIdRef.current = focusedId;
  hasMoreRef.current = activePage?.nextCursor !== undefined;

  const clearDirectorySelection = useCallback(() => {
    selectionRevision.current++;
    const previous = directorySelectionRef.current;
    directorySelectionRef.current = null;
    setDirectorySelection(null);
    if (previous && fileWorkspaceApi.browseSelectionSnapshotRelease) {
      void fileWorkspaceApi.browseSelectionSnapshotRelease({
        sessionId: previous.sessionId,
        snapshotId: previous.snapshotId
      }).catch(() => undefined);
    }
  }, []);

  // A snapshot includes visibility when it is created. Its count and opaque
  // membership cannot be reinterpreted after the hidden-file setting changes.
  const hiddenRef = useRef(showHidden);
  useLayoutEffect(() => {
    if (hiddenRef.current === showHidden) return;
    hiddenRef.current = showHidden;
    clearDirectorySelection();
    if (showHidden) return;
    const visible = (id: string) => {
      const index = indexOf(sessionId, id);
      return index >= 0 && !entries[index].isHidden;
    };
    setSelectedIds(current => new Set([...current].filter(visible)));
    if (selectionAnchorRef.current && !visible(selectionAnchorRef.current)) selectionAnchorRef.current = null;
    if (focusedIdRef.current && !visible(focusedIdRef.current)) setFocusedId(null);
  }, [clearDirectorySelection, entries, indexOf, sessionId, setFocusedId, setSelectedIds, showHidden]);
  useLayoutEffect(() => () => {
    selectionRevision.current++;
    const previous = directorySelectionRef.current;
    directorySelectionRef.current = null;
    if (previous) void fileWorkspaceApi.browseSelectionSnapshotRelease?.({
      sessionId: previous.sessionId, snapshotId: previous.snapshotId
    }).catch(() => undefined);
  }, []);

  const isExpectedBrowseTarget = useCallback((expectedTargetKey: string, expectedSessionId: string | null) => {
    if (activeTargetKeyRef.current !== expectedTargetKey) return false;
    const current = controller.workspace.getState().session.currentTarget;
    if (current?.kind !== "browse") return false;
    const currentSessionId = current.location.kind === "ephemeral"
      ? current.location.browseSessionId
      : null;
    const currentTargetKey = `${currentSessionId ?? "managed"}:${current.pathRef.id}`;
    return currentTargetKey === expectedTargetKey && currentSessionId === expectedSessionId;
  }, [controller.workspace]);

  useLayoutEffect(() => {
    // History temporarily withdraws the target while releasing its old page.
    // Keep the private chain until we know which session was admitted. The
    // public projection stays empty for the whole interval without a target.
    if (sessionId === null && state.workspace.restoringBrowse) return;
    if (breadcrumbSessionRef.current === sessionId) return;
    breadcrumbChainsRef.current.clear();
    breadcrumbSessionRef.current = sessionId;
  }, [sessionId, state.workspace.restoringBrowse]);

  const loadLocations = useCallback(async () => {
    setLocationState("loading");
    setLocationError(false);
    setAdmissionError(false);
    locationLoadStartedRef.current = true;
    try {
      const loaded = await controller.workspace.loadLocations();
      if (loaded === null) {
        setLocationState("failed");
        setLocationError(true);
        return;
      }
      setLocationState("ready");
    } catch {
      setLocationState("failed");
      setLocationError(true);
    }
  }, [controller.workspace]);

  useEffect(() => {
    if (state.mode !== "browse" || !visible || state.workspace.suspended) return;
    if (locations.length > 0) {
      setLocationState("ready");
      setLocationError(false);
      return;
    }
    if (locationState === "idle" && !locationLoadStartedRef.current) void loadLocations();
  }, [loadLocations, locationState, locations.length, state.mode, state.workspace.suspended, visible]);

  const openLocationPicker = useCallback(() => {
    setShowLocationPicker(true);
    setAdmissionError(false);
    if (locationState === "idle" && !locationLoadStartedRef.current) void loadLocations();
  }, [loadLocations, locationState]);

  const chooseFolder = useCallback(async () => {
    if (admissionLoadingRef.current) return false;
    const workspacePlatform = workspacePlatformForRuntime(platform);
    if (workspacePlatform === null) {
      setAdmissionError(true);
      return false;
    }

    admissionLoadingRef.current = true;
    setAdmissionLoading(true);
    setAdmissionError(false);
    setLocationError(false);
    try {
      const selected = await openFolderDialog({
        directory: true,
        multiple: false,
        title: t("browseChooseFolderTitle")
      });
      const selectedPath = Array.isArray(selected) ? selected[0] : selected;
      if (typeof selectedPath !== "string" || selectedPath.trim().length === 0) return false;

      const response = await controller.openBrowse({
        platform: workspacePlatform,
        routingHint: selectedPath,
        displayHint: displayNameFromRoutingHint(selectedPath)
      });
      if (response === null) {
        setAdmissionError(true);
        return false;
      }
      setShowLocationPicker(false);
      return true;
    } catch {
      setAdmissionError(true);
      return false;
    } finally {
      admissionLoadingRef.current = false;
      setAdmissionLoading(false);
    }
  }, [controller, platform, t]);

  /**
   * Re-admits a path the user explicitly picked from the Places projection.
   * This is the same user-intent admission as `chooseFolder`; it never creates
   * a Managed Library root, scan or index authorization.
   */
  const openKnownLocation = useCallback(async (path: string, displayName?: string) => {
    if (admissionLoadingRef.current) return { opened: false, error: "browse_open_busy" };
    const routingHint = path.trim();
    if (routingHint.length === 0) return { opened: false, error: "browse_directory_unavailable" };
    const workspacePlatform = workspacePlatformForRuntime(platform);
    if (workspacePlatform === null) {
      setAdmissionError(true);
      return { opened: false, error: "browse_platform_unavailable" };
    }

    admissionLoadingRef.current = true;
    setAdmissionLoading(true);
    setAdmissionError(false);
    setLocationError(false);
    try {
      const response = await controller.openBrowse({
        platform: workspacePlatform,
        routingHint,
        displayHint: displayName?.trim() || displayNameFromRoutingHint(routingHint)
      });
      if (response === null) {
        setAdmissionError(true);
        return { opened: false, error: "browse_directory_unavailable" };
      }
      setShowLocationPicker(false);
      return { opened: true, sessionId: response.sessionId };
    } catch (error) {
      setAdmissionError(true);
      return { opened: false, error: String(error) };
    } finally {
      admissionLoadingRef.current = false;
      setAdmissionLoading(false);
    }
  }, [controller, platform]);

  const activateLocation = useCallback(async (location: LocationDescriptor) => {
    if (!isActivatableLocation(location)) return false;
    if (admissionLoadingRef.current) return false;
    admissionLoadingRef.current = true;
    setAdmissionLoading(true);
    setLocationError(false);
    setAdmissionError(false);
    try {
      const response = await controller.browseLocation(location.ref);
      if (response === null) {
        setAdmissionError(true);
        return false;
      }
      setShowLocationPicker(false);
      return true;
    } catch {
      setAdmissionError(true);
      return false;
    } finally {
      admissionLoadingRef.current = false;
      setAdmissionLoading(false);
    }
  }, [controller]);

  const mergePage = useCallback((
    batch: BrowsePage | BrowseNextPageScanResult,
    generation: number,
    expectedTargetKey: string,
    expectedSessionId: string | null
  ) => {
    const pages = "pages" in batch ? batch.pages : [batch];
    const page = pages.at(-1);
    if (!page || (expectedSessionId !== null && pages.some(item => item.sessionId !== expectedSessionId))) return null;
    if (generationRef.current !== generation || !isExpectedBrowseTarget(expectedTargetKey, expectedSessionId)) return null;
    // Publish only after the target/generation checks. Never mutate the
    // deduplication state inside a replayable React state updater.
    pageMerger.current ??= createBrowsePageMerger();
    // A search continuation can already contain several provider pages.
    // Publish one immutable array, keeping the last real page as the cursor.
    const merged = pageMerger.current(batch.entries);
    setActivePage(page);
    if (merged.added.length) setSnapshot(merged);
    const pending = filterSelectionRef.current;
    // Filtered enumerations may yield empty cursor pages before the first hit.
    // Never add selections as the user later scrolls through additional pages.
    if (pending?.generation === generation && pending.target === expectedTargetKey &&
        (merged.added.length || !page.nextCursor)) {
      filterSelectionRef.current = null;
      const ids = filteredSelection(pending.rows, merged.added);
      const first = ids.values().next().value ?? null;
      setSelectedIds(ids);
      selectionAnchorRef.current = first;
      setFocusedId(first);
    }
    for (const observed of pages) {
      const located = observeSearch(observed, generation, showHidden);
      if (located) {
        setSelectedIds(new Set([located]));
        publishFocus(located);
        selectionAnchorRef.current = located;
      }
    }
    setEnumerationState(browseEnumerationStateForPage(page));
    setEnumerationError(false);
    return merged.added;
  }, [isExpectedBrowseTarget, observeSearch, setFocusedId, showHidden]);

  const recordNetworkBrowseResult = useCallback((expectedSessionId: string | null, availability: VolumeAvailability) => {
    // Bind the projection update to the currently admitted Browse session.
    // MountedLocationProjection separately rejects results from older panes
    // when a newer session for the same share has been opened.
    if (expectedSessionId === null
      || sessionId !== expectedSessionId
      || browse?.sessionId !== expectedSessionId) return;
    mountedLocations.recordNetworkBrowseSessionResult(expectedSessionId, availability);
  }, [browse?.sessionId, sessionId]);

  const recordNetworkBrowseFailure = useCallback((expectedSessionId: string | null, error: unknown) => {
    const availability = networkAvailabilityFromBrowseError(error);
    if (availability !== null) recordNetworkBrowseResult(expectedSessionId, availability);
  }, [recordNetworkBrowseResult]);

  const prepareEnumerationPublication = useCallback((admission?: BrowseOpenResponse) => {
    const generation = generationRef.current + 1;
    generationRef.current = generation;
    setEnumerationState("loading");
    setEnumerationError(false);
    setActivePage(null);
    clearEntries();
    setSelectedIds(new Set());
    clearDirectorySelection();
    publishFocus(null);
    beginSearch(generation, admission);
    selectionAnchorRef.current = null;
    return generation;
  }, [beginSearch, clearDirectorySelection, clearEntries]);

  const invalidateEnumerationRequests = useCallback(() => {
    stopSearch();
    generationRef.current += 1;
    manualRefreshRef.current += 1;
    clearDirectorySelection();
  }, [clearDirectorySelection, stopSearch]);

  const beginEnumeration = useCallback(async (
    pathRef: BrowsePathRef,
    expectedTargetKey: string,
    expectedQuery: BrowseQuerySpecV1,
    admission?: BrowseOpenResponse
  ) => {
    const generation = prepareEnumerationPublication(admission);
    const pending = filterSelectionRef.current;
    if (pending?.query === expectedQuery && pending.target === expectedTargetKey) {
      pending.generation = generation;
    } else {
      filterSelectionRef.current = null;
    }
    const expectedSessionId = sessionId;
    try {
      const page = await controller.workspace.startEnumeration(
        pathRef,
        `w2-04-${Date.now()}-${generation}`,
        BROWSE_PAGE_SIZE,
        expectedQuery
      );
      if (page === null) {
        if (generationRef.current === generation && isExpectedBrowseTarget(expectedTargetKey, expectedSessionId)) {
          setEnumerationState("failed");
          setEnumerationError(true);
        }
        return;
      }
      const published = mergePage(page, generation, expectedTargetKey, expectedSessionId);
      if (published && page.sessionId === expectedSessionId) {
        recordNetworkBrowseResult(expectedSessionId, "available");
      }
    } catch (error) {
      if (generationRef.current !== generation || !isExpectedBrowseTarget(expectedTargetKey, expectedSessionId)) return;
      setEnumerationState("failed");
      setEnumerationError(true);
      recordNetworkBrowseFailure(expectedSessionId, error);
    }
  }, [controller.workspace, isExpectedBrowseTarget, mergePage, prepareEnumerationPublication, recordNetworkBrowseFailure, recordNetworkBrowseResult, sessionId]);

  // Never paint a previous folder’s rows beneath a newly admitted path.
  useLayoutEffect(() => {
    if (queryTargetKey === targetKey) return;
    filterSelectionRef.current = null;
    setQueryTargetKey(targetKey);
    // Never leave rows or selection from a different target visible during admission failure.
    generationRef.current++;
    clearEntries(); setActivePage(null); setSelectedIds(new Set()); setFocusedId(null);
    clearDirectorySelection();
    setEnumerationState("idle");
    // An admitted target can also arrive from Places, search or navigation.
    // Close the picker only for a new target; opening it on this target stays local.
    if (targetKey !== null) {
      setShowLocationPicker(false);
      setAdmissionError(false);
    }
    activeTargetKeyRef.current = targetKey;
    activeEnumerationKeyRef.current = null;
    const restoredQuery = state.workspace.session.presentation.browseQuery ?? { text: null, entryKind: "all" as const };
    queryRef.current = restoredQuery;
    setQuery(restoredQuery);
    if (state.mode !== "browse" || targetKey === null || target === null || browse === null || sessionId === null) return;
    const rootBreadcrumb = createBrowseBreadcrumb(sessionId, browse.rootPathRef, browse.location.displayName);
    const rootKey = browseBreadcrumbKey(sessionId, browse.rootPathRef);
    if (!breadcrumbChainsRef.current.has(rootKey)) {
      breadcrumbChainsRef.current.set(rootKey, [rootBreadcrumb]);
    }
  }, [browse, clearDirectorySelection, clearEntries, queryTargetKey, sessionId, setFocusedId, state.mode, target, targetKey]);

  useEffect(() => {
    if (state.workspace.suspended) {
      // A suspended PaneHost may have canceled its in-flight enumeration.
      // Forget its key and invalidate late publications so visibility resume
      // starts a fresh request instead of treating the canceled one as active.
      activeEnumerationKeyRef.current = null;
      stopSearch();
      generationRef.current++;
      return;
    }
    // A retained pane keeps its live pages, opaque refs and selection while
    // hidden. Observation is paused separately; do not re-enumerate merely
    // because another pane or tab became active.
    if (!visible) return;
    if (state.mode !== "browse" || targetKey === null || target === null || browse === null || sessionId === null || currentPathRef === null) return;
    if (queryTargetKey !== targetKey) return;
    const enumerationKey = `${targetKey}:${JSON.stringify(query)}`;
    if (activeEnumerationKeyRef.current === enumerationKey) return;
    activeEnumerationKeyRef.current = enumerationKey;
    const initial = browse.initialPage;
    const admission = initial && consumedAdmissionPageRef.current !== initial && state.workspace.page === initial
      && currentPathRef.id === browse.rootPathRef.id ? browse : undefined;
    if (admission && initial) {
      consumedAdmissionPageRef.current = initial;
      if (!query.text && query.entryKind === "all" && !query.sort) {
        const generation = prepareEnumerationPublication(admission);
        if (mergePage(initial, generation, targetKey, sessionId)) {
          recordNetworkBrowseResult(sessionId, "available");
        }
        return;
      }
    }
    void beginEnumeration(currentPathRef, targetKey, query, admission);
  }, [beginEnumeration, browse, currentPathRef, mergePage, prepareEnumerationPublication, query, queryTargetKey, recordNetworkBrowseResult, sessionId, state.mode, state.workspace.page, state.workspace.suspended, stopSearch, target, targetKey, visible]);

  useEffect(() => {
    if (!visible) { activeChangeTargetKeyRef.current = null; return; }
    if (state.mode !== "browse" || targetKey === null || target === null || browse === null || sessionId === null || currentPathRef === null) {
      if (targetKey === null) {
        activeChangeTargetKeyRef.current = null;
        setChangeState("unavailable");
        setChangeError(false);
      }
      return;
    }
    if (activeChangeTargetKeyRef.current === targetKey) return;
    activeChangeTargetKeyRef.current = targetKey;
    setChangeError(false);
    if (!canWatch) {
      setChangeState("unavailable");
      return;
    }
    const existingChange = state.workspace.change;
    if (existingChange !== null
      && existingChange.sessionId === sessionId
      && existingChange.pathRef.id === currentPathRef.id) {
      setChangeState("watching");
      return;
    }
    setChangeState("starting");
    void controller.workspace.startChange(currentPathRef).then((response) => {
      if (activeChangeTargetKeyRef.current !== targetKey || activeTargetKeyRef.current !== targetKey) return;
      if (response === null) {
        setChangeState("failed");
        setChangeError(true);
        return;
      }
      setChangeState("watching");
    }).catch(() => {
      if (activeChangeTargetKeyRef.current !== targetKey || activeTargetKeyRef.current !== targetKey) return;
      setChangeState("failed");
      setChangeError(true);
    });
  }, [visible, browse, canWatch, controller.workspace, currentPathRef, sessionId, state.mode, state.workspace.change, target, targetKey]);

  useEffect(() => {
    if (targetKey !== null) return;
    activeTargetKeyRef.current = null;
    activeEnumerationKeyRef.current = null;
    activeChangeTargetKeyRef.current = null;
    setChangeState("unavailable");
    setChangeError(false);
    setActivePage(null);
    clearEntries();
    setSelectedIds(new Set());
    setFocusedId(null);
    setQuery({ text: null, entryKind: "all" });
    selectionAnchorRef.current = null;
    if (state.mode === "browse") setShowLocationPicker(true);
  }, [clearEntries, setFocusedId, state.mode, targetKey]);

  const beginChangeRefresh = useCallback(async (
    expectedTargetKey: string,
    expectedQuery: BrowseQuerySpecV1
  ) => {
    const generation = prepareEnumerationPublication();
    const expectedSessionId = sessionId;
    setChangeState("refreshing");
    try {
      const page = await controller.workspace.refreshChange(
        `w2-04-change-refresh-${Date.now()}-${generation}`,
        BROWSE_PAGE_SIZE,
        expectedQuery
      );
      if (page === null) {
        if (generationRef.current === generation && isExpectedBrowseTarget(expectedTargetKey, expectedSessionId)) {
          setEnumerationState("failed");
          setEnumerationError(true);
          setChangeState("failed");
          setChangeError(true);
        }
        return;
      }
      if (!mergePage(page, generation, expectedTargetKey, expectedSessionId)) return;
      if (page.sessionId === expectedSessionId) recordNetworkBrowseResult(expectedSessionId, "available");
      setChangeState("watching");
    } catch (error) {
      if (generationRef.current !== generation || !isExpectedBrowseTarget(expectedTargetKey, expectedSessionId)) return;
      setEnumerationState("failed");
      setEnumerationError(true);
      setChangeState("failed");
      setChangeError(true);
      // Change refresh performs a new directory enumeration. Only an
      // explicit access/permission result changes the mounted network state;
      // stale/canceled refreshes are ignored by the classifier.
      recordNetworkBrowseFailure(expectedSessionId, error);
    }
  }, [controller.workspace, isExpectedBrowseTarget, mergePage, prepareEnumerationPublication, recordNetworkBrowseFailure, recordNetworkBrowseResult, sessionId]);

  const refreshEnumeration = useCallback(async () => {
    if (currentPathRef === null || targetKey === null) return;
    stopSearch();
    const expectedTargetKey = targetKey;
    const expectedPathRef = currentPathRef;
    const refreshRequest = ++manualRefreshRef.current;
    const expectedGeneration = generationRef.current;
    const expectedQuery = JSON.stringify(query);
    const isCurrentRefresh = () => manualRefreshRef.current === refreshRequest
      && generationRef.current === expectedGeneration
      && isExpectedBrowseTarget(expectedTargetKey, sessionId)
      && JSON.stringify(queryRef.current) === expectedQuery;
    const monitor = state.workspace.change;
    const monitorMatchesTarget = monitor !== null
      && sessionId !== null
      && monitor.sessionId === sessionId
      && monitor.pathRef.id === expectedPathRef.id;
    if (!monitorMatchesTarget) {
      if (!canWatch) setChangeState("unavailable");
      await beginEnumeration(expectedPathRef, expectedTargetKey, query);
      return;
    }

    setChangeState("checking");
    setChangeError(false);
    try {
      const pending = await controller.workspace.readPendingChange();
      if (!isCurrentRefresh()) return;
      if (pending !== null) {
        await beginChangeRefresh(expectedTargetKey, query);
        return;
      }
      setChangeState("watching");
      await beginEnumeration(expectedPathRef, expectedTargetKey, query);
    } catch {
      if (!isCurrentRefresh()) return;
      setChangeState("failed");
      setChangeError(true);
      await beginEnumeration(expectedPathRef, expectedTargetKey, query);
    }
  }, [beginChangeRefresh, beginEnumeration, canWatch, controller.workspace, currentPathRef, isExpectedBrowseTarget, query, sessionId, state.workspace.change, stopSearch, targetKey]);

  // Check the native monitor after returning from Explorer/Finder. A quiet
  // monitor must preserve the loaded pages, scroll position and selection.
  const focusMonitorId = state.workspace.change?.monitorId;
  useEffect(() => {
    if (!visible || !focusMonitorId || !targetKey || !sessionId || !canWatch
      || state.workspace.suspended || changeState !== "watching" || enumerationState === "loading") return;
    let active = true;
    let checking = false;
    const onFocus = async () => {
      if (checking || document.hidden) return;
      checking = true;
      const generation = generationRef.current;
      const request = manualRefreshRef.current;
      const current = () => active && generation === generationRef.current
        && request === manualRefreshRef.current && isExpectedBrowseTarget(targetKey, sessionId)
        && controller.workspace.getState().change?.monitorId === focusMonitorId;
      try {
        const pending = await controller.workspace.readPendingChange();
        if (pending?.monitorId === focusMonitorId && current()) {
          await beginChangeRefresh(targetKey, queryRef.current);
        }
      } catch {
        if (current()) {
          setChangeState("failed");
          setChangeError(true);
        }
      } finally {
        checking = false;
      }
    };
    window.addEventListener("focus", onFocus);
    return () => {
      active = false;
      window.removeEventListener("focus", onFocus);
    };
  }, [beginChangeRefresh, canWatch, changeState, controller.workspace, enumerationState, focusMonitorId, isExpectedBrowseTarget, sessionId, state.workspace.suspended, targetKey, visible]);

  const isQueryActive = (query.text?.trim().length ?? 0) > 0 || query.entryKind !== "all" || query.sort !== undefined;

  const loadNextPageEntries = useCallback(async (
    scanEmptyQueryPages = isQueryActive
  ): Promise<readonly BrowsePresentationEntry[]> => {
    if (activePage?.nextCursor === undefined || enumerationState === "loading" || enumerationState === "loading_more") return [];
    const generation = generationRef.current;
    const expectedTargetKey = targetKey;
    const expectedEnumerationId = activePage.enumerationId;
    const expectedSessionId = activePage.sessionId;
    if (expectedTargetKey === null || loadingPageRef.current === activePage) return [];
    let locateSize = searchPageSize(generation);
    if (searchFocus === "pending" && !locateSize) {
      stopSearch("limit");
      return [];
    }
    loadingPageRef.current = activePage;
    setEnumerationState("loading_more");
    try {
      // Sorted and filtered results grow just like an ordinary listing.
      // Keep the dedicated search-focus budget and manual resume size intact.
      const ordinaryPageSize = searchFocus === null
        ? nextBrowsePageSize(snapshotRef.current.entries.length)
        : BROWSE_PAGE_SIZE;
      const scan = await scanNextBrowsePages({
        loadPage: (moreInBatch) => controller.workspace.nextPage(locateSize || ordinaryPageSize, {
          expectedEnumerationId,
          deferEmptyProgress: moreInBatch && query.sort !== undefined
        }),
        scanEmptyPages: !!locateSize || scanEmptyQueryPages,
        continueAfterPage: locateSize ? (page, rows, pages) => {
          locateSize = searchPageSize(generation, rows, pages);
          return page.searchFocus?.state === "pending" && !!page.nextCursor && locateSize > 0;
        } : undefined,
        isCurrent: () => generationRef.current === generation
          && isExpectedBrowseTarget(expectedTargetKey, expectedSessionId),
        isPageAcceptable: (page) => page.enumerationId === expectedEnumerationId
          && page.sessionId === expectedSessionId
      });
      if (scan.stale) return [];
      if (scan.failed) {
        setEnumerationState("failed");
        setEnumerationError(true);
        return [];
      }
      const added = mergePage(scan, generation, expectedTargetKey, expectedSessionId);
      if (!added) return [];
      recordNetworkBrowseResult(expectedSessionId, "available");
      return added;
    } catch (error) {
      if (generationRef.current === generation && isExpectedBrowseTarget(expectedTargetKey, expectedSessionId)) {
        setEnumerationState("failed");
        setEnumerationError(true);
      }
      // Rejected page reads can carry explicit remote disconnect or
      // authentication errors. scan.stale / a null page never reaches this
      // branch, so expired cursors and cancellations cannot poison SMB state.
      if (generationRef.current === generation && isExpectedBrowseTarget(expectedTargetKey, expectedSessionId)) {
        recordNetworkBrowseFailure(expectedSessionId, error);
      }
      return [];
    } finally {
      if (loadingPageRef.current === activePage) loadingPageRef.current = null;
    }
  }, [activePage, controller.workspace, enumerationState, isExpectedBrowseTarget, isQueryActive, mergePage, query.sort, recordNetworkBrowseFailure, recordNetworkBrowseResult, searchFocus, searchPageSize, sessionId, stopSearch, targetKey]);

  const loadNextPage = useCallback(async () => {
    await loadNextPageEntries(isQueryActive);
  }, [isQueryActive, loadNextPageEntries]);

  const loadNextQueryPage = useCallback(async () => {
    await loadNextPageEntries(true);
  }, [loadNextPageEntries]);

  const moveFocus = useCallback(async (direction: "previous" | "next") => {
    const current = snapshotRef.current;
    const currentEntries = current.entries;
    const currentId = focusedIdRef.current;
    const currentIndex = current.indexOf(sessionId, currentId);
    if (currentIndex < 0) return false;
    const step = direction === "next" ? 1 : -1;
    for (let i = currentIndex + step; i >= 0 && i < currentEntries.length; i += step) {
      const entry = currentEntries[i];
      if (showHidden || !entry.isHidden) {
        setFocusedId(entry.entryRef.entryId);
        return true;
      }
    }

    if (direction !== "next" || !hasMoreRef.current) return false;
    const expectedGeneration = generationRef.current;
    const expectedTargetKey = activeTargetKeyRef.current;
    const expectedFocusedId = currentId;
    const newlyLoaded = await loadNextPageEntries(isQueryActive);
    if (generationRef.current !== expectedGeneration
      || activeTargetKeyRef.current !== expectedTargetKey
      || focusedIdRef.current !== expectedFocusedId) {
      return false;
    }
    const next = newlyLoaded.find(entry => showHidden || !entry.isHidden)
      ?? snapshotRef.current.entries.slice(currentIndex + 1).find(entry => showHidden || !entry.isHidden);
    if (next === undefined || next.entryRef.browseSessionId !== sessionId) return false;
    setFocusedId(next.entryRef.entryId);
    return true;
  }, [isQueryActive, loadNextPageEntries, sessionId, setFocusedId, showHidden]);

  useEffect(() => {
    const continueScan = (searchFocus === "pending" || (isQueryActive && entries.length === 0))
      && enumerationState === "partial"
      && activePage?.nextCursor !== undefined;
    if (!visible || state.mode !== "browse") {
      if (searchFocus === "pending") stopSearch();
      return;
    }
    if (!continueScan) return;

    let timer: number | null = window.setTimeout(() => {
      timer = null;
      void loadNextQueryPage();
    }, 0);
    return () => {
      if (timer !== null) window.clearTimeout(timer);
    };
  }, [visible, activePage?.nextCursor, entries.length, enumerationState, isQueryActive, loadNextQueryPage, searchFocus, state.mode, stopSearch]);

  const navigateInto = useCallback((entry: BrowsePresentationEntry, from?: BrowseBreadcrumb) => {
    if (entry.entryKind !== "directory" || entry.pathRef === undefined || target === null || sessionId === null) return false;
    const currentPath = currentPathRef ?? browse?.rootPathRef;
    if (currentPath === undefined || browse === null) return false;
    if (from !== undefined && from.sessionId !== sessionId) return false;

    // A column view can activate a folder from an ancestor column. That folder
    // is a child of *that* ancestor, not of the current directory, so the new
    // chain is rebuilt from the ancestor's own chain; otherwise the breadcrumb
    // would show a path that does not exist.
    const anchorPath = from?.pathRef ?? currentPath;
    const anchorChain = browseBreadcrumbChainForPath(
      breadcrumbChainsRef.current,
      sessionId,
      anchorPath
    ) ?? (from === undefined
      ? [createBrowseBreadcrumb(
        sessionId,
        anchorPath,
        anchorPath.id === browse.rootPathRef.id ? browse.location.displayName : t("browseCurrentFolder")
      )]
      : [from]);
    const anchorIndex = from === undefined
      ? anchorChain.length - 1
      : anchorChain.findIndex((item) => item.sessionId === from.sessionId && item.pathRef.id === from.pathRef.id);
    const baseChain = anchorIndex >= 0 ? anchorChain.slice(0, anchorIndex + 1) : anchorChain;

    const childBreadcrumb = createBrowseBreadcrumb(sessionId, entry.pathRef, entry.displayName);
    breadcrumbChainsRef.current.set(
      browseBreadcrumbKey(sessionId, entry.pathRef),
      appendBrowseBreadcrumb(baseChain, childBreadcrumb)
    );
    return controller.navigate({
      kind: "browse",
      location: target.location,
      pathRef: entry.pathRef
    });
  }, [browse, controller, currentPathRef, sessionId, t, target]);

  const breadcrumbs = useMemo(() => {
    if (target === null || sessionId === null || browse === null) return [];
    const projected = browseBreadcrumbChainForPath(
      breadcrumbChainsRef.current,
      sessionId,
      target.pathRef
    );
    if (projected !== null) return projected;
    return [createBrowseBreadcrumb(
      sessionId,
      target.pathRef,
      target.pathRef.id === browse.rootPathRef.id ? browse.location.displayName : t("browseCurrentFolder")
    )];
  }, [browse, sessionId, t, target]);

  const navigateToBreadcrumb = useCallback((breadcrumb: BrowseBreadcrumb) => {
    if (target === null || sessionId === null || breadcrumb.sessionId !== sessionId) return false;
    const chain = browseBreadcrumbChainForPath(
      breadcrumbChainsRef.current,
      sessionId,
      breadcrumb.pathRef
    );
    if (chain === null || !chain.some((item) =>
      item.sessionId === breadcrumb.sessionId && item.pathRef.id === breadcrumb.pathRef.id
    )) return false;
    breadcrumbChainsRef.current.set(
      browseBreadcrumbKey(sessionId, breadcrumb.pathRef),
      chain.slice(0, chain.findIndex((item) => item.pathRef.id === breadcrumb.pathRef.id) + 1)
    );
    return controller.navigate({ kind: "browse", location: target.location, pathRef: breadcrumb.pathRef });
  }, [controller, sessionId, target]);

  const selectEntry = useCallback((entryId: string, intent: BrowseSelectionIntent) => {
    const index = indexOf(sessionId, entryId);
    if (index < 0 || (!showHidden && entries[index].isHidden)) return;
    if (directorySelection && intent === "toggle") {
      selectionRevision.current++;
      setDirectorySelection((current) => {
        if (!current || current.snapshotId !== directorySelection.snapshotId) return current;
        const excludedEntryIds = new Set(current.excludedEntryIds);
        if (excludedEntryIds.has(entryId)) excludedEntryIds.delete(entryId);
        else excludedEntryIds.add(entryId);
        const next = { ...current, revision: current.revision + 1, excludedEntryIds };
        directorySelectionRef.current = next;
        return next;
      });
      setFocusedId(entryId);
      return;
    }
    if (directorySelection) clearDirectorySelection();
    setSelectedIds((current) => {
      if (intent === "replace") return new Set([entryId]);
      if (intent === "toggle") {
        const next = new Set(current);
        if (next.has(entryId)) next.delete(entryId);
        else next.add(entryId);
        return next;
      }
      const anchor = selectionAnchorRef.current;
      const anchorIndex = anchor === null ? index : indexOf(sessionId, anchor);
      if (anchorIndex < 0) return new Set([entryId]);
      return new Set(entries.slice(Math.min(anchorIndex, index), Math.max(anchorIndex, index) + 1)
        .filter(entry => entry.entryRef.browseSessionId === sessionId && (showHidden || !entry.isHidden))
        .map(entry => entry.entryRef.entryId));
    }, intent === "replace");
    setFocusedId(entryId);
    if (intent !== "range") selectionAnchorRef.current = entryId;
  }, [clearDirectorySelection, directorySelection, entries, indexOf, sessionId, setFocusedId, showHidden]);

  const currentPageIds = useMemo(
    () => (activePage?.entries ?? [])
      .filter((entry) => showHidden || !entry.isHidden)
      .map((entry) => entry.ref.entryId),
    [activePage, showHidden]
  );

  const selectAllLoaded = useCallback(() => {
    if (sessionId === null) return;
    clearDirectorySelection();
    const loaded = entries
      .filter((entry) => entry.entryRef.browseSessionId === sessionId && (showHidden || !entry.isHidden))
      .map((entry) => entry.entryRef.entryId);
    setSelectedIds(new Set(loaded));
    setFocusedId(loaded[0] ?? null);
    selectionAnchorRef.current = loaded[0] ?? null;
  }, [clearDirectorySelection, entries, sessionId, setFocusedId, showHidden]);

  const selectCurrentPage = useCallback(() => {
    if (sessionId === null) return;
    clearDirectorySelection();
    const page = currentPageIds.filter((entryId) => {
      const index = indexOf(sessionId, entryId);
      return index >= 0 && (showHidden || !entries[index].isHidden);
    });
    setSelectedIds(new Set(page));
    setFocusedId(page[0] ?? null);
    selectionAnchorRef.current = page[0] ?? null;
  }, [clearDirectorySelection, currentPageIds, entries, indexOf, sessionId, setFocusedId, showHidden]);

  const selectAllDirectory = useCallback(() => {
    if (!sessionId || !currentPathRef) return;
    stopSearch();
    if (!fileWorkspaceApi.browseSelectionSnapshotCreate) {
      useAppStore.getState().showError(t("browseSelectionSnapshotFailed").replace("{error}", "browse_selection_snapshot_unavailable"));
      return;
    }
    const expectedSessionId = sessionId;
    const expectedPathRefId = currentPathRef.id;
    const expectedQuery = query;
    const expectedQueryKey = JSON.stringify(query);
    const expectedHidden = showHidden;
    const expectedGeneration = generationRef.current;
    const expectedTargetKey = targetKey;
    void (async () => {
      clearDirectorySelection();
      const revision = selectionRevision.current;
      const isCurrent = () => selectionRevision.current === revision && generationRef.current === expectedGeneration
        && expectedTargetKey !== null && queryTargetKey === expectedTargetKey
        && isExpectedBrowseTarget(expectedTargetKey, expectedSessionId)
        && JSON.stringify(queryRef.current) === expectedQueryKey && hiddenRef.current === expectedHidden;
      try {
        const snapshot = await fileWorkspaceApi.browseSelectionSnapshotCreate!({
          sessionId: expectedSessionId,
          pathRef: { id: expectedPathRefId },
          query: expectedQuery,
          includeHidden: expectedHidden
        });
        if (!isCurrent()) {
          await fileWorkspaceApi.browseSelectionSnapshotRelease?.({ sessionId: expectedSessionId, snapshotId: snapshot.snapshotId });
          return;
        }
        const next = {
          ...snapshot,
          sessionId: expectedSessionId,
          pathRefId: expectedPathRefId,
          queryKey: expectedQueryKey,
          includeHidden: expectedHidden,
          revision: 0,
          excludedEntryIds: new Set<string>()
        };
        directorySelectionRef.current = next;
        setDirectorySelection(next);
        setSelectedIds(new Set());
        const first = entries.find(entry => expectedHidden || !entry.isHidden)?.entryRef.entryId ?? null;
        setFocusedId(first);
        selectionAnchorRef.current = first;
      } catch (error) {
        if (!isCurrent()) return;
        useAppStore.getState().showError(t("browseSelectionSnapshotFailed").replace("{error}", String(error)));
      }
    })();
  }, [clearDirectorySelection, currentPathRef, entries, isExpectedBrowseTarget, query, queryTargetKey, sessionId, setFocusedId, showHidden, stopSearch, t, targetKey]);

  const clearSelection = useCallback(() => {
    filterSelectionRef.current = null;
    clearDirectorySelection();
    setSelectedIds(new Set());
    setFocusedId(null);
    selectionAnchorRef.current = null;
  }, [clearDirectorySelection, setFocusedId]);

  const invertSelection = useCallback(() => {
    if (sessionId === null) return;
    const loadedIds = entries
      .filter((entry) => entry.entryRef.browseSessionId === sessionId && (showHidden || !entry.isHidden))
      .map((entry) => entry.entryRef.entryId);
    const visibleSelectedIds = directorySelection
      ? new Set(entries.filter((entry) => !directorySelection.excludedEntryIds.has(entry.entryRef.entryId)).map((entry) => entry.entryRef.entryId))
      : selectedIds;
    const next = invertLoadedSelection(loadedIds, visibleSelectedIds);
    clearDirectorySelection();
    setSelectedIds(next);
    setFocusedId(next.values().next().value ?? null);
    selectionAnchorRef.current = next.values().next().value ?? null;
  }, [clearDirectorySelection, directorySelection, entries, selectedIds, sessionId, setFocusedId, showHidden]);

  const collection = useMemo(
    () => activePage === null ? null : adaptBrowsePageCollection(activePage),
    [activePage]
  );
  const { ids: projectedSelectedIds, refs: selectedEntryRefs, selectedEntries } = useMemo(
    () => projectBrowseSelection(snapshot, sessionId, selectedIds, directorySelection),
    [directorySelection, selectedIds, sessionId, snapshot]
  );

  useEffect(() => {
    if (enumerationState === "failed" && filterSelectionRef.current?.generation === generationRef.current) {
      filterSelectionRef.current = null;
    }
  }, [enumerationState]);

  const rememberFilterSelection = useCallback((next: BrowseQuerySpecV1) => {
    const previous = filterSelectionRef.current;
    const rows = previous && previous.target === targetKey ? previous.rows
      : selectedIds.size && !directorySelection
        ? entries.filter(row => selectedIds.has(row.entryRef.entryId) && (showHidden || !row.isHidden))
        : [];
    filterSelectionRef.current = targetKey && rows.length ? { target: targetKey, rows, query: next } : null;
  }, [directorySelection, entries, selectedIds, showHidden, targetKey]);

  const updateFilter = useCallback((patch: Partial<Pick<BrowseQuerySpecV1, "text" | "entryKind">>) => {
    const next = { ...queryRef.current, ...patch };
    if (next.text === queryRef.current.text && next.entryKind === queryRef.current.entryKind) return;
    rememberFilterSelection(next);
    invalidateEnumerationRequests();
    queryRef.current = next;
    setQuery(next);
    controller.setBrowseQuery(next);
  }, [controller, invalidateEnumerationRequests, rememberFilterSelection]);
  const setQueryText = useCallback((text: string) => updateFilter({ text: text || null }), [updateFilter]);
  const setQueryEntryKind = useCallback((entryKind: BrowseQueryEntryKind) => updateFilter({ entryKind }), [updateFilter]);

  const setSort = useCallback((sort: BrowseQuerySpecV1["sort"]) => {
    const next = { ...queryRef.current, sort };
    if (JSON.stringify(next) === JSON.stringify(queryRef.current)) return;
    invalidateEnumerationRequests();
    filterSelectionRef.current = null;
    queryRef.current = next; setQuery(next); controller.setBrowseQuery(next);
  }, [controller, invalidateEnumerationRequests]);
  const selectIds = useCallback((ids: readonly string[], intent: "replace" | "add" = "replace") => {
    stopSearch();
    const matching = ids.filter((id) => {
      const index = indexOf(sessionId, id);
      return index >= 0 && (showHidden || !entries[index].isHidden);
    });
    if (directorySelection && intent === "add") {
      if (!matching.length) return;
      selectionRevision.current++;
      setDirectorySelection((current) => {
        if (!current || current.snapshotId !== directorySelection.snapshotId) return current;
        const excludedEntryIds = new Set(current.excludedEntryIds);
        matching.forEach((id) => excludedEntryIds.delete(id));
        const next = { ...current, revision: current.revision + 1, excludedEntryIds };
        directorySelectionRef.current = next;
        return next;
      });
      return;
    }
    if (directorySelection) clearDirectorySelection();
    setSelectedIds((current) => mergeMarqueeSelection(current, matching, intent === "add"));
    const focusId = matching.at(-1) ?? null;
    if (focusId !== null) setFocusedId(focusId);
    if (matching.length) selectionAnchorRef.current = matching[0];
  }, [clearDirectorySelection, directorySelection, entries, indexOf, sessionId, setFocusedId, showHidden, stopSearch]);

  const focusedIndex = indexOf(sessionId, focusedId);
  return {
    locations,
    locationState,
    locationError,
    admissionError,
    admissionLoading,
    enumerationState,
    enumerationError,
    showLocationPicker: showLocationPicker || target === null,
    browse,
    target,
    sessionId,
    currentPathRef,
    breadcrumbs,
    entries,
    visibleEntries: showHidden ? entries : snapshot.nonHidden,
    visibleFocusedIndex: showHidden ? focusedIndex : snapshot.visibleIndex(focusedIndex),
    selectedEntries,
    collection,
    query,
    queryText: query.text ?? "",
    queryEntryKind: query.entryKind,
    isQueryActive,
    browseSortAvailable: true,
    skippedEntries: activePage?.skippedEntries ?? 0,
    setSort,
    selectIds,
    completion: activePage?.completion ?? null,
    knownCount: activePage?.completion === "complete" && typeof activePage.knownCount === "number" ? activePage.knownCount : null,
    hasMore: activePage?.nextCursor !== undefined,
    loadedCount: entries.length,
    currentPageCount: currentPageIds.length,
    currentPageIds,
    selectedIds: projectedSelectedIds,
    checkSelectedRow: plain && !directorySelection ? checkSelectedRow : undefined,
    selectedEntryRefs,
    directorySelection,
    focusedId,
    searchFocus: enumerationError ? null : searchFocus,
    selectedCount: directorySelection
      ? Math.max(0, directorySelection.count - directorySelection.excludedEntryIds.size)
      : selectedIds.size,
    pendingChange: state.workspace.pendingChange,
    canWatch,
    changeState,
    changeError,
    loadLocations,
    openLocationPicker,
    chooseFolder,
    openKnownLocation,
    activateLocation,
    refreshEnumeration,
    loadNextPage,
    navigateInto,
    navigateToBreadcrumb,
    selectEntry,
    selectAllLoaded,
    selectCurrentPage,
    selectAllDirectory,
    invertSelection,
    clearSelection,
    setFocusedId,
    moveFocus,
    setQueryText,
    setQueryEntryKind
  } satisfies BrowseSourceOwner;
}

/** One append-only position index per pane and enumeration. The same index
 * deduplicates opaque refs and resolves selection without scanning old pages. */
export function createBrowsePageMerger() {
  const positions = new Map<string, Map<string, number>>();
  const append = createBrowseRows();
  let snapshot = emptyBrowseSnapshot;
  return (incoming: readonly BrowseEntry[]) => {
    const added: BrowsePresentationEntry[] = [];
    try {
      for (const entry of incoming) {
        const { browseSessionId, entryId } = entry.ref;
        let ids = positions.get(browseSessionId);
        if (!ids) {
          ids = new Map();
          positions.set(browseSessionId, ids);
        }
        if (ids.has(entryId)) continue;
        const row = adaptBrowseEntry(entry);
        ids.set(entryId, snapshot.entries.length + added.length);
        added.push(row);
      }
      if (added.length) snapshot = browseEntrySnapshot(append(added), positions);
    } catch (error) {
      // A failed page must not reserve positions that a retry could reuse.
      for (const { entryRef } of added) {
        positions.get(entryRef.browseSessionId)?.delete(entryRef.entryId);
      }
      throw error;
    }
    return { ...snapshot, added };
  };
}

export function isActivatableLocation(location: LocationDescriptor) {
  return location.availability === "available" && location.capabilities.canBrowse;
}

export function workspacePlatformForRuntime(platform: NodeJS.Platform | "browser"): WorkspacePlatform | null {
  if (platform === "win32") return "windows";
  if (platform === "darwin") return "macos";
  return null;
}

export function displayNameFromRoutingHint(routingHint: string) {
  const normalized = routingHint.replace(/[\\/]+$/, "");
  const segments = normalized.split(/[\\/]/).filter(Boolean);
  return segments.at(-1) ?? normalized;
}

export function locationAvailabilityLabel(availability: LocationAvailability, t: Translator) {
  switch (availability) {
    case "available": return t("browseLocationReady");
    case "permission_denied": return t("browseLocationPermission");
    case "offline": return t("browseLocationOffline");
    case "disconnected": return t("browseLocationDisconnected");
    case "authentication_required": return t("browseLocationAuthentication");
    case "not_found": return t("browseLocationNotFound");
    case "unknown": return t("browseLocationUnknown");
    default: return t("browseLocationUnavailable");
  }
}

export function locationRefSessionId(ref: LocationRef) {
  return ref.kind === "ephemeral" ? ref.browseSessionId : null;
}
