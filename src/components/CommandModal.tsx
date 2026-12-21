import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState, type RefObject } from "react";
import type * as React from "react";
import { Activity, Brush, ChevronRight, Clock3, CornerDownLeft, Edit3, File as FileIcon, Folder, FolderSearch, House, Radar, Search, Settings, SlidersHorizontal, Sparkles, Trash2, X, Zap } from "lucide-react";
import { useAppearance } from "../appearance/preferences";
import { motion, useReducedMotion } from "motion/react";
import { searchRuntimeApi } from "../api/searchRuntimeApi";
import type { SearchWindowSnapshot } from "../api/types";
import type { GlobalIndexStatus, GlobalSearchFilters, GlobalSearchResponse, GlobalSearchResult, GlobalSearchSourceHealth } from "../types/domain";
import type { Translator, View } from "../types/ui";
import { formatCount } from "../i18n";
import { globalIndexStatusText } from "../utils/globalIndexStatus";
import { cn, focusVisibleState, selectedFocusSurface } from "../utils/tw";
import { compactPath, formatDisplayPath, readableError } from "../utils/viewHelpers";
import { IconButton } from "./ui/Button";
import { StateBlock } from "./ui/Notice";
import { quietText } from "./ui/surfaces";
import { ModalPortal } from "./modal/ModalPortal";
import { createCommandRegistry, executeSpotlightCommand, queryCommandRegistry, requestSettingsSection, type SpotlightCommand } from "./spotlight/commandRegistry";
import { completedSpotlightComposition, committedSpotlightInput } from "./spotlight/spotlightComposition";
import { groupSpotlightResults, mergeSpotlightResults, type SpotlightResult } from "./spotlight/spotlightModel";
import { globalSearchFeedback } from "./spotlight/globalSearchFeedback";
import { AdvancedSearchFilters } from "./spotlight/AdvancedSearchFilters";
import { SpotlightQueryController } from "./spotlight/spotlightQueryController";
import { settingsTargetForSection, type SearchSettingsTarget } from "../utils/searchNavigation";

const tauriApi = searchRuntimeApi;
const SmartFolders = lazy(() => import("./spotlight/SmartFolders"));

const keyBadge =
  "flex items-center justify-center rounded border border-[var(--zc-divider)] bg-[var(--zc-surface-subtle)] px-1.5 py-0.5 font-mono text-[10px] font-medium text-[var(--zc-text-tertiary)] shadow-sm";
const commandShellBase =
  "w-full overflow-hidden border border-[var(--zc-border-strong)] bg-[var(--zc-surface-overlay)] text-[var(--zc-text-primary)] shadow-[var(--zc-shadow-spotlight)]";
const commandShellCollapsed =
  "h-16 w-full max-w-[720px] rounded-full";
const commandShellExpanded =
  "rounded-2xl";
const commandShellDialogWidth = "max-w-[560px]";
const commandShellStandaloneExpanded = "w-full max-w-[720px]";

const commandInputRowBase =
  "relative flex h-12 min-h-12 items-center gap-[9px] border-b border-[var(--zc-divider)] px-3.5 transition-colors";
const commandInputRowCollapsed =
  "relative flex h-16 min-h-16 items-center gap-3 border-b-0 px-4 transition-colors";

const commandSearchIcon =
  "grid h-5 w-5 shrink-0 place-items-center text-[var(--zc-text-tertiary)]";

const commandInput =
  "command-input h-full min-w-0 flex-1 bg-transparent text-sm text-[var(--zc-text-primary)] outline-none placeholder:text-[var(--zc-text-tertiary)] focus:outline-none focus-visible:outline-none";

const commandResultsShell = "grid min-h-0 gap-0";
const commandResultsBody = "max-h-[50vh] overflow-y-auto p-2";
const commandResultsHeader = "flex items-center justify-between px-3 py-2 text-xs font-semibold text-[var(--zc-text-tertiary)]";

const commandResultsList = "flex flex-col gap-0.5";
const commandResultItemBase =
  cn("zc-spot-item grid w-full grid-cols-[28px_minmax(0,1fr)_auto] items-center gap-3 rounded-[var(--zc-radius-control)] px-3 py-2 text-left transition-[background,box-shadow] duration-[var(--zc-duration-fast)]", focusVisibleState);
const commandResultItemActive =
  selectedFocusSurface;
const commandResultItemInactive =
  "hover:bg-[var(--zc-surface-hover)]";

const commandFileIcon =
  "flex shrink-0 items-center justify-center w-7 h-7 rounded-md";
const commandFileName = "truncate text-[13px] font-medium text-[var(--zc-text-primary)] transition-colors";
const commandFileMeta = "truncate text-[11.5px] text-[var(--zc-text-tertiary)]";

const commandFooter =
  "zc-spot-foot flex items-center justify-between border-t border-[var(--zc-divider)] bg-[var(--zc-surface-subtle)] px-4 py-2 text-[11px] text-[var(--zc-text-tertiary)]";
const shortcutHints = "flex min-w-0 flex-wrap items-center justify-end gap-x-2 gap-y-1";
const shortcutHint = "inline-flex min-w-0 items-center gap-1 whitespace-nowrap";
const shortcutHintLabel = "hidden max-w-24 truncate text-[var(--zc-text-secondary)] sm:inline";
const highlightMark =
  "bg-transparent font-semibold text-[var(--zc-primary-text)]";
const commandIdleGroups = "grid gap-3 px-2 py-2";
const commandIdleGroup = "grid gap-1 border-b border-[var(--zc-divider)] pb-3 last:border-b-0 last:pb-0";
const commandIdleAction = cn("flex min-h-[34px] items-center gap-2.5 rounded-[var(--zc-radius-control)] px-2 text-left text-[12.5px] text-[var(--zc-text-primary)] transition-colors hover:bg-[var(--zc-surface-hover)] focus-visible:bg-[var(--zc-surface-selected)]", focusVisibleState);
const commandBackgroundStatus = "flex min-h-9 items-center gap-2 border-t border-[var(--zc-divider)] bg-[var(--zc-surface-subtle)] px-4 text-xs text-[var(--zc-text-secondary)]";
const SEARCH_RESULT_LIMIT = 80;
type ResultPage = Pick<GlobalSearchResponse, "continuationId" | "nextOffset" | "nextCursor" | "exactTotal" | "windowFull"> & {
  intent: string; complete: boolean;
};
interface PageStart { offset: number; cursor: string | null }
const firstPage: PageStart[] = [{ offset: 0, cursor: null }];

function usableSources(health: GlobalSearchSourceHealth[]) {
  return health.filter(source => source.enabled && source.authorized !== false && source.status !== "authorization_required" && source.status !== "permission_required");
}
const standaloneSearchWindowCollapsedHeight = 160;
const standaloneSearchWindowExpandedHeight = 660;

export function findSpotlightSettingsRestoreTarget(requestedSection: string | null, fallback: HTMLElement | null = null) {
  if (!requestedSection) return fallback;
  const sectionId = requestedSection === "settings-search-scope" ? "settings-search" : requestedSection;
  return document.querySelector<HTMLElement>(`#${sectionId} [data-settings-section-heading]`)
    ?? document.querySelector<HTMLElement>(`#${sectionId}`)
    ?? fallback;
}

export function filesForCurrentQuery<T>(currentQuery: string, resultQuery: string, files: T[]) {
  return currentQuery === resultQuery ? files : [];
}

export async function activateCommandNavigation({
  standalone,
  windowSnapshot,
  view,
  fileId,
  settingsTarget,
  setView,
  setSelectedFileId,
  activateFileLibraryFile,
  onClose,
  activateSearchResult = tauriApi.activateSearchResult,
  onStandaloneActivationStateChange
}: {
  standalone: boolean;
  windowSnapshot?: SearchWindowSnapshot | null;
  view: View;
  fileId: string | null;
  settingsTarget?: SearchSettingsTarget | null;
  setView: (view: View) => void;
  setSelectedFileId: (id: string) => void;
  activateFileLibraryFile?: (id: string) => void;
  onClose: () => void;
  onStandaloneActivationStateChange?: (pending: boolean) => void;
  activateSearchResult?: (
    view: View,
    fileId: string | null,
    snapshot?: Pick<SearchWindowSnapshot, "sessionId" | "revision">,
    settingsTarget?: SearchSettingsTarget | null
  ) => Promise<void>;
}) {
  if (standalone) {
    onStandaloneActivationStateChange?.(true);
    try {
      if (settingsTarget) {
        await activateSearchResult(view, fileId, windowSnapshot ?? undefined, settingsTarget);
      } else {
        await activateSearchResult(view, fileId, windowSnapshot ?? undefined);
      }
    } finally {
      onStandaloneActivationStateChange?.(false);
    }
    return;
  }

  if (fileId) {
    setSelectedFileId(fileId);
    activateFileLibraryFile?.(fileId);
  }
  setView(view);
  onClose();
}

export function isSortingPreviewShortcut(
  event: Pick<KeyboardEvent, "key" | "ctrlKey" | "metaKey" | "altKey" | "shiftKey">
) {
  if (!event.ctrlKey && !event.metaKey) return false;
  if (event.altKey || event.shiftKey) return false;
  const key = event.key.toLowerCase();
  return key === "enter" || key === "p";
}

export type SpotlightRecentFileItem = {
  id: string;
  name: string;
  path: string;
  extension: string;
  managed?: boolean;
};

export function CommandModal({
  inputRef,
  setView,
  setSelectedFileId,
  activateFileLibraryFile,
  openGlobalEntry,
  onClose,
  platform,
  t,
  onError,
  standalone = false,
  continuation,
  restoreFocusRef,
  backgroundStatus,
  recentFiles,
  onOpenRecentFile,
  onRevealRecentFile,
  onOpenBatchRename,
  onFilterCurrentFolder
}: {
  onFilterCurrentFolder?: (text: string) => HTMLInputElement | null;
  inputRef: RefObject<HTMLInputElement | null>;
  setView: (view: View) => void;
  setSelectedFileId: (id: string) => void;
  activateFileLibraryFile?: (id: string) => void;
  openGlobalEntry?: (id: string, accept: () => boolean | Promise<boolean>) => Promise<boolean>;
  onClose: () => void;
  platform: NodeJS.Platform | "browser";
  t: Translator;
  onError?: (message: string) => void;
  standalone?: boolean;
  continuation?: import("../api/windowApi").SearchContinuation;
  restoreFocusRef?: React.RefObject<HTMLElement | null>;
  backgroundStatus?: {
    isRunning: boolean;
    currentRoot: string | null;
    pending: number;
  };
  recentFiles?: readonly SpotlightRecentFileItem[];
  onOpenRecentFile?: (file: SpotlightRecentFileItem) => void;
  onRevealRecentFile?: (file: SpotlightRecentFileItem) => void;
  onOpenBatchRename?: () => void;
}) {
  const [search, setSearch] = useState(continuation?.query ?? "");
  const [committedSearch, commitQuery] = useState(continuation?.query ?? "");
  const [smartOpen, setSmartOpen] = useState(false);
  const [filtersOpen, setFiltersOpen] = useState(false);
  const [filters, setFilters] = useState<GlobalSearchFilters>(() =>
    Object.fromEntries(Object.entries(continuation?.filters ?? {}).filter(([, value]) => value != null)));
  const [sources, setSources] = useState<GlobalSearchSourceHealth[]>([]);
  const [starts, setStarts] = useState(firstPage);
  const scan = useRef<{ cursor: string; deadline: number } | null>(null);
  const { offset, cursor } = starts[starts.length - 1];
  // A scan budget can expire before the first readable hit. Its cursor
  // advances even when the count of previously displayed rows is still zero.
  const isContinuation = starts.length > 1;
  const [page, setPage] = useState<ResultPage | null>(null);
  const [revisionChanged, setRevisionChanged] = useState(false);
  const filterCount = Object.keys(filters).length;
  const hasCriteria = filterCount > (filters.mode ? 1 : 0);
  const setCommittedSearch = useCallback((query: string) => {
    setStarts(firstPage);
    setRevisionChanged(false);
    commitQuery(query);
  }, []);
  const [globalResultState, setGlobalResultState] = useState<{ query: string; results: GlobalSearchResult[] }>({ query: "", results: [] });
  const [feedback, setFeedback] = useState<ReturnType<typeof globalSearchFeedback> | null>(null);
  const [queryState, setQueryState] = useState<"idle" | "pending" | "complete" | "partial" | "empty" | "failed" | "no_source">("idle");
  const [commandError, setCommandError] = useState("");
  const [globalIndexStatus, setGlobalIndexStatus] = useState<GlobalIndexStatus | null>(null);
  const [searchWindowSnapshot, setSearchWindowSnapshot] = useState<SearchWindowSnapshot | null>(null);
  const [revisionRefetchNonce, setRevisionRefetchNonce] = useState(0);
  const [activeIndex, setActiveIndex] = useState(0);
  const [isComposing, setIsComposing] = useState(false);
  const isComposingRef = useRef(false);
  const queryIntentRef = useRef(search);
  queryIntentRef.current = JSON.stringify([search, filters, offset, cursor]);
  const libraryActionRef = useRef(0);
  const [libraryActionPending, setLibraryActionPending] = useState(false);
  const libraryActionButtonRef = useRef<HTMLButtonElement | null>(null);
  useEffect(() => () => { libraryActionRef.current += 1; }, []);
  const standaloneActivationRef = useRef({ pending: 0, epoch: 0 });
  const trackStandaloneActivation = useCallback((pending: boolean) => {
    if (pending) {
      standaloneActivationRef.current.pending += 1;
      standaloneActivationRef.current.epoch += 1;
    } else {
      standaloneActivationRef.current.pending = Math.max(0, standaloneActivationRef.current.pending - 1);
    }
  }, []);
  const settingsCommandSectionRef = useRef<string | null>(null);
  const queryControllerRef = useRef(new SpotlightQueryController());
  const searchWindowSnapshotRef = useRef<SearchWindowSnapshot | null>(null);
  const motionMode = useAppearance(state => state.value.motion);
  const prefersReducedMotion = useReducedMotion() || motionMode !== "full";
  const trimmedSearch = search.trim();
  const hasQuery = Boolean(trimmedSearch) || hasCriteria;
  const searchableQuery = isComposing ? "" : trimmedSearch;
  const currentGlobalResults = filesForCurrentQuery(trimmedSearch, globalResultState.query, globalResultState.results);
  const commandRegistry = useMemo(
    () => createCommandRegistry(t, platform === "browser" ? "browser" : standalone ? "standalone" : "main"),
    [platform, standalone, t]
  );
  const commandResults = useMemo(
    () => filterCount || isContinuation ? [] : queryCommandRegistry(searchableQuery, commandRegistry),
    [commandRegistry, filterCount, isContinuation, searchableQuery]
  );
  const visibleResults = useMemo(
    () => mergeSpotlightResults(currentGlobalResults, commandResults),
    [commandResults, currentGlobalResults]
  );
  const resultGroups = useMemo(() => groupSpotlightResults(visibleResults, t), [t, visibleResults]);
  const showResults = !isComposing && hasQuery && visibleResults.length > 0;
  const activeResultId = showResults ? `command-result-${activeIndex}` : undefined;
  const statusTitle =
    feedback && queryState !== "pending" && queryState !== "failed" ? feedback.title :
    queryState === "pending"
      ? t("commandTypingTitle")
      : queryState === "no_source"
        ? t("globalSearchNoSourcesTitle")
      : queryState === "partial"
        ? t("globalIndexStatusPartial")
      : queryState === "failed"
        ? feedback?.title ?? t("commandFailedTitle")
        : hasQuery
          ? t("commandNoResultsTitle")
          : t("commandIdleTitle");
  const statusDescription =
    feedback && queryState !== "pending" && queryState !== "failed" ? feedback.description :
    queryState === "pending"
      ? t("commandSearching")
      : queryState === "no_source"
        ? t("globalSearchNoSourcesDesc")
      : queryState === "partial"
        ? t("globalSearchIndexMeta")
      : queryState === "failed"
        ? commandError || feedback?.description || t("commandSearchFailed")
        : hasQuery
          ? t("commandNoResults")
          : t("commandIdleDesc");
  const isStandaloneCollapsed =
    standalone
    && !hasQuery && !filtersOpen
    && queryState === "idle";
  const shouldShowIdleState = !standalone && !trimmedSearch && !hasCriteria && !filtersOpen && !smartOpen;
  const folderFocusRef = useRef<HTMLInputElement | null>(null);
  const openedSearchParent = useRef(false);
  const offerFolderFilter = !standalone && onFilterCurrentFolder && !isComposing && !hasCriteria &&
    !filtersOpen && !smartOpen && !isContinuation && page?.nextOffset == null &&
    trimmedSearch && trimmedSearch === committedSearch.trim() &&
    (queryState === "empty" || queryState === "no_source");
  const shouldShowStateBlock = !showResults && hasQuery && queryState !== "idle";
  const offerPinyin = queryState === "empty" && !isComposing && !isContinuation && !filtersOpen &&
    !smartOpen && page?.complete && page.nextOffset == null && trimmedSearch === committedSearch.trim() &&
    (!filters.mode || filters.mode === "literal") && /[a-z]/i.test(trimmedSearch) &&
    trimmedSearch.length > 1 && new TextEncoder().encode(trimmedSearch).length <= 128;
  const showGlobalIndexMeta = !isStandaloneCollapsed && Boolean(
    globalIndexStatus
  );
  const globalSearchIndexMeta = globalIndexStatus
    ? `${t("globalIndexStatus")}: ${globalIndexStatusLabel(globalIndexStatus.status, t)} · ${t("globalSearchIndexMeta")}`
    : t("globalSearchIndexMeta");

  const updateSearchWindowSnapshot = useCallback((next: SearchWindowSnapshot) => {
    const current = searchWindowSnapshotRef.current;
    if (
      current
      && (next.sessionId < current.sessionId
        || (next.sessionId === current.sessionId && next.revision <= current.revision))
    ) return;
    if (!current || next.sessionId !== current.sessionId) {
      queryControllerRef.current.openSession(next.sessionId);
      setSearch("");
      setCommittedSearch("");
      setSources([]);
      setFilters({});
      setFiltersOpen(false);
      setGlobalIndexStatus(null);
      setGlobalResultState({ query: "", results: [] });
      setQueryState("idle");
      setActiveIndex(0);
    }
    searchWindowSnapshotRef.current = next;
    setSearchWindowSnapshot(next);
  }, []);

  const requestSearchWindowHide = useCallback((snapshot: SearchWindowSnapshot) => {
    void tauriApi.hideSearchWindow(snapshot)
      .then(updateSearchWindowSnapshot)
      .catch((error) => {
        const message = readableError(error);
        setCommandError(message);
        onError?.(message);
      });
  }, [onError, updateSearchWindowSnapshot]);

  const dismissSpotlight = useCallback(() => {
    if (!standalone) {
      onClose();
      return;
    }
    const snapshot = searchWindowSnapshotRef.current;
    if (snapshot) requestSearchWindowHide(snapshot);
  }, [onClose, requestSearchWindowHide, standalone]);

  useEffect(() => {
    if (!standalone) {
      queryControllerRef.current.openSession();
      return () => queryControllerRef.current.closeSession();
    }
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void tauriApi.onSearchWindowState(updateSearchWindowSnapshot).then((dispose) => {
      if (disposed) dispose();
      else unlisten = dispose;
    }).catch((error) => {
      if (!disposed) onError?.(readableError(error));
    });
    void tauriApi.getSearchWindowState()
      .then(async (snapshot) => {
        if (disposed) return;
        updateSearchWindowSnapshot(snapshot);
        if (snapshot.phase === "showing") {
          updateSearchWindowSnapshot(await tauriApi.searchWindowReady(snapshot));
        }
      })
      .catch((error) => {
        if (!disposed) onError?.(readableError(error));
      });
    return () => {
      disposed = true;
      unlisten?.();
      queryControllerRef.current.closeSession();
    };
  }, [onError, standalone, updateSearchWindowSnapshot]);

  useEffect(() => {
    if (!standalone || !searchWindowSnapshot) return;
    if (!searchWindowSnapshot.phase.startsWith("visible_")) return;
    const expanded = !isStandaloneCollapsed;
    const alreadySized = expanded
      ? searchWindowSnapshot.phase === "visible_expanded"
      : searchWindowSnapshot.phase === "visible_collapsed";
    if (alreadySized) return;
    void tauriApi.resizeSearchWindow(searchWindowSnapshot, expanded)
      .then(updateSearchWindowSnapshot)
      .catch(() => undefined);
  }, [isStandaloneCollapsed, searchWindowSnapshot, standalone, updateSearchWindowSnapshot]);

  useEffect(() => {
    if (!standalone) return;
    if (!searchWindowSnapshot?.phase.startsWith("visible_")) return;
    const focusFrame = requestAnimationFrame(() => inputRef.current?.focus());
    return () => cancelAnimationFrame(focusFrame);
  }, [inputRef, searchWindowSnapshot, standalone]);

  useEffect(() => {
    if (!standalone) return;
    let blurTimer: number | undefined;
    const handleBlur = () => {
      if (isComposingRef.current || standaloneActivationRef.current.pending > 0) return;
      const activationEpoch = standaloneActivationRef.current.epoch;
      const blurredSnapshot = searchWindowSnapshotRef.current;
      if (!blurredSnapshot) return;
      window.clearTimeout(blurTimer);
      blurTimer = window.setTimeout(() => {
        // Main intentionally takes focus during handoff. Neither that blur nor
        // a pre-handoff timer may close a rejected/timed-out Search afterward.
        if (isComposingRef.current || standaloneActivationRef.current.pending > 0
          || standaloneActivationRef.current.epoch !== activationEpoch) return;
        if (!document.hasFocus()) requestSearchWindowHide(blurredSnapshot);
      }, 120);
    };
    window.addEventListener("blur", handleBlur);
    return () => {
      window.clearTimeout(blurTimer);
      window.removeEventListener("blur", handleBlur);
    };
  }, [isComposing, requestSearchWindowHide, standalone]);

  // Use the same read-only metadata snapshot in both windows. The standalone
  // window never needs the main window's list-sources permission.
  useEffect(() => {
    if (!filtersOpen || hasQuery || isComposing) return;
    let cancelled = false;
    const request = queryControllerRef.current.nextRequest("", 1);
    void tauriApi.searchGlobalEntries(request).then(response => {
      if (!cancelled && queryControllerRef.current.accepts(response)) setSources(usableSources(response.sourceHealth));
    }).catch(() => { if (!cancelled) setSources([]); });
    return () => { cancelled = true; };
  }, [filtersOpen, hasQuery, isComposing]);

  useEffect(() => {
    const committedTrimmedSearch = committedSearch.trim();
    if (scan.current?.cursor !== cursor) scan.current = null;
    const scanning = scan.current;
    setPage(null);
    if (!committedTrimmedSearch && !hasCriteria) {
      setGlobalResultState({ query: "", results: [] });
      setQueryState("idle");
      setFeedback(null);
      setCommandError("");
      setActiveIndex(0);
      return;
    }

    let cancelled = false;
    setCommandError("");
    setGlobalResultState({ query: committedTrimmedSearch, results: [] });
    setQueryState("pending");
    setFeedback(null);
    function fetchPage(start: number, token: string | null, remaining: number) {
      const request = queryControllerRef.current.nextRequest(committedTrimmedSearch, SEARCH_RESULT_LIMIT, start);
      request.cursor = token;
      if (filterCount) request.filters = filters;
      tauriApi.searchGlobalEntries(request)
        .then((response) => {
          if (cancelled || !queryControllerRef.current.accepts(response)) return;
          // A fresh first page already reflects the new revision. Only a
          // continuation needs restarting when the index changes.
          if (queryControllerRef.current.acceptSourceRevision(response.sourceRevision) && (isContinuation || token != null)) {
            setStarts(firstPage);
            setRevisionChanged(true);
            setRevisionRefetchNonce((value) => value + 1);
            return;
          }
          // Advanced search may spend a whole scan budget without a hit.
          // Skip a bounded number of empty cursor windows, never visible hits.
          if (remaining > 0 && response.results.length === 0 && response.nextCursor
            && !isComposingRef.current && (!scanning || (scanning === scan.current && performance.now() < scanning.deadline))
            && response.nextCursor !== token && response.nextOffset != null) {
            fetchPage(response.nextOffset, response.nextCursor, remaining - 1);
            return;
          }
          scan.current = null;
          setSources(usableSources(response.sourceHealth));
          setPage({ continuationId: response.continuationId, intent: JSON.stringify([committedSearch, filters, offset, cursor]),
            complete: response.collectionComplete, nextCursor: response.nextCursor, nextOffset: response.nextOffset,
            exactTotal: response.exactTotal, windowFull: response.windowFull });
          setGlobalResultState({ query: response.normalizedQuery, results: response.results });
          setGlobalIndexStatus(response.indexStatus);
          setFeedback(globalSearchFeedback(response, t));
          setQueryState(
            response.resultState === "complete"
              ? "complete"
              : response.resultState === "pending"
                ? "partial"
                : response.resultState
          );
          setActiveIndex(0);
        })
        .catch((error) => {
          if (cancelled) return;
          scan.current = null;
          setGlobalResultState({ query: committedTrimmedSearch, results: [] });
          setQueryState("failed");
          const message = readableError(error);
          if ((isContinuation || token != null) && message === "global_search_cursor_stale") {
            setStarts(firstPage);
            setRevisionChanged(true);
            return;
          }
          setCommandError(message === "global_search_preview_unsupported"
            ? t("globalSearchFilterPreview")
            : message === "global_search_filter_invalid" || message === "global_search_query_too_long"
              ? t("globalSearchFilterSyntax")
            : message === "global_index_database_busy"
            ? t("globalIndexErrorDatabaseBusy")
            : message === "global_index_service_busy"
              ? t("globalIndexErrorServiceBusy")
              : message === "global_index_permission_required"
                ? t("globalIndexErrorPermissionRequired")
                : t("commandSearchFailed"));
        });
    }
    // The longer scan is explicitly requested and stops at the first visible
    // page, cancellation, a revision change, 256 windows or ten seconds.
    const timer = window.setTimeout(() => fetchPage(offset, cursor, scanning ? 255 : filterCount && !revisionChanged ? 3 : 0),
      isContinuation ? 0 : 50);

    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [committedSearch, cursor, filterCount, filters, hasCriteria, isContinuation, offset, revisionChanged, revisionRefetchNonce, t]);

  useEffect(() => {
    setActiveIndex((index) => Math.min(index, Math.max(0, visibleResults.length - 1)));
  }, [visibleResults.length]);

  useEffect(() => {
    if (!showResults || !activeResultId) return;
    document.getElementById(activeResultId)?.scrollIntoView({ block: "nearest" });
  }, [activeIndex, activeResultId, showResults]);

  async function chooseGlobalEntry(entry: GlobalSearchResult) {
    if (libraryActionPending) return;
    try {
      await tauriApi.openGlobalSearchResult(entry.id);
      dismissSpotlight();
    } catch (error) {
      const message = readableError(error);
      setCommandError(message);
      onError?.(message);
    }
  }

  const canContinue = standalone && page?.continuationId && page.intent === queryIntentRef.current &&
    !isComposing && !filtersOpen && searchWindowSnapshot?.phase.startsWith("visible_");

  async function showInFileLibrary(entry?: GlobalSearchResult) {
    if (isComposingRef.current || libraryActionPending) return;
    if (!entry && !canContinue) return;
    const action = ++libraryActionRef.current;
    const query = queryIntentRef.current;
    const accept = () => libraryActionRef.current === action && queryIntentRef.current === query;
    setLibraryActionPending(true);
    trackStandaloneActivation(true);
    setCommandError("");
    try {
      if (!entry) {
        await tauriApi.activateSearchResult("library", null, searchWindowSnapshot ?? undefined, null, undefined, page?.continuationId);
      } else if (standalone) {
        await tauriApi.activateSearchResult("library", null, searchWindowSnapshot ?? undefined, null, entry.id);
      } else if (await openGlobalEntry?.(entry.id, accept)) {
        openedSearchParent.current = true;
        setView("library");
        dismissSpotlight();
      } else if (accept()) {
        throw new Error("search_navigation_rejected");
      }
    } catch (error) {
      if (accept()) {
        const message = `${t("globalSearchLibraryFailed")} ${readableError(error)}`;
        setCommandError(message);
        onError?.(message);
      }
    } finally {
      trackStandaloneActivation(false);
      if (libraryActionRef.current === action) setLibraryActionPending(false);
    }
  }

  async function openSortingPreview() {
    try {
      await activateCommandNavigation({
        standalone,
        windowSnapshot: searchWindowSnapshotRef.current,
        view: "preview",
        fileId: null,
        setView,
        setSelectedFileId,
        activateFileLibraryFile,
        onClose,
        onStandaloneActivationStateChange: trackStandaloneActivation
      });
    } catch (error) {
      const message = readableError(error);
      setCommandError(message);
      onError?.(message);
    }
  }

  function applyFilters(next: GlobalSearchFilters) {
    setFilters(next);
    setStarts(firstPage);
    setRevisionChanged(false);
    setFiltersOpen(false);
    inputRef.current?.focus();
  }

  function closeSpotlight() {
    if (isComposingRef.current) return;
    if (filtersOpen || smartOpen) {
      setSmartOpen(false);
      setFiltersOpen(false);
      inputRef.current?.focus();
    } else dismissSpotlight();
  }

  function clearSearch() {
    if (standalone && libraryActionPending) return;
    setSearch("");
    setCommittedSearch("");
    setActiveIndex(0);
    window.setTimeout(() => inputRef.current?.focus(), 0);
  }

  async function chooseCommand(command: SpotlightCommand) {
    if (!command.enabled) {
      setCommandError(command.disabledReason ?? "command_unavailable");
      return;
    }
    try {
      if (standalone) {
        await activateCommandNavigation({
          standalone,
          windowSnapshot: searchWindowSnapshotRef.current,
          view: command.view,
          fileId: null,
          settingsTarget: settingsTargetForSection(command.settingsSection),
          setView,
          setSelectedFileId,
          activateFileLibraryFile,
          onClose,
          onStandaloneActivationStateChange: trackStandaloneActivation
        });
        return;
      }
      settingsCommandSectionRef.current = command.settingsSection ?? null;
      executeSpotlightCommand(command, { setView, requestSettingsSection, onClose });
    } catch (error) {
      const message = readableError(error);
      setCommandError(message);
      onError?.(message);
    }
  }

  function chooseResult(result: SpotlightResult) {
    if (libraryActionPending) return;
    if (result.kind === "global") void chooseGlobalEntry(result.entry);
    else void chooseCommand(result);
  }

  function openIdleDestination(view: View) {
    void activateCommandNavigation({
      standalone,
      windowSnapshot: searchWindowSnapshotRef.current,
      view,
      fileId: null,
      setView,
      setSelectedFileId,
      activateFileLibraryFile,
      onClose,
      onStandaloneActivationStateChange: trackStandaloneActivation
    }).catch((error) => {
      const message = readableError(error);
      setCommandError(message);
      onError?.(message);
    });
  }

  function openGlobalIndexSettings() {
    const command = commandRegistry.find((item) => item.id === "global-index-settings");
    if (command) void chooseCommand(command);
  }

  const content = (
    <div
      data-command-overlay={standalone ? "standalone" : "main"}
      className={cn(
        standalone
          ? "relative z-10 flex h-full w-full items-start justify-center bg-transparent pt-8 px-8"
          : "fixed inset-0 z-40 flex items-start justify-center bg-[var(--zc-overlay)] px-5 pt-[14vh]"
      )}
      onMouseDown={(event) => event.target === event.currentTarget && dismissSpotlight()}
    >
      <motion.div
        layout
        data-command-modal="true"
        data-continuation-id={continuation?.id}
        className={cn(
          commandShellBase,
          !isStandaloneCollapsed && "max-h-[82vh] overflow-y-auto",
          isStandaloneCollapsed ? commandShellCollapsed : commandShellExpanded,
          !isStandaloneCollapsed && (standalone ? commandShellStandaloneExpanded : commandShellDialogWidth)
        )}
        initial={prefersReducedMotion ? false : { opacity: 0, y: -8, scale: 0.96 }}
        animate={{ opacity: 1, y: 0, scale: 1 }}
        exit={{ opacity: 0, scale: 0.985 }}
        transition={prefersReducedMotion
          ? { duration: 0 }
          : { duration: 0.26, ease: [0.34, 1.38, 0.64, 1] }}
        role={standalone ? "search" : "dialog"}
        aria-modal={standalone ? undefined : true}
        aria-label={t("globalSearch")}
        aria-busy={queryState === "pending"}
        onKeyDown={(event) => {
          if (isComposingRef.current || event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229) return;
          if (event.key === "Escape") {
            event.preventDefault();
            if (standalone) closeSpotlight();
            return;
          }
          if (event.target instanceof Element && event.target.closest("#spotlight-filters, #spotlight-smart")) return;
          if (standalone && event.target === inputRef.current && event.key === "Enter" && event.shiftKey) {
            event.preventDefault();
            if (canContinue && !event.repeat) void showInFileLibrary();
            return;
          }
          if (shouldShowIdleState && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
            const buttons = [...event.currentTarget.querySelectorAll<HTMLButtonElement>("[data-spotlight-idle-action]")];
            const index = buttons.findIndex((button) => button === event.target);
            const next = event.key === "ArrowDown" ? Math.min(buttons.length - 1, index + 1) : index - 1;
            event.preventDefault();
            (buttons[next] ?? inputRef.current)?.focus();
            return;
          }
          // Buttons retain native activation/focus behavior; Enter on Refresh
          // must never open the currently highlighted file.
          if (event.target instanceof Element && event.target.closest("button")) return;
          // Keep Tab available for filters and paging, and arrows for results.
          if (event.key === "Tab") return;
          if ((event.metaKey && event.key === "Backspace") || (event.ctrlKey && event.key === "Backspace")) {
            event.preventDefault();
            clearSearch();
          }
          if (event.key === "Home") {
            event.preventDefault();
            setActiveIndex(0);
          }
          if (event.key === "End") {
            event.preventDefault();
            setActiveIndex(Math.max(0, visibleResults.length - 1));
          }
          if (event.key === "PageDown") {
            event.preventDefault();
            setActiveIndex((index) => Math.min(index + 5, Math.max(0, visibleResults.length - 1)));
          }
          if (event.key === "PageUp") {
            event.preventDefault();
            setActiveIndex((index) => Math.max(index - 5, 0));
          }
          if (event.key === "ArrowDown") {
            event.preventDefault();
            setActiveIndex((index) => Math.min(index + 1, Math.max(0, visibleResults.length - 1)));
          }
          if (event.key === "ArrowUp") {
            event.preventDefault();
            setActiveIndex((index) => Math.max(index - 1, 0));
          }
          if (libraryActionPending) return;
          const activeResult = visibleResults[activeIndex];
          if (event.key === "Enter" && (event.ctrlKey || event.metaKey) && activeResult?.kind === "global") {
            event.preventDefault();
            void tauriApi.revealGlobalSearchResult(activeResult.entry.id)
              .then(dismissSpotlight)
              .catch((error) => {
                const message = readableError(error);
                setCommandError(message);
                onError?.(message);
              });
            return;
          }
          if (isSortingPreviewShortcut(event) && activeResult?.kind !== "global") {
            event.preventDefault();
            void openSortingPreview();
            return;
          }
          if (event.key === "Enter" && activeResult) {
            event.preventDefault();
            chooseResult(activeResult);
          }
        }}
      >
        <div className={isStandaloneCollapsed ? commandInputRowCollapsed : commandInputRowBase}>
          <span className={commandSearchIcon}>
            <Search size={16} strokeWidth={2} />
          </span>
          <input
            ref={inputRef}
            role="combobox"
            aria-expanded={showResults}
            aria-controls="command-results"
            aria-activedescendant={activeResultId}
            value={search}
            readOnly={standalone && libraryActionPending}
            aria-busy={libraryActionPending}
            placeholder={t("commandPlaceholder")}
            onChange={(event) => {
              const value = event.target.value;
              const nativeEvent = event.nativeEvent as Event & {
                isComposing?: boolean;
                keyCode?: number;
              };
              setSearch(value);
              const committed = committedSpotlightInput(
                value,
                isComposingRef.current,
                nativeEvent.isComposing === true,
                nativeEvent.keyCode ?? 0
              );
              if (committed !== null) setCommittedSearch(committed);
            }}
            onCompositionStart={() => {
              scan.current = null;
              isComposingRef.current = true;
              setIsComposing(true);
            }}
            onCompositionEnd={(event) => {
              isComposingRef.current = false;
              setIsComposing(false);
              const value = completedSpotlightComposition(event.currentTarget.value);
              setSearch(value);
              setCommittedSearch(value);
            }}
            onClick={() => inputRef.current?.focus()}
            className={commandInput}
          />
          {canContinue && <button type="button" disabled={libraryActionPending}
            aria-keyshortcuts="Shift+Enter" title={t("globalSearchContinue") + " (Shift+Enter)"}
            className={cn("shrink-0 rounded-md px-2 py-1.5 text-xs font-medium hover:bg-[var(--zc-surface-hover)]", focusVisibleState)}
            onClick={() => void showInFileLibrary()}>{t("globalSearchContinue")}</button>}
          {search && (
            <IconButton
              className="h-8 w-8 rounded-lg border-transparent bg-transparent text-[var(--zc-text-secondary)] shadow-none hover:bg-[var(--zc-surface-hover)] hover:text-[var(--zc-text-primary)]"
              onClick={clearSearch}
              disabled={standalone && libraryActionPending}
              aria-label={t("commandClearSearch")}
              title={t("commandClearSearch")}
            >
              <X size={16} strokeWidth={2.5} />
            </IconButton>
          )}
          <button type="button"
            className={cn("flex shrink-0 items-center gap-1.5 rounded-md px-2 py-1.5 text-xs font-medium hover:bg-[var(--zc-surface-hover)]",
              filtersOpen || filterCount ? "bg-[var(--zc-primary-soft)] text-[var(--zc-primary-text)]" : "text-[var(--zc-text-secondary)]", focusVisibleState)}
            aria-label={t("globalSearchFilters")}
            title={t("globalSearchFilters")}
            aria-expanded={filtersOpen}
            aria-controls={filtersOpen ? "spotlight-filters" : undefined}
            disabled={isComposing || libraryActionPending}
            onClick={() => { setSmartOpen(false); setFiltersOpen(open => !open); }}>
            <SlidersHorizontal size={15} aria-hidden="true" />
            <span className="hidden sm:inline">{t("globalSearchFilters")}</span>
            {filterCount > 0 && <span className="font-mono">{filterCount}</span>}
          </button>
          {!standalone && (
            <IconButton type="button" aria-label={t("smartFolders")} title={t("smartFolders")}
              aria-expanded={smartOpen} aria-controls={smartOpen ? "spotlight-smart" : undefined}
              className={smartOpen ? "bg-[var(--zc-primary-soft)] text-[var(--zc-primary-text)]" : ""}
              disabled={isComposing || libraryActionPending || filtersOpen}
              onClick={() => setSmartOpen(open => !open)}>
              <FolderSearch size={16} />
            </IconButton>
          )}
          <kbd className={cn(keyBadge, "hidden sm:inline-flex")}>ESC</kbd>
        </div>
        {!standalone && (smartOpen || shouldShowIdleState) && (
          <Suspense fallback={smartOpen ? <p role="status" className="p-3 text-xs">{t("loading")}</p> : null}>
            <SmartFolders t={t} expanded={smartOpen} disabled={isComposing || libraryActionPending}
              current={hasQuery ? { text: trimmedSearch, filters } : null}
              open={definition => {
                setSmartOpen(false);
                setSearch(definition.text);
                setCommittedSearch(definition.text);
                applyFilters(definition.filters);
                setActiveIndex(0);
              }} />
          </Suspense>
        )}
        {filtersOpen && (
          <AdvancedSearchFilters t={t} filters={filters} sources={sources} apply={applyFilters}
            disabled={isComposing || libraryActionPending} />
        )}
        {revisionChanged && <div role="status" className="px-4 py-1 text-xs">{t("globalSearchRefreshCursor")}</div>}
        {commandError && queryState !== "failed" && (
          <div className="px-4 py-2 text-sm text-[var(--zc-text-primary)]" role="alert">{commandError}</div>
        )}
        {showGlobalIndexMeta && (
          <div data-search-coverage className="flex items-center justify-between gap-3 border-b border-[var(--zc-divider)] px-4 py-2 text-[11px] leading-tight text-[var(--zc-text-secondary)]">
            <span className="min-w-0 truncate" title={globalSearchIndexMeta}>{globalSearchIndexMeta}</span>
            {hasQuery && !isContinuation && page?.nextOffset == null && page?.exactTotal != null && (
              <span className="shrink-0" role="status">{t("globalSearchTotal")} {page.exactTotal}</span>
            )}
            {hasQuery ? <button
              className={cn("shrink-0 rounded-md px-2 py-1 font-medium text-[var(--zc-primary-text)] hover:bg-[var(--zc-primary-soft)] disabled:opacity-50", focusVisibleState)}
              disabled={isComposing || queryState === "pending" || libraryActionPending}
              onClick={() => { setStarts(firstPage); setRevisionChanged(false); setRevisionRefetchNonce((value) => value + 1); }}
            >{t("globalSearchRefreshResults")}</button> : null}
            <button
              className={cn("shrink-0 rounded-md px-2 py-1 font-medium text-[var(--zc-primary-text)] hover:bg-[var(--zc-primary-soft)]", focusVisibleState)}
              disabled={libraryActionPending}
              onClick={openGlobalIndexSettings}
              aria-label={t("globalSearchManage")}
            >
              {t("globalSearchManage")}
            </button>
          </div>
        )}
        {!isComposing && hasQuery && (isContinuation || page?.nextOffset != null || page?.windowFull) && (
          <div className="flex items-center justify-between gap-2 px-4 py-1 text-xs">
            <button className={focusVisibleState} disabled={!isContinuation || libraryActionPending || queryState === "pending"}
              onClick={() => setStarts(previous => previous.slice(0, -1))}>{t("globalSearchPrevious")}</button>
            <span role="status">
              {t("globalSearchPage")} {starts.length}
              {page?.exactTotal != null && ` · ${t("globalSearchTotal")} ${page.exactTotal}`}
              {page?.windowFull && ` · ${t("globalSearchWindowFull")}`}
            </span>
            <button className={focusVisibleState} disabled={page?.nextOffset == null || libraryActionPending}
              onClick={() => {
                if (page?.nextOffset != null) setStarts([...starts, { offset: page.nextOffset, cursor: page.nextCursor ?? null }]);
              }}>{t("globalSearchNext")}</button>
          </div>
        )}
        {showResults && (
          <div className={commandResultsShell}>
            <div className={commandResultsBody}>
              <div className={commandResultsHeader}>
                <span>{t("smartMatches")}</span>
                <span className={cn(quietText, "hidden sm:inline")}>{t("commandKeyboardHint")}</span>
              </div>
              <SpotlightResultGroups
                groups={resultGroups}
                results={visibleResults}
                activeIndex={activeIndex}
                highlight={trimmedSearch}
                t={t}
                libraryActionPending={isComposing || libraryActionPending}
                libraryActionButtonRef={libraryActionButtonRef}
                onRevealInLibrary={(entry) => void showInFileLibrary(entry)}
                onChoose={chooseResult}
                onActivate={setActiveIndex}
                onContextAction={(index) => {
                  setActiveIndex(index);
                  requestAnimationFrame(() => libraryActionButtonRef.current?.focus());
                }}
              />
            </div>
            <div className={commandFooter}>
              <span>{(isContinuation || page?.nextOffset != null || page?.windowFull) && t("globalSearchOnPage") + " · "}{formatCount(t, visibleResults.length, { zero: "matchesFoundZero", one: "matchesFoundOne", other: "matchesFoundOther" })}</span>
              <div className={shortcutHints}>
                <ShortcutHint badge={<CornerDownLeft className="w-3 h-3" />} label={t("commandOpenHint")} />
                <ShortcutHint badge="↑↓" label={t("commandNavigateHint")} />
                <ShortcutHint badge="ESC" label={t("commandCloseHint")} />
              </div>
            </div>
          </div>
        )}
        {shouldShowIdleState && (
          <CommandIdleGroups
            t={t}
            platform={platform}
            backgroundStatus={backgroundStatus}
            recentFiles={recentFiles}
            onOpenRecentFile={onOpenRecentFile}
            onRevealRecentFile={onRevealRecentFile}
            onOpenBatchRename={onOpenBatchRename}
            onOpen={openIdleDestination}
          />
        )}
        {shouldShowStateBlock && (
          <div className="px-4 py-4" aria-live={queryState === "failed" ? "assertive" : "polite"} role={queryState === "failed" ? "alert" : "status"}>
            <StateBlock
              tone={queryState === "failed" ? "error" : queryState === "pending" || queryState === "partial" || queryState === "no_source" ? "info" : "neutral"}
              title={page?.nextOffset != null ? t("globalSearchPageEmpty") : statusTitle}
              description={page?.nextOffset != null ? t("globalSearchPageContinue") : statusDescription}
              density="compact"
            />
            {!isComposing && !filtersOpen && (filters.mode === "pinyin" || filters.mode === "initials") &&
              (page?.nextCursor && page.nextOffset != null || queryState === "pending" && scan.current) && (
              <div className="mt-2 flex justify-center">
                <button type="button" disabled={libraryActionPending}
                  className={cn("rounded-full bg-[var(--zc-primary-soft)] px-4 py-2 text-sm font-medium text-[var(--zc-primary-text)]", focusVisibleState)}
                  onClick={() => {
                    if (isComposingRef.current) return;
                    if (queryState === "pending") scan.current = null;
                    else if (page?.nextCursor && page.nextOffset != null) {
                      scan.current = { cursor: page.nextCursor, deadline: performance.now() + 10_000 };
                      setStarts([...starts, { offset: page.nextOffset, cursor: page.nextCursor }]);
                    }
                    inputRef.current?.focus();
                  }}>
                  {t(queryState === "pending" ? "globalSearchStopScan" : "globalSearchContinueScan")}
                </button>
              </div>
            )}
            {offerPinyin && (
              <div className="mt-2 flex justify-center">
                <button type="button" disabled={libraryActionPending}
                  className={cn("rounded-full bg-[var(--zc-primary-soft)] px-4 py-2 text-sm font-medium text-[var(--zc-primary-text)]", focusVisibleState)}
                  onClick={() => { if (!isComposingRef.current) applyFilters({ ...filters, mode: "pinyin" }); }}>
                  {t("globalSearchTryPinyin")}
                </button>
              </div>
            )}
            {offerFolderFilter && (
              <div className="mt-2 flex justify-center">
                <button type="button"
                  className={cn("rounded-full bg-[var(--zc-primary-soft)] px-4 py-2 text-sm font-medium text-[var(--zc-primary-text)]", focusVisibleState)}
                  onClick={() => {
                    if (isComposingRef.current || libraryActionPending) return;
                    folderFocusRef.current = onFilterCurrentFolder?.(trimmedSearch) ?? null;
                    if (folderFocusRef.current) dismissSpotlight();
                  }}>
                  {t("globalSearchFilterFolder")}
                </button>
              </div>
            )}
          </div>
        )}
      </motion.div>
    </div>
  );

  function restoreSpotlightFocus() {
    if (folderFocusRef.current?.isConnected) return folderFocusRef.current;
    if (openedSearchParent.current) {
      const result = document.querySelector<HTMLElement>(
        '[data-pane-id][data-focused="true"] [data-browse-search-focus="found"] :is([data-shared-file-list-source="browse"], [data-shared-file-grid-source="browse"], .browse-column-row.is-focused)'
      );
      if (result) return result;
    }
    return findSpotlightSettingsRestoreTarget(settingsCommandSectionRef.current, restoreFocusRef?.current ?? null);
  }

  const spotlight = standalone
    ? content
    : <ModalPortal initialFocusRef={inputRef} restoreFocus={restoreSpotlightFocus} onEscape={closeSpotlight}>{content}</ModalPortal>;

  return spotlight;
}

function SpotlightResultGroups({
  groups,
  results,
  activeIndex,
  highlight,
  t,
  libraryActionPending,
  libraryActionButtonRef,
  onRevealInLibrary,
  onChoose,
  onActivate,
  onContextAction
}: {
  groups: ReturnType<typeof groupSpotlightResults>;
  results: SpotlightResult[];
  activeIndex: number;
  highlight: string;
  t: Translator;
  libraryActionPending?: boolean;
  libraryActionButtonRef?: RefObject<HTMLButtonElement | null>;
  onRevealInLibrary?: (entry: GlobalSearchResult) => void;
  onChoose: (result: SpotlightResult) => void;
  onActivate: (index: number) => void;
  onContextAction: (index: number) => void;
}) {
  return (
    <div id="command-results" role="listbox" className="grid gap-2">
      {groups.map((group) => (
        <section className="grid gap-1" key={group.type} aria-label={group.label}>
          <h3 className={commandResultsHeader}>{group.label}</h3>
          <div className={commandResultsList}>
            {group.items.map((result) => {
              const index = results.indexOf(result);
              const active = index === activeIndex;
              if (result.kind === "command") {
                return (
                  <button
                    key={`command:${result.id}`}
                    id={`command-result-${index}`}
                    role="option"
                    aria-selected={active}
                    data-result-kind="command"
                    className={cn(commandResultItemBase, active ? commandResultItemActive : commandResultItemInactive)}
                    onClick={() => onChoose(result)}
                    onMouseMove={() => onActivate(index)}
                  >
                    <span className="grid h-7 w-7 place-items-center rounded-md bg-[var(--zc-primary-soft)] text-[var(--zc-primary-text)]">
                      <Search size={15} />
                    </span>
                    <span className="grid min-w-0 gap-0.5">
                      <strong className={commandFileName}><HighlightText text={result.label} highlight={highlight} /></strong>
                      <span className={commandFileMeta}>{result.description}</span>
                    </span>
                    <ChevronRight className={active ? "text-[var(--zc-primary)]" : "text-[var(--zc-text-tertiary)]"} size={15} />
                  </button>
                );
              }

              const entry = result.entry;
              const extension = entry.extension ? entry.extension.replace(".", "").toUpperCase() : t("spotlightFolders");
              return (
                <div key={result.id} className="zc-spot-row-wrap relative flex items-center">
                  <button
                    id={`command-result-${index}`}
                    role="option"
                    aria-selected={active}
                    data-result-kind="global"
                    onContextMenu={(event) => { event.preventDefault(); onContextAction(index); }}
                    onKeyDown={(event) => {
                      if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
                        event.preventDefault(); onContextAction(index);
                      }
                    }}
                    className={cn(commandResultItemBase, active ? "pr-28" : "pr-3", active ? commandResultItemActive : commandResultItemInactive)}
                    onMouseMove={() => onActivate(index)}
                    onClick={() => onChoose(result)}
                  >
                    <span className={cn(commandFileIcon, "bg-[var(--zc-surface-subtle)] text-[var(--zc-primary)]")}>
                      {entry.isDirectory ? <Folder size={20} /> : <FileIcon size={20} />}
                    </span>
                    <span className="grid min-w-0 gap-0.5 text-left">
                      <strong className={commandFileName}><HighlightText text={entry.name} highlight={highlight} /></strong>
                      <span className="flex min-w-0 items-center gap-1.5">
                        <span className={commandFileMeta} title={formatDisplayPath(entry.path)}>{compactPath(formatDisplayPath(entry.path), 64)}</span>
                        <span className="text-[10px] font-medium uppercase tracking-[0.06em] text-[var(--zc-text-tertiary)]">· {extension}</span>
                        {entry.managed ? <span className="text-[10px] font-medium text-[var(--zc-primary-text)]">· {t("globalSearchManaged")}</span> : null}
                      </span>
                    </span>
                    <span className="zc-spot-chevron flex items-center gap-1">
                      <ChevronRight className={active ? "text-[var(--zc-primary)]" : "text-[var(--zc-text-tertiary)]"} size={15} />
                    </span>
                  </button>
                  {onRevealInLibrary ? (
                    <button
                      ref={active ? libraryActionButtonRef : undefined}
                      type="button"
                      data-spot-loc="true"
                      data-active={active ? "true" : undefined}
                      disabled={libraryActionPending}
                      onClick={(event) => {
                        event.stopPropagation();
                        onRevealInLibrary(entry);
                      }}
                      className={cn("zc-spot-loc-pill", focusVisibleState)}
                      title={t("globalSearchShowInLibrary")}
                    >
                      {t("globalSearchShowInLibrary")}
                    </button>
                  ) : null}
                </div>
              );
            })}
          </div>
        </section>
      ))}
    </div>
  );
}

function spotlightExtToken(extension: string): string {
  const ext = extension.replace(/^\./, "").toLowerCase();
  if (["zip", "rar", "7z", "tar", "gz"].includes(ext)) return "archive";
  if (["xls", "xlsx", "csv"].includes(ext)) return "sheet";
  if (["pdf"].includes(ext)) return "pdf";
  if (["png", "jpg", "jpeg", "gif", "webp", "svg", "heic"].includes(ext)) return "image";
  if (["key", "ppt", "pptx"].includes(ext)) return "slide";
  if (["mp4", "mov", "mkv"].includes(ext)) return "video";
  return "doc";
}

function parentFolderDisplay(filePath: string): string {
  const normalized = formatDisplayPath(filePath).replaceAll("\\", "/");
  const slashIndex = normalized.lastIndexOf("/");
  const folder = slashIndex > 0 ? normalized.slice(0, slashIndex) : normalized;
  const cleaned = folder
    .replace(/^[A-Za-z]:\/U3\/Finder\//i, "")
    .replace(/^[A-Za-z]:\/U[0-9]+\//i, "")
    .replace(/^\/mock\/home\//i, "")
    .replace(/^[A-Za-z]:\/Users\/[^/]+\//i, "")
    .replace(/^\/Users\/[^/]+\//i, "");
  const parts = cleaned.split("/").filter(Boolean);
  return parts.length > 0 ? compactPath(parts.join(" / "), 44) : compactPath(folder, 44);
}

function CommandIdleGroups({
  t,
  platform,
  backgroundStatus,
  recentFiles,
  onOpenRecentFile,
  onRevealRecentFile,
  onOpenBatchRename,
  onOpen
}: {
  t: Translator;
  platform?: NodeJS.Platform | "browser";
  backgroundStatus?: {
    isRunning: boolean;
    currentRoot: string | null;
    pending: number;
  };
  recentFiles?: readonly SpotlightRecentFileItem[];
  onOpenRecentFile?: (file: SpotlightRecentFileItem) => void;
  onRevealRecentFile?: (file: SpotlightRecentFileItem) => void;
  onOpenBatchRename?: () => void;
  onOpen: (view: View) => void;
}) {
  const isBackgroundIndexing = backgroundStatus?.isRunning ?? false;
  const currentBackgroundRoot = backgroundStatus?.currentRoot ?? null;
  const pendingBackgroundRoots = backgroundStatus?.pending ?? 0;
  const hasActiveBackgroundWork = isBackgroundIndexing || pendingBackgroundRoots > 0;
  const backgroundDescription = isBackgroundIndexing && currentBackgroundRoot
    ? compactPath(formatDisplayPath(currentBackgroundRoot), 42)
    : pendingBackgroundRoots > 0
      ? t("spotlightPendingTasks").replace("{count}", String(pendingBackgroundRoots))
      : t("spotlightNoBackgroundTasks");
  const isEn = t("overview") === "Overview";
  const goPrefix = isEn ? "Go to: " : "前往：";
  const actionPrefix = isEn ? "Action: " : "操作：";
  const modKey = platform === "darwin" ? "⌘" : "Ctrl";

  return (
    <>
      <div className={cn(commandIdleGroups, "max-h-[64vh] overflow-y-auto")} aria-label={t("commandIdleTitle")}>
        {recentFiles && recentFiles.length > 0 ? (
          <IdleGroup title={t("spotlightRecentFiles")}>
            {recentFiles.slice(0, 4).map((file) => (
              <div key={file.id} className="zc-spot-row-wrap relative flex items-center">
                <button
                  type="button"
                  data-spotlight-idle-action
                  className={cn(commandIdleAction, "w-full pr-16")}
                  onClick={() => onOpenRecentFile?.(file)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter" && (event.ctrlKey || event.metaKey) && onRevealRecentFile) {
                      event.preventDefault();
                      event.stopPropagation();
                      onRevealRecentFile(file);
                    }
                  }}
                >
                  <span className="zc-spot-ext-icon is-neutral shrink-0" data-file-kind={spotlightExtToken(file.extension)} aria-hidden="true">
                    <FileIcon size={15} />
                  </span>
                  <span className="min-w-0 truncate font-medium text-[var(--zc-text-primary)]">{file.name}</span>
                  <small className="zc-spot-idle-meta ml-auto flex shrink-0 items-center gap-1 truncate text-[11.5px] text-[var(--zc-text-tertiary)]">
                    <span className="max-w-52 truncate">{parentFolderDisplay(file.path)}</span>
                    {file.managed !== false ? <span>· {isEn ? "Managed" : "已纳管"}</span> : null}
                  </small>
                </button>
                {onRevealRecentFile ? (
                  <button
                    type="button"
                    className={cn("zc-spot-loc-pill", focusVisibleState)}
                    onClick={(event) => {
                      event.stopPropagation();
                      onRevealRecentFile(file);
                    }}
                    title={t("globalSearchShowInLibrary")}
                  >
                    {isEn ? "Locate" : "定位"}
                  </button>
                ) : null}
              </div>
            ))}
          </IdleGroup>
        ) : null}
        <IdleGroup title={isEn ? "Commands & Navigation" : "命令与页面跳转"}>
          <IdleAction icon={<Folder size={15} aria-hidden="true" />} label={`${goPrefix}${t("filesWorkspace")}`} description={t("spotlightFilesDescription")} onClick={() => onOpen("library")} />
          <IdleAction icon={<Sparkles size={15} aria-hidden="true" />} label={`${goPrefix}${t("organizeFiles")}`} description={isEn ? "AI grouped plan · preview before moving" : "AI 分组计划 · 预览后移动"} onClick={() => onOpen("organize")} />
          <IdleAction icon={<Zap size={15} aria-hidden="true" />} label={`${goPrefix}${isEn ? "Automation & Rules" : "自动化与规则"}`} description={isEn ? "Scheduled tasks · folder watch · rules" : "计划任务 · 目录变更 · 分类规则"} onClick={() => onOpen("automation")} />
          <IdleAction icon={<Brush size={15} aria-hidden="true" />} label={`${goPrefix}${t("storageCleanup")}`} description={isEn ? "Reclaim disk space safely" : "安全释放磁盘空间"} onClick={() => onOpen("cleanup")} />
          <IdleAction icon={<Trash2 size={15} aria-hidden="true" />} label={`${goPrefix}${t("safeTrashNav")}`} description={isEn ? "90-day retention · restorable" : "90 天保留 · 可还原"} onClick={() => onOpen("safe_trash")} />
          {onOpenBatchRename ? (
            <IdleAction icon={<Edit3 size={15} aria-hidden="true" />} label={`${actionPrefix}${t("spotlightBatchRenameLabel")}`} description={t("spotlightBatchRenameDesc")} onClick={onOpenBatchRename} />
          ) : (
            <IdleAction icon={<Settings size={15} aria-hidden="true" />} label={`${goPrefix}${t("settingsPageTitle")}`} description={t("commandSettingsDesc")} onClick={() => onOpen("settings")} />
          )}
        </IdleGroup>
      </div>
      <div className={commandFooter}>
        <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1">
          {hasActiveBackgroundWork ? (
            <span className="inline-flex min-w-0 items-center gap-1.5 truncate">
              <Activity size={13} className={isBackgroundIndexing ? "animate-pulse text-[var(--zc-primary)]" : "text-[var(--zc-text-tertiary)]"} aria-hidden="true" />
              <span className="truncate">{backgroundDescription}</span>
            </span>
          ) : (
            <>
              <span className="inline-flex items-center gap-1 whitespace-nowrap">
                <kbd className={keyBadge}><CornerDownLeft className="w-3 h-3" /></kbd>
                <span>{isEn ? "Quick Preview" : "快速预览"}</span>
              </span>
              <span className="inline-flex items-center gap-1 whitespace-nowrap">
                <kbd className={keyBadge}>{modKey}</kbd>
                <kbd className={keyBadge}><CornerDownLeft className="w-3 h-3" /></kbd>
                <span>{isEn ? "Reveal in folder" : "定位所在目录"}</span>
              </span>
              <span className="inline-flex items-center gap-1 whitespace-nowrap">
                <kbd className={keyBadge}>↑</kbd>
                <kbd className={keyBadge}>↓</kbd>
                <span>{isEn ? "Select" : "选择"}</span>
              </span>
            </>
          )}
        </div>
        <div className={shortcutHints}>
          <ShortcutHint badge="Esc" label={t("commandCloseHint")} />
        </div>
      </div>
    </>
  );
}

function IdleGroup({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section className={commandIdleGroup}>
      <h3 className="px-2 text-xs font-semibold text-[var(--zc-text-tertiary)]">{title}</h3>
      {children}
    </section>
  );
}

function IdleAction({
  icon,
  label,
  description,
  onClick
}: {
  icon: React.ReactNode;
  label: string;
  description: string;
  onClick: () => void;
}) {
  return (
    <button className={commandIdleAction} data-spotlight-idle-action onClick={onClick} aria-label={label} title={description}>
      <span className="shrink-0 text-[var(--zc-text-tertiary)]">{icon}</span>
      <span className="shrink-0">{label}</span>
      <small className="ml-auto min-w-0 truncate text-[11px] text-[var(--zc-text-tertiary)]" aria-hidden="true">{description}</small>
    </button>
  );
}

function ShortcutHint({ badge, label }: { badge: React.ReactNode; label: string }) {
  return (
    <span className={shortcutHint}>
      <kbd className={keyBadge}>{badge}</kbd>
      <span className={shortcutHintLabel}>{label}</span>
    </span>
  );
}

function globalIndexStatusLabel(status: string, t: Translator) {
  return globalIndexStatusText(status, t);
}

function HighlightText({ text, highlight }: { text: string; highlight: string }) {
  const value = highlight.trim();
  if (!value) return <>{text}</>;
  const escaped = value.replace(/[-/\\^$*+?.()|[\]{}]/g, "\\$&");
  const matcher = new RegExp(`(${escaped})`, "ig");
  return (
    <>
      {text.split(matcher).map((part, index) => (
        part.toLowerCase() === value.toLowerCase()
          ? <mark className={highlightMark} key={`${part}-${index}`}>{part}</mark>
          : <span key={`${part}-${index}`}>{part}</span>
      ))}
    </>
  );
}
