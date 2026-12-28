import { useAppearance } from "../../../appearance/preferences";
import { displayPathWithoutNamespace } from "../../../utils/viewHelpers";
import { useScrollActivity } from "../useScrollActivity";
import { createPortal } from "react-dom";
import { usePaneQuerySelector, usePane } from "../workbench/PaneContext";
import { ArrowUp, Download, FileText, House, Monitor, Folder, FolderOpen, LoaderCircle, MapPin, RefreshCw } from "lucide-react";
import { memo, useCallback, useEffect, useMemo, useRef, useLayoutEffect, useState, type ReactNode } from "react";
import { NoticeBanner, SearchField, StateBlock } from "../../shared/ui";
import { useCommandContext, useI18nContext } from "../../../contexts/AppContexts";
import type { BrowseSortSpec, LocationDescriptor } from "../../../types/fileWorkspace";
import type { BrowsePresentationEntry } from "../presentation/contracts";
import { launchBrowseEntry, openBrowseWindowsShellMenu, revealBrowseEntry } from "../../../api/fileWorkspaceApi";
import { formatBytes } from "../../../utils/format";
import { currentAvailableVolumeBytes, useMountedLocations } from "../navigation/mountedLocations";
import { useFileLibraryExperience } from "../FileLibraryExperienceProvider";
import {
  isActivatableLocation,
  locationAvailabilityLabel,
  useBrowseSourceOwner
} from "./browseSourceOwner";
import { MountedVolumeList } from "../navigation/MountedVolumeList";
import { projectKnownLocations, browsePlaceStatusLabel, useBrowsePlaces, type BrowsePlaceEntry } from "./useBrowsePlaces";
import { createBrowseInteractionProjection } from "../list/interactionAdapters";
import { SharedFileGrid } from "../list/SharedFileGrid";
import { SharedFileList } from "../list/SharedFileList";
import { PlainSelectionContext } from "../list/FileSelectionToggle";
import { useBrowseInlineRename } from "./useBrowseInlineRename";
import { FileLibraryStatusBar } from "../status/FileLibraryStatusBar";
import { BrowseCrumbStrip } from "./BrowseCrumbStrip";
import { BrowseColumnView } from "./BrowseColumnView";
import { ContextPanel } from "../context/ContextPanel";
import { createBrowseContextProjection } from "../context/contextPanelProjection";
import { useRegisterFileLibraryCommandBarSurface } from "../fileLibraryCommandBarSurface";
import { usePreviewExperience } from "../preview/PreviewExperienceProvider";
import { selectedWindow, useWorkspacePreview } from "../preview/useSelectedPreview";
import { previewSourceFromEntry } from "../preview/previewSource";
import { createPreviewSiblingNavigation } from "../preview/previewSiblingNavigation";
import {
  FileLibraryContextMenu,
  fileLibraryMenuAriaKeyShortcuts,
  fileLibraryMenuShortcut
} from "../library/LibraryContextMenu";
import { browsePathCrumbs, fileLibraryPathPlatform, mostSpecificFileLibraryRoot } from "../pathSemantics";
import { folderDirectFileSize } from "./folderSizeSemantics";
import { currentWorkbenchBrowsePath } from "../workbench/workbenchModel";
import { isFileLibraryFocusTarget, isFileLibraryShortcutExcludedTarget } from "../fileLibraryInteraction";
import { useBrowseContextMenu } from "./useBrowseContextMenu";
import { TRANSFER_BATCH_SIZE, useFileManagementStore } from "../management/fileManagementStore";
import { useBrowseManagementSurface } from "../management/useManagementSurfaces";
import { useAppStore } from "../../../store/useAppStore";
import "./browseMode.css";
import "./browseStart.css";
/* v4：组件样式之后再压一层，避免被 browseMode.css 覆盖 */
import "../../../styles/v4-files-ui.css";

export function BrowseMode({ locationRow, contextOpen, navigationHint }: { locationRow?: ReactNode; contextOpen: boolean; navigationHint: string }) {
  const query = usePaneQuerySelector();
  const pane = usePane();
  const routingHint = pane?.routingHint ?? "";
  const hasLocalLocationRow = locationRow != null;
  const [breadcrumbHost, setBreadcrumbHost] = useState<HTMLElement | null>(null);
  const [multiStatusSlot, setMultiStatusSlot] = useState<HTMLElement | null>(null);
  const { controller, state } = useFileLibraryExperience();
  const { language, t } = useI18nContext();
  const [revealError, setRevealError] = useState<string | null>(null);
  const [shellMenuPending, setShellMenuPending] = useState(false);
  const [shellMenuSlow, setShellMenuSlow] = useState(false);
  const [backgroundMenu, setBackgroundMenu] = useState<{ x: number; y: number } | null>(null);
  const [showHidden, setShowHidden] = useState(() => {
    try { return window.localStorage.getItem("fylura.files.showHidden") === "true"; }
    catch { return false; }
  });
  const { platform, isCommandOpen } = useCommandContext();
  const pathPlatform = fileLibraryPathPlatform(platform);
  const source = useBrowseSourceOwner({ controller, state, t, platform, showHidden });
  const currentPath = useMemo(() => state.detachedBrowse ? ""
    : currentWorkbenchBrowsePath(routingHint, pane?.pathTargetKey, state.workspace.session.currentTarget) ?? "",
  [pane?.pathTargetKey, routingHint, state.detachedBrowse, state.workspace.session.currentTarget]);
  const pathSegments = useMemo(
    () => navigationHint ? browsePathCrumbs(navigationHint, navigationHint.startsWith("/") && !navigationHint.startsWith("//") ? "posix" : pathPlatform) : [],
    [navigationHint, pathPlatform]
  );
  const syntheticCrumbs = pathSegments.length && pathSegments.length >= source.breadcrumbs.length ? pathSegments : null;
  const showingLocationPicker = state.detachedBrowse || source.showLocationPicker || source.target === null || source.browse === null;
  // The picker already observes volumes. Only the folder status bar needs
  // capacity updates here, not the whole browse surface while picking.
  const mounted = useMountedLocations(!showingLocationPicker && !pane?.wideMultiPane && (pane?.visible ?? true));
  const locationUnavailable = source.browse !== null && (source.browse.location.availability !== "available"
    || !source.browse.location.capabilities.canBrowse);
  // Neither the start page nor the unavailable state renders folder portals.
  const hasFolder = !showingLocationPicker && !locationUnavailable;
  const paneId = pane?.id;
  const focused = pane?.focused;
  const parent = source.breadcrumbs.at(-2);
  const parentHint = syntheticCrumbs?.at(-2);
  const navigateUp = useCallback(() => {
    if (source.admissionLoading) return;
    if (parent) source.navigateToBreadcrumb(parent);
    else if (parentHint) void source.openKnownLocation(parentHint.path, parentHint.label);
    else if (platform !== "win32") source.openLocationPicker();
  }, [parent, parentHint, platform, source.admissionLoading, source.navigateToBreadcrumb, source.openKnownLocation, source.openLocationPicker]);
  // Enter in the path editor can leave focus on the document or a toolbar
  // control. List and grid handlers already preventDefault on their own keys.
  useEffect(() => {
    if (platform !== "win32" || !hasFolder || !focused || !pane?.visible || isCommandOpen) return;
    const shortcut = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.key !== "ArrowUp" || !event.altKey || event.ctrlKey || event.metaKey ||
          event.shiftKey || event.repeat || event.isComposing || event.keyCode === 229 ||
          isFileLibraryShortcutExcludedTarget(event.target) || document.querySelector('[aria-modal="true"]')) return;
      event.preventDefault();
      navigateUp();
    };
    window.addEventListener("keydown", shortcut);
    return () => window.removeEventListener("keydown", shortcut);
  }, [platform, hasFolder, focused, pane?.visible, isCommandOpen, navigateUp]);
  useLayoutEffect(() => {
    if (!hasFolder || !paneId) {
      setBreadcrumbHost(null);
      return;
    }
    const id = `wb-crumbs-${paneId}`;
    const found = document.getElementById(id);
    setBreadcrumbHost(found);
    if (!found && focused) {
      const raf = window.requestAnimationFrame(() => setBreadcrumbHost(document.getElementById(id)));
      return () => window.cancelAnimationFrame(raf);
    }
  }, [paneId, pane?.wideMultiPane, focused, hasLocalLocationRow, hasFolder]);
  // Keep row geometry stable between the two clicks of a double-click.
  useEffect(() => {
    setRevealError(null);
    setBackgroundMenu(null);
  }, [source.sessionId, source.currentPathRef?.id]);
  useEffect(() => {
    if (!backgroundMenu) return;
    const dismiss = () => setBackgroundMenu(null);
    // The menu stops pointerdown propagation for its own items.
    document.addEventListener("pointerdown", dismiss);
    window.addEventListener("blur", dismiss);
    return () => {
      document.removeEventListener("pointerdown", dismiss);
      window.removeEventListener("blur", dismiss);
    };
  }, [backgroundMenu]);
  const { controller: previewController, state: previewState } = usePreviewExperience();
  const browseSearchInputRef = useRef<HTMLInputElement | null>(null);
  useBrowseManagementSurface(source, !state.detachedBrowse && !source.showLocationPicker, browseSearchInputRef, (entry, trigger) => {
    source.setFocusedId(entry.entryRef.entryId);
    previewController.open(previewSourceFromEntry(entry, source.collection), trigger);
  });
  const visibleEntries = useMemo(() => showHidden ? source.entries : source.entries.filter((entry) => !entry.isHidden), [showHidden, source.entries]);
  // Size is only summed when every selected entry is loaded and reports a
  // size; a partial sum would misstate how much is selected.
  // Retains the entries of folders the pane has already visited so an ancestor
  // column can show what was actually seen. This is a presentation cache over
  // the pane's own session, not a second enumeration or selection authority.
  const columnCache = useRef(new Map<string, readonly BrowsePresentationEntry[]>());
  const previousColumn = useRef<{ session: string | null; id: string | null; entries: readonly BrowsePresentationEntry[] }>({
    session: null, id: null, entries: []
  });
  const currentPathRefId = source.currentPathRef?.id ?? null;
  useEffect(() => {
    if (source.sessionId === null && state.workspace.restoringBrowse) return;
    const previous = previousColumn.current;
    if (previous.session !== source.sessionId) {
      columnCache.current.clear();
    } else if (previous.id !== null && previous.id !== currentPathRefId && previous.entries.length > 0) {
      columnCache.current.set(previous.id, previous.entries);
    }
    previousColumn.current = { session: source.sessionId, id: currentPathRefId, entries: source.entries };
  }, [currentPathRefId, source.sessionId, source.entries, state.workspace.restoringBrowse]);

  useLayoutEffect(() => {
    if (!hasFolder || !pane?.wideMultiPane || !focused) {
      setMultiStatusSlot(null);
      return;
    }
    const sync = () => setMultiStatusSlot(
      pane.rootRef.current?.closest<HTMLElement>("[data-workbench]")
        ?.querySelector<HTMLElement>("[data-wb-multi-status-slot]") ?? null
    );
    sync();
    const raf = window.requestAnimationFrame(sync);
    return () => window.cancelAnimationFrame(raf);
  }, [hasFolder, pane?.rootRef, pane?.wideMultiPane, focused]);

  const [statusHost, setStatusHost] = useState<HTMLElement | null>(null);
  useLayoutEffect(() => {
    if (!hasFolder || pane?.wideMultiPane || !focused) {
      setStatusHost(null);
      return;
    }
    const sync = () => setStatusHost(query("[data-file-library-status-host]"));
    sync();
    const raf = window.requestAnimationFrame(sync);
    return () => window.cancelAnimationFrame(raf);
  }, [hasFolder, pane?.wideMultiPane, focused, query]);

  const selectedSize = useMemo(() => {
    if (source.selectedCount === 0) return null;
    const selected = visibleEntries.filter((entry) => source.selectedIds.has(entry.entryRef.entryId));
    if (selected.length !== source.selectedCount) return null;
    if (selected.some((entry) => entry.size === undefined)) return null;
    return selected.reduce((total, entry) => total + (entry.size ?? 0), 0);
  }, [source.selectedCount, source.selectedIds, visibleEntries]);

  const folderTotalSize = useMemo(() => {
    return folderDirectFileSize({
      complete: source.collection?.provenance.completion === "complete",
      hasMore: source.hasMore,
      knownCount: source.knownCount,
      loadedCount: source.loadedCount,
      queryText: source.query.text,
      entryKind: source.query.entryKind,
      allEntriesVisible: visibleEntries.length === source.entries.length,
      entries: source.entries
    });
  }, [source.collection?.provenance.completion, source.entries, source.hasMore, source.knownCount, source.loadedCount, source.query, visibleEntries.length]);

  const visibleCollection = useMemo(() => source.collection === null ? null : ({
    ...source.collection,
    provenance: {
      ...source.collection.provenance,
      knownCount: source.collection.provenance.completion === "complete" && source.collection.provenance.knownCount !== undefined
        ? visibleEntries.length
        : undefined,
    },
  }), [source.collection, visibleEntries.length]);
  const interactionSource = useMemo(() => ({
    ...source,
    entries: visibleEntries,
    collection: visibleCollection,
    selectCurrentPage: source.selectCurrentPage,
    invertSelection: () => source.selectIds(visibleEntries
      .filter((entry) => !source.selectedIds.has(entry.entryRef.entryId))
      .map((entry) => entry.entryRef.entryId)),
  }), [source, visibleEntries, visibleCollection]);
  const interaction = useMemo(() => createBrowseInteractionProjection(interactionSource), [interactionSource]);

  const changeHiddenVisibility = useCallback((next: boolean) => {
    try { window.localStorage.setItem("fylura.files.showHidden", String(next)); } catch { /* Display preference remains usable for this session. */ }
    source.clearSelection();
    if (!next) {
      if (source.entries.some((entry) => entry.isHidden && entry.entryRef.entryId === source.focusedId)) source.setFocusedId(null);
    }
    setShowHidden(next);
  }, [source.clearSelection, source.entries, source.focusedId, source.setFocusedId]);
  const focusedPreviewSource = useMemo(() => {
    const entry = source.entries.find((item) => item.entryRef.entryId === source.focusedId);
    if (!showHidden && entry?.isHidden) return null;
    return previewSourceFromEntry(entry, source.collection);
  }, [showHidden, source.collection, source.entries, source.focusedId]);

  const siblingNavigation = useMemo(() => {
    if (focusedPreviewSource === null) return null;
    const currentIndex = visibleEntries.findIndex((entry) => entry.entryRef.entryId === source.focusedId);
    if (currentIndex < 0) return null;
    return createPreviewSiblingNavigation({
      source: "browse",
      generation: focusedPreviewSource.generation,
      currentKey: focusedPreviewSource.key,
      currentIndex,
      loadedCount: visibleEntries.length,
      hasMore: source.hasMore,
      neighbor: (direction) => {
        const entry = visibleEntries[currentIndex + (direction === "next" ? 1 : -1)];
        return entry?.isHidden ? null : previewSourceFromEntry(entry, visibleCollection);
      },
      move: source.moveFocus
    });
  }, [focusedPreviewSource, visibleEntries, visibleCollection, source.focusedId, source.hasMore, source.moveFocus]);

  useEffect(() => {
    previewController.observeSource(focusedPreviewSource);
  }, [focusedPreviewSource, previewController]);

  useEffect(() => {
    previewController.setSiblingNavigation(siblingNavigation);
    return () => previewController.setSiblingNavigation(null);
  }, [previewController, siblingNavigation]);
  const restoreBrowseFocus = useCallback((target: HTMLElement | null) => {
    if (target && isFileLibraryFocusTarget(target)) {
      target.focus();
      if (document.activeElement === target) return;
    }
    query(
      '[data-shared-file-list-source="browse"], [data-shared-file-grid-source="browse"]'
    )?.focus();
  }, [query]);
  const {
    contextMenu,
    contextClosing,
    closeContextMenu,
    openFocusedContextMenu,
    handleRowContextMenu
  } = useBrowseContextMenu({ source, restoreFocus: restoreBrowseFocus });
  const viewMode = state.workspace.session.presentation.viewMode ?? (platform === "darwin" ? "columns" : "list");
  const inlineRename = useBrowseInlineRename(source, viewMode, t("fmNewName"));
  const lastSearchFocus = useRef<string | null>(null);
  useEffect(() => {
    if (isCommandOpen || source.searchFocus !== "found" || !source.focusedId || focused === false
      || lastSearchFocus.current === source.focusedId) return;
    // ModalPortal releases inert during effect cleanup. Handle both an early
    // hit waiting for that cleanup and a later page arriving after restoration.
    const focusResult = () => {
      const control = query('[data-shared-file-list-source="browse"], [data-shared-file-grid-source="browse"], .browse-column-row.is-focused');
      if (!control) return;
      lastSearchFocus.current = source.focusedId;
      const active = document.activeElement;
      if (active && active !== control && active !== document.body && !active.matches(".zc-titlebar-search")
        && active !== pane?.rootRef.current) return;
      control.focus({ preventScroll: true });
      if (viewMode === "columns") control.scrollIntoView({ block: "nearest", inline: "nearest" });
    };
    focusResult();
    if (lastSearchFocus.current === source.focusedId) return;
    const frame = requestAnimationFrame(focusResult);
    return () => cancelAnimationFrame(frame);
  }, [focused, isCommandOpen, pane?.rootRef, query, source.focusedId, source.searchFocus, viewMode]);
  const paneLetter = ["A", "B", "C", "D"][pane?.paneIndex ?? 0] ?? "A";
  const currentShortFolder = pathSegments.at(-1)?.label
    || displayPathWithoutNamespace(source.breadcrumbs.at(-1)?.label || source.browse?.location.displayName || t("browseCurrentFolder"));
  const dynamicPlaceholder = pane?.wideMultiPane
    ? (language === "en" ? `Search Pane ${paneLetter} (${currentShortFolder})…` : `搜索格 ${paneLetter} (${currentShortFolder}) …`)
    : t("browseSearchPlaceholder");
  const browseSearch = useMemo(() => (
    <SearchField
      value={source.queryText}
      onChange={(event) => source.setQueryText(event.currentTarget.value)}
      onClear={() => source.setQueryText("")}
      label={t("browseSearchLabel")}
      clearLabel={t("browseSearchClear")}
      placeholder={dynamicPlaceholder}
      shortcutHint={!pane?.wideMultiPane && platform !== "darwin" ? <kbd className="fm-slash-kbd" aria-hidden="true">/</kbd> : undefined}
      inputRef={browseSearchInputRef}
      loading={source.enumerationState === "loading" || source.enumerationState === "loading_more"}
      className="file-library-command-search-field"
      data-file-library-local-search="true"
      data-file-library-local-search-state={source.isQueryActive ? "active" : "idle"}
    />
  ), [dynamicPlaceholder, pane?.wideMultiPane, platform, source.enumerationState, source.isQueryActive, source.queryText, source.setQueryText, t]);

  const browseFilterBadges = useMemo(() => {
    const badges: Array<{ key: string; label: string; onClear: () => void }> = [];
    if (source.queryText.trim()) {
      badges.push({ key: "q", label: `🔍 ${source.queryText.trim()}`, onClear: () => source.setQueryText("") });
    }
    if (source.queryEntryKind !== "all") {
      badges.push({
        key: "kind",
        label: t(source.queryEntryKind === "file" ? "browseFilterFiles" : "browseFilterDirectories"),
        onClear: () => source.setQueryEntryKind("all")
      });
    }
    return badges;
  }, [source.queryEntryKind, source.queryText, source.setQueryEntryKind, source.setQueryText, t]);

  const browseActions = useMemo(() => (
    <div className="flex min-h-0 flex-wrap items-center gap-1.5" data-browse-query-controls="true" data-browse-query-active={source.queryEntryKind !== "all" || !!source.query.sort}>
      <button type="button" className="file-library-command-button min-h-9 px-2 py-1.5 text-xs" aria-pressed={showHidden} onClick={() => changeHiddenVisibility(!showHidden)}>{t(showHidden ? "fmHideHidden" : "fmShowHidden")}</button>
      <label className="sr-only" htmlFor="browse-query-kind">{t("browseFilterLabel")}</label>
      <select
        id="browse-query-kind"
        className="file-library-command-button min-h-9 px-2 py-1.5 text-xs"
        value={source.queryEntryKind}
        aria-label={t("browseFilterLabel")}
        data-browse-query-kind={source.queryEntryKind}
        onChange={(event) => source.setQueryEntryKind(event.currentTarget.value as typeof source.queryEntryKind)}
      >
        <option value="all">{t("browseFilterAll")}</option>
        <option value="file">{t("browseFilterFiles")}</option>
        <option value="directory">{t("browseFilterDirectories")}</option>
      </select>
      <select className="file-library-command-button" aria-label={t("u3Sort")}
        value={source.query.sort?.field ?? "native"} data-browse-sort
        onChange={(event) => source.setSort(event.target.value === "native" ? undefined : {
          field: event.target.value as BrowseSortSpec["field"],
          direction: source.query.sort?.direction ?? "asc", foldersFirst: source.query.sort?.foldersFirst ?? true
        })}>
        <option value="native">{t("u3NativeOrder")}</option>
        <option value="name">{t("u3Name")}</option><option value="type">{t("u3Type")}</option>
        <option value="size">{t("u3Size")}</option><option value="created">{t("u3Created")}</option><option value="modified">{t("u3Modified")}</option>
      </select>
      <button className="file-library-command-button" disabled={!source.query.sort}
        aria-label={t("u3Direction")} onClick={() => source.query.sort && source.setSort({
          ...source.query.sort, direction: source.query.sort.direction === "asc" ? "desc" : "asc"
        })}>{source.query.sort?.direction === "desc" ? t("u3Desc") : t("u3Asc")}</button>
      <label className="u3-folders-first"><input type="checkbox" disabled={!source.query.sort}
        checked={source.query.sort?.foldersFirst ?? true} onChange={(event) => source.query.sort && source.setSort({
          ...source.query.sort, foldersFirst: event.target.checked
        })}/>{t("u3FoldersFirst")}</label>
    </div>
  ), [source.queryEntryKind, source.setQueryEntryKind, source.query.sort, source.setSort, showHidden, t, changeHiddenVisibility]);

  // Match the single-pane location picker in workbenchGlass.css. Registering
  // hidden folder controls would trigger another workspace render on entry.
  const liquid = useAppearance(s => s.value.style === "liquid");
  const hideFolderTools = liquid && showingLocationPicker && pane && !pane.wideMultiPane;
  useRegisterFileLibraryCommandBarSurface(hideFolderTools ? null : "browse", browseSearch, browseSearchInputRef, true, browseActions, source.loadedCount, browseFilterBadges);

  const selectedPreviewEntries = useMemo(() => selectedWindow(
    visibleEntries.filter(entry => source.selectedIds.has(entry.entryRef.entryId)),
    entry => entry.entryRef.entryId === source.focusedId
  ), [source.selectedIds, source.focusedId, visibleEntries]);
  const { previewSelected, handleSpace } = useWorkspacePreview(previewController, focusedPreviewSource, siblingNavigation, selectedPreviewEntries.flatMap((entry) => {
    const projected = previewSourceFromEntry(entry, source.collection);
    return projected ? [projected] : [];
  }), source.selectedIds.size > selectedPreviewEntries.length);

  const contextProjection = createBrowseContextProjection({
    entries: visibleEntries,
    selectedIds: source.selectedIds,
    directorySelectionCount: source.directorySelection ? source.selectedCount : null,
    locationLabel: source.browse?.location.displayName ?? t("fileLibraryModeBrowse"),
    locationAvailability: source.browse?.location.availability,
    locationAvailabilityLabel: source.browse ? locationAvailabilityLabel(source.browse.location.availability, t) : undefined,
    language,
    t,
    actionError: revealError,
    onReveal: (entry) => { setRevealError(null); void revealBrowseEntry(entry.entryRef).catch(() => setRevealError(t("u4RevealUnavailable"))); },
    onPreview: (entry, trigger) => { previewSelected(selectedPreviewEntries.findIndex((item) => item.entryRef.entryId === entry.entryRef.entryId), query("[data-file-library-context-toggle]") ?? trigger); }
  });

  function closeContextPanel() {
    controller.setContextOpen(false);
  }

  const restoreContextFocus = () => query("[data-file-library-context-toggle]");

  const folderLoading = (
    <div className="zc-delayed-loading grid min-h-0 flex-1 place-items-center text-sm text-[var(--zc-text-secondary)]" role="status">
      <span className="inline-flex items-center gap-2">
        <LoaderCircle className="animate-spin motion-reduce:animate-none" size={16} aria-hidden="true" />
        {t("browseEnumerationLoading")}
        <span className="sr-only">{t("fileLibraryBrowseTargetDesc")}</span>
      </span>
    </div>
  );
  if (!state.detachedBrowse && state.workspace.restoringBrowse) {
    return (
      <div className="browse-mode" data-browse-state="restoring" aria-busy="true">
        {locationRow}
        {folderLoading}
      </div>
    );
  }

  if (showingLocationPicker) {
    return (
      <div className="browse-mode" data-browse-state="location-picker">
        {locationRow}
        <BrowseLocationPicker detached={state.detachedBrowse} source={source} t={t} />
        <ContextPanel
          projection={contextProjection}
          open={contextOpen && (pane?.visible ?? true)}
          onClose={closeContextPanel}
          restoreFocus={restoreContextFocus}
        />
      </div>
    );
  }

  if (locationUnavailable) {
    return (
      <div className="browse-mode" data-browse-source-owner="browse" data-browse-state="unavailable">
        {locationRow}
        <StateBlock
          tone="warning"
          title={locationAvailabilityLabel(source.browse.location.availability, t)}
          description={t("browseLocationsDesc")}
          primaryAction={(
            <button className="browse-action" type="button" onClick={source.openLocationPicker}>
              <MapPin size={15} aria-hidden="true" />
              {t("browseLocationsButton")}
            </button>
          )}
        />
        <ContextPanel
          projection={contextProjection}
          open={contextOpen && (pane?.visible ?? true)}
          onClose={closeContextPanel}
          restoreFocus={restoreContextFocus}
        />
      </div>
    );
  }

  const completion = source.collection?.provenance.completion ?? "pending";
  const emptyPartialQuery = source.isQueryActive
    && source.enumerationState === "partial"
    && visibleEntries.length === 0;
  // Sorting changes the order only. It cannot cause a filtered empty state.
  const filtered = Boolean(source.queryText.trim()) || source.queryEntryKind !== "all";
  const hiddenOnly = !showHidden && source.entries.length > 0 && visibleEntries.length === 0;
  const emptyLabel = emptyPartialQuery || source.enumerationState === "loading_more"
    ? t("browseEnumerationSearching")
    : hiddenOnly ? t("browseOnlyHidden")
      : filtered ? t("browseNoMatches") : t("browseEnumerationEmptyTitle");
  const emptyAction = hiddenOnly ? (
    <button type="button" className="browse-action" onClick={() => changeHiddenVisibility(true)}>
      {t("fmShowHidden")}
    </button>
  ) : filtered ? (
    <button type="button" className="browse-action" onClick={() => {
      source.setQueryText("");
      source.setQueryEntryKind("all");
      browseSearchInputRef.current?.focus();
    }}>{t("browseClearFilters")}</button>
  ) : null;
  const statusText = source.enumerationState === "loading"
    ? t("browseEnumerationLoading")
    : source.enumerationState === "loading_more"
      ? t("browseEnumerationLoadingMore")
      : source.enumerationState === "complete"
        /* 数量已经在左侧「N 项」里，完整态不再重复一遍「已读取 N 项」 */
        ? ""
        : source.enumerationState === "partial"
          ? emptyPartialQuery
            ? t("browseEnumerationSearching")
            : t("browseEnumerationPartial").replace("{loaded}", String(source.loadedCount))
          : "";
  const changeStatusText = source.changeState === "checking"
    ? t("browseChangeChecking")
    : source.changeState === "refreshing"
      ? t("browseChangeRefreshing")
      : source.changeState === "failed" && source.changeError
        ? t("browseChangeFailed")
        : null;
  const searchStatusText = source.searchFocus && source.searchFocus !== "found" ? t(({
    pending: "browseLocatePending",
    unverified: "browseLocateUnverified",
    changed: "browseLocateChanged",
    unavailable: "browseLocateUnavailable",
    filtered: "browseLocateFiltered",
    hidden: "browseLocateHidden",
    limit: "browseLocateLimit"
  } as const)[source.searchFocus]) : null;
  const selectionText = source.selectedCount === 0
    ? t("browseSelectionNone")
    : source.directorySelection
      ? t("browseSelectionDirectory").replace("{count}", source.selectedCount.toLocaleString())
      : t("browseSelectionLoaded").replace("{count}", String(source.selectedCount));
  function handleListEscape() {
    if (contextMenu) {
      closeContextMenu("escape");
      return true;
    }
    if (previewState.visible) {
      previewController.close("escape");
      return true;
    }
    if (contextOpen && contextProjection.kind !== "none") {
      closeContextPanel();
      return true;
    }
    return false;
  }

  function activateEntry(entry: import("../presentation/contracts").BrowsePresentationEntry) {
    if (entry.entryKind === "directory") {
      source.navigateInto(entry);
      return;
    }
    setRevealError(null);
    void launchBrowseEntry(entry.entryRef).catch(() => setRevealError(t("browseLaunchUnavailable")));
  }

  async function copyTextToClipboard(value: string, message: "fmPathCopied" | "fmNameCopied") {
    try {
      await navigator.clipboard.writeText(value);
      useAppStore.getState().showSuccess(t(message));
    } catch {
      useAppStore.getState().showError(t("fmCopyTextUnavailable"));
    }
  }

  function openWindowsSystemMenu(entry: import("../presentation/contracts").BrowsePresentationEntry) {
    const selectedRefs = source.selectedEntryRefs;
    const targetIsSelected = selectedRefs.some((ref) => ref.entryId === entry.entryRef.entryId
      && ref.browseSessionId === entry.entryRef.browseSessionId);
    const entryRefs = targetIsSelected ? selectedRefs : [entry.entryRef];
    closeContextMenu("action");
    setRevealError(null);
    setShellMenuPending(true);
    setShellMenuSlow(false);
    const slowTimer = window.setTimeout(() => setShellMenuSlow(true), 5000);
    let shouldRefresh = false;
    void openBrowseWindowsShellMenu(entryRefs)
      .then((response) => {
        shouldRefresh = response.selected;
      })
      .catch((error: unknown) => {
        // An error may follow a partially completed Shell verb, so refresh
        // even though Fylura cannot report or journal that operation's result.
        shouldRefresh = true;
        setRevealError(t(browseShellMenuErrorKey(error)));
      })
      .finally(() => {
        window.clearTimeout(slowTimer);
        setShellMenuPending(false);
        setShellMenuSlow(false);
        // Shell verbs may change the directory outside Fylura's journal. A
        // fresh enumeration is the only result claim Fylura makes here.
        if (shouldRefresh) void source.refreshEnumeration().catch(() => undefined);
      });
  }

  function sortByColumn(field: BrowseSortSpec["field"]) {
    source.setSort({ field,
      direction: source.query.sort?.field === field && source.query.sort.direction === "asc" ? "desc" : "asc",
      foldersFirst: source.query.sort?.foldersFirst ?? true });
  }

  const multipleEntries = source.selectedCount > 1;
  const browseContextItems = contextMenu === null ? [] : [
    ...(multipleEntries ? [] : [
      { label: t("browseSystemOpen"), action: () => {
        closeContextMenu(contextMenu.entry.entryKind === "directory" ? "source-change" : "action");
        activateEntry(contextMenu.entry);
      } },
    ]),
    ...(["copy", "cut", "paste"] as const).map((action, index) => ({
      label: t(action === "copy" ? "fmCopy" : action === "cut" ? "fmCut" : "fmPaste"),
      dividerBefore: !multipleEntries && index === 0,
      shortcut: fileLibraryMenuShortcut(action, platform),
      ariaKeyShortcuts: fileLibraryMenuAriaKeyShortcuts(action, platform),
      action: () => { closeContextMenu(action === "paste" ? "dialog-handoff" : "action"); useFileManagementStore.getState().requestAction(action); }
    })),
    ...(multipleEntries ? [] : [
      {
        label: t("fmRename"),
        shortcut: fileLibraryMenuShortcut("rename", platform),
        ariaKeyShortcuts: fileLibraryMenuAriaKeyShortcuts("rename", platform),
        action: () => {
          source.selectEntry(contextMenu.entry.entryRef.entryId, "replace");
          closeContextMenu("dialog-handoff");
          // The menu unmounts before the name dialog captures its return target.
          restoreBrowseFocus(null);
          requestAnimationFrame(() => useFileManagementStore.getState().requestAction("rename"));
        }
      },
    ]),
    { label: t("fmMove"), action: () => {
      closeContextMenu("dialog-handoff");
      useFileManagementStore.getState().requestAction("move");
    } },
    { label: t("fmAddBasket"), action: () => {
      closeContextMenu("action");
      useFileManagementStore.getState().requestAction("basket");
    } },
    { label: t("fmCompressSelection"), dividerBefore: true,
      disabled: Boolean(source.directorySelection && source.selectedCount > TRANSFER_BATCH_SIZE),
      action: () => {
        closeContextMenu("dialog-handoff");
        requestAnimationFrame(() => useFileManagementStore.getState().requestAction("zip_create"));
      }
    },
    ...(source.selectedCount === 1 && contextMenu.entry.entryKind === "file" && /\.zip$/i.test(contextMenu.entry.displayName) ? [{ label: t("fmExtractZip"), action: () => {
      source.selectEntry(contextMenu.entry.entryRef.entryId, "replace");
      closeContextMenu("dialog-handoff");
      requestAnimationFrame(() => useFileManagementStore.getState().requestAction("zip_extract"));
    } }] : []),
    ...(multipleEntries ? [] : [
      ...(contextMenu.entry.entryKind === "file" ? [{ label: t("browseOpenWith"), action: () => {
        closeContextMenu("action");
        setRevealError(null);
        void launchBrowseEntry(contextMenu.entry.entryRef, "open_with").catch(() => setRevealError(t("browseLaunchUnavailable")));
      } }] : []),
      ...(contextMenu.entry.displayPath ? [{ label: t("fmCopyPath"), dividerBefore: true, action: () => { const path = contextMenu.entry.displayPath; closeContextMenu("action"); if (path) void copyTextToClipboard(path, "fmPathCopied"); } }] : []),
      { label: t("fmCopyName"), dividerBefore: !contextMenu.entry.displayPath, action: () => { const name = contextMenu.entry.displayName; closeContextMenu("action"); void copyTextToClipboard(name, "fmNameCopied"); } },
    ]),
    ...(platform === "win32" ? [{
      label: t("browseWindowsSystemMenu"),
      dividerBefore: multipleEntries,
      disabled: source.directorySelection !== null
        || source.selectedCount > source.selectedEntryRefs.length
        || source.selectedCount > 256,
      title: source.directorySelection !== null
        || source.selectedCount > source.selectedEntryRefs.length
        || source.selectedCount > 256
        ? t("browseShellMenuSelectionLimit")
        : undefined,
      action: () => openWindowsSystemMenu(contextMenu.entry),
    }] : []),
    ...(multipleEntries ? [] : [
      { label: t("browseReveal"), action: () => {
        closeContextMenu("action");
        setRevealError(null);
        void revealBrowseEntry(contextMenu.entry.entryRef).catch(() => setRevealError(t("u4RevealUnavailable")));
      } },
      { label: t("fmProperties"), action: () => { closeContextMenu("action"); controller.setContextOpen(true); } },
    ]),
    {
      label: t("fmSafeDelete"),
      dividerBefore: true,
      shortcut: fileLibraryMenuShortcut("safe_delete", platform),
      ariaKeyShortcuts: fileLibraryMenuAriaKeyShortcuts("safe_delete", platform),
      action: () => {
        closeContextMenu("dialog-handoff");
        requestAnimationFrame(() => useFileManagementStore.getState().requestAction("trash"));
      }
    },
    {
      label: t("fmSystemDelete"),
      danger: true,
      action: () => {
        closeContextMenu("dialog-handoff");
        requestAnimationFrame(() => useFileManagementStore.getState().requestAction("system_trash"));
      }
    },
    {
      label: t("libraryClearSelection"),
      dividerBefore: true,
      action: () => {
        source.clearSelection();
        closeContextMenu("action");
      }
    }
  ];
  const backgroundContextItems = backgroundMenu === null ? [] : [
    { label: t("fmPaste"), shortcut: fileLibraryMenuShortcut("paste", platform), ariaKeyShortcuts: fileLibraryMenuAriaKeyShortcuts("paste", platform), action: () => { setBackgroundMenu(null); useFileManagementStore.getState().requestAction("paste"); } },
    { label: t("fmNewFile"), action: () => { setBackgroundMenu(null); useFileManagementStore.getState().requestAction("create_file"); } },
    { label: t("fmNewFolder"), shortcut: fileLibraryMenuShortcut("new_folder", platform), ariaKeyShortcuts: fileLibraryMenuAriaKeyShortcuts("new_folder", platform), action: () => {
      setBackgroundMenu(null);
      useFileManagementStore.getState().requestAction("create_directory");
    } },
    ...(visibleEntries.length ? [
      { label: t("fmSelectPageCount").replace("{count}", source.currentPageCount.toLocaleString()), dividerBefore: true, action: () => { source.selectCurrentPage(); setBackgroundMenu(null); } },
      { label: t("fmSelectDirectory"), action: () => { source.selectAllDirectory(); setBackgroundMenu(null); } },
      { label: t("fmInvertSelection"), action: () => { source.invertSelection(); setBackgroundMenu(null); } },
      { label: t("fmClearSelection"), action: () => { source.clearSelection(); setBackgroundMenu(null); } },
    ] : []),
    ...(currentPath ? [{ label: t("fmCopyPath"), dividerBefore: true, action: () => { const path = currentPath; setBackgroundMenu(null); void copyTextToClipboard(path, "fmPathCopied"); } }] : []),
    { label: t("browseRefresh"), shortcut: fileLibraryMenuShortcut("refresh", platform), ariaKeyShortcuts: fileLibraryMenuAriaKeyShortcuts("refresh", platform), action: () => { setBackgroundMenu(null); void source.refreshEnumeration(); } }
  ];
  const typeToSelect = (text: string) => {
  const match = visibleEntries.find((entry) => entry.displayName.toLocaleLowerCase(language).startsWith(text.toLocaleLowerCase(language)));
    if (match) source.selectEntry(match.entryRef.entryId, "replace");
  };

  const breadcrumbNavigation = (<nav title={displayPathWithoutNamespace(navigationHint) || undefined} className="browse-breadcrumbs" data-browse-breadcrumbs="true" aria-label={t("browseBreadcrumbLabel")}>
          {platform === "win32" && (
            <button className="wb-icon" type="button" aria-label={t("browseNavigateUp")} title={t("browseNavigateUp")}
              disabled={source.admissionLoading || (!parent && !parentHint)} onClick={navigateUp}>
              <ArrowUp size={15} aria-hidden="true" />
            </button>
          )}
          <BrowseCrumbStrip source={source} segments={syntheticCrumbs} editable={Boolean(breadcrumbHost)} />
        </nav>);

  const folderContent = (
    <>
          {source.admissionError && <NoticeBanner tone="error" title={t("browsePlaceOpenFailedTitle")}>{t("browseChooseFolderErrorDesc")}</NoticeBanner>}
          {source.skippedEntries > 0 ? <NoticeBanner tone="warning" title={t("u3Incomplete")}>{t("u3Skipped").replace("{count}", String(source.skippedEntries))}</NoticeBanner> : null}
          {source.enumerationError ? (
            <div className="browse-empty">
              <StateBlock
                tone="error"
                title={t(source.query.sort ? "browseSortFailedTitle" : "browseEnumerationFailedTitle")}
                description={source.query.sort ? t("u3SortFailure") : t("browseEnumerationFailedDesc")}
                secondaryAction={source.query.sort ? (
                  <button type="button" className="browse-action" onClick={() => source.setSort(undefined)}>
                    {t("u3NativeOrder")}
                  </button>
                ) : null}
                primaryAction={(
                  <button className="browse-action" type="button" onClick={() => void source.refreshEnumeration()}>
                    <RefreshCw size={15} aria-hidden="true" />
                    {t("browseRefresh")}
                  </button>
                )}
              />
            </div>
          ) : source.enumerationState === "loading" && visibleEntries.length === 0 ? (
            folderLoading
          ) : viewMode !== "columns" && source.enumerationState === "complete" && visibleEntries.length === 0 ? (
            <div className="browse-empty" data-browse-empty="true"
              onContextMenu={(event) => {
                event.preventDefault();
                setBackgroundMenu({ x: event.clientX, y: event.clientY });
              }}>
              <StateBlock
                title={emptyLabel}
                description={emptyAction ? undefined : t("browseEnumerationEmptyDesc")}
                primaryAction={emptyAction ?? (
                  <button type="button" className="browse-action" onClick={() => useFileManagementStore.getState().requestAction("create_directory")}>
                    <Folder size={15} aria-hidden="true" />
                    {t("fmNewFolder")}
                  </button>
                )}
              />
            </div>
          ) : (
            <section className="browse-results-panel" aria-label={t("browseCurrentFolder")}
              onClick={inlineRename.onClick}
              onKeyDownCapture={platform === "darwin" ? (event) => {
                if (!event.metaKey || event.altKey || event.ctrlKey || event.shiftKey || event.defaultPrevented ||
                    event.nativeEvent.isComposing || event.keyCode === 229 ||
                    (event.key !== "ArrowUp" && event.key !== "ArrowDown")) return;
                if (!(event.target instanceof HTMLElement) ||
                    !event.target.matches('[data-browse-list], [data-browse-grid], [role="option"]')) return;
                event.preventDefault();
                if (event.repeat) return;
                if (event.key === "ArrowUp") navigateUp();
                else {
                  // In column view Tab can focus a row without changing the selection.
                  const index = event.target.dataset.columnRowIndex;
                  const entry = interaction.entryAt(index === undefined ? interaction.focusedIndex : Number(index));
                  if (entry?.source === "browse") activateEntry(entry);
                }
              } : undefined}>
              {source.locationError && visibleEntries.length === 0 ? (
                <NoticeBanner tone="warning" title={t("browseLocationUnavailable")}>
                  {t("browseLocationsDesc")}
                </NoticeBanner>
              ) : null}
              {revealError ? <NoticeBanner tone="warning" title={revealError} /> : null}
              {shellMenuPending && shellMenuSlow ? <NoticeBanner tone="info" title={t("browseShellMenuStillWorking")} /> : null}
              <PlainSelectionContext.Provider value={source.checkSelectedRow}>
              {viewMode === "columns" ? <BrowseColumnView
                currentEmpty={source.enumerationState === "complete" ? <>{emptyLabel}{emptyAction}</> : t("browseEnumerationSearching")}
                source={source}
                interaction={interaction}
                t={t}
                language={language}
                cachedColumns={columnCache.current}
                showHidden={showHidden}
                onActivate={(entry, ancestor) => {
                  if (entry.entryKind === "directory" && ancestor !== null) {
                    source.navigateInto(entry, ancestor);
                    return;
                  }
                  activateEntry(entry);
                }}
                onNavigateCrumb={(index) => {
                  const crumb = source.breadcrumbs[index];
                  if (crumb) source.navigateToBreadcrumb(crumb);
                }}
                onPreview={(entry, trigger, event) => handleSpace(
                  previewSourceFromEntry(entry, source.collection),
                  trigger,
                  event
                )}
                onPreviewOpen={(entry, trigger) => previewController.open(
                  previewSourceFromEntry(entry, source.collection),
                  trigger
                )}
                onContextMenu={(event, entry) => handleRowContextMenu(event, entry)}
                onOpenContextMenu={(entry) => openFocusedContextMenu(entry)}
                onEscape={handleListEscape}
              /> : viewMode === "grid" ? <SharedFileGrid
                interaction={interaction}
                language={language}
                t={t}
                controller={controller.workspace}
                ariaLabel={t("browseCurrentFolder")}
                emptyLabel={emptyLabel}
                loadMoreLabel={t("browseLoadMore")}
                loadingMoreLabel={t("browseEnumerationLoadingMore")}
                onEnter={(entry) => {
                  if (entry.source === "browse") activateEntry(entry);
                }}
                onPreview={(entry, trigger, event) => entry.source === "browse"
                  ? handleSpace(
                    previewSourceFromEntry(entry, source.collection),
                    trigger,
                    event
                  )
                  : false}
                onActivate={(entry) => {
                  if (entry.source === "browse") activateEntry(entry);
                }}
                onContextMenu={(event, entry) => {
                  if (entry.source === "browse") handleRowContextMenu(event, entry);
                }}
                onOpenContextMenu={() => openFocusedContextMenu()}
                onEscape={handleListEscape}
                onBackgroundContextMenu={(event) => { event.preventDefault(); setBackgroundMenu({ x: event.clientX, y: event.clientY }); }}
                onNavigateUp={navigateUp}
                onRefresh={() => void source.refreshEnumeration()}
                onTypeToSelect={typeToSelect}
              /> : <SharedFileList
                sort={source.query.sort}
                onSort={sortByColumn}
                interaction={interaction}
                language={language}
                t={t}
                ariaLabel={t("browseCurrentFolder")}
                emptyLabel={emptyLabel}
                loadMoreLabel={t("browseLoadMore")}
                loadingMoreLabel={t("browseEnumerationLoadingMore")}
                onEnter={(entry) => {
                  if (entry.source === "browse") activateEntry(entry);
                }}
                onPreview={(entry, trigger, event) => entry.source === "browse"
                  ? handleSpace(
                    previewSourceFromEntry(entry, source.collection),
                    trigger,
                    event
                  )
                  : false}
                onActivate={(entry) => {
                  if (entry.source === "browse") activateEntry(entry);
                }}
                onContextMenu={(event, entry) => {
                  if (entry.source === "browse") handleRowContextMenu(event, entry);
                }}
                onOpenContextMenu={() => openFocusedContextMenu()}
                onEscape={handleListEscape}
                onBackgroundContextMenu={(event) => { event.preventDefault(); setBackgroundMenu({ x: event.clientX, y: event.clientY }); }}
                onNavigateUp={navigateUp}
                onRefresh={() => void source.refreshEnumeration()}
                onTypeToSelect={typeToSelect}
              />}
              </PlainSelectionContext.Provider>
            </section>
          )}
          {inlineRename.editor}
    </>
  );
  return (
    <div
      className="browse-mode"
      data-browse-source-owner="browse"
      data-browse-state="current-folder"
      data-browse-provenance={source.collection === null ? "pending" : "browse-enumeration"}
      data-browse-enumeration-completion={completion}
      data-browse-known-count={source.knownCount === null ? undefined : source.knownCount}
      data-browse-change-state={source.changeState}
      data-browse-change-pending={source.pendingChange === null ? "false" : "true"}
      data-browse-selection-authority="browse-source-local"
      data-browse-selection-count={source.selectedCount}
      data-browse-search-focus={source.searchFocus ?? undefined}
      data-browse-query={source.queryText || undefined}
      data-browse-query-kind={source.queryEntryKind}
      data-browse-search-state={source.isQueryActive ? source.enumerationState : "inactive"}
      data-browse-query-empty-partial={emptyPartialQuery ? "true" : "false"}
      data-browse-sort-capability="backend-snapshot"
      data-context-open={contextOpen ? "true" : "false"}
    >
      {breadcrumbHost ? createPortal(breadcrumbNavigation, breadcrumbHost) : <div className="browse-mode-toolbar">
        {breadcrumbNavigation}
        <span className="browse-selection-summary">{selectionText}</span>
      </div>}
      <div className="browse-mode-body">
        <div className="file-library-browse-context-layout">
          {hasLocalLocationRow ? <div className="browse-folder-with-location-row">{locationRow}{folderContent}</div> : folderContent}
          <ContextPanel
            idleGridFolder={viewMode === "grid" ? currentShortFolder : undefined}
            projection={contextProjection}
            open={contextOpen && (pane?.visible ?? true)}
            onClose={closeContextPanel}
            restoreFocus={restoreContextFocus}
          />
          {contextMenu ? (
            <FileLibraryContextMenu
              x={contextMenu.x}
              y={contextMenu.y}
              title={multipleEntries ? t("statusSelectedDirectory").replace("{count}", source.selectedCount.toLocaleString()) : contextMenu.entry.displayName}
              ariaLabel={t("browseContextMenu")}
              items={browseContextItems}
              closing={contextClosing}
              onClose={(reason) => closeContextMenu(reason === "escape" ? "escape" : "action")}
            />
          ) : null}
          {backgroundMenu ? <FileLibraryContextMenu
            x={backgroundMenu.x}
            y={backgroundMenu.y}
            title={displayPathWithoutNamespace(source.browse.location.displayName)}
            ariaLabel={t("browseContextMenu")}
            items={backgroundContextItems}
            onClose={(reason) => {
              setBackgroundMenu(null);
              if (reason === "escape") restoreBrowseFocus(query("[data-browse-empty] button"));
            }}
          /> : null}
        </div>
      </div>
      {searchStatusText && (
        <p role="status" aria-live="polite" className="shrink-0 px-3 py-1 text-xs text-[var(--zc-text-secondary)]">
          {searchStatusText}
        </p>
      )}
      {(() => {
        const capacityRoots = mounted.locations.filter((location) => location.kind === "volume" || location.kind === "cloud_provider");
        const volumeHint = pathPlatform === "windows" ? displayPathWithoutNamespace(currentPath) : currentPath;
        const currentVolume = volumeHint ? mostSpecificFileLibraryRoot(volumeHint, capacityRoots, pathPlatform) : null;
        const freeBytes = currentAvailableVolumeBytes(currentVolume);
        const freeSuffix = freeBytes !== null
          ? ` | ${t("statusAvailableDisk").replace("{size}", formatBytes(freeBytes))}`
          : "";
        const locName = source.browse.location.displayName === "Finder"
          ? (platform === "darwin" ? "Macintosh HD" : (language === "en" ? "This PC" : "本机"))
          : displayPathWithoutNamespace(navigationHint || source.browse.location.displayName);
        const statusBarNode = (
          <FileLibraryStatusBar
            loadedCount={source.loadedCount}
            totalCount={source.knownCount}
            selectionCount={source.selectedCount}
            selectionScope={source.selectedCount === 0 ? "none" : source.directorySelection ? "directory" : "loaded"}
            selectedSize={selectedSize}
            folderTotalSize={folderTotalSize}
            finderMode={platform === "darwin"}
            finderBreadcrumbs={source.breadcrumbs.map((crumb, idx) => idx === 0 && crumb.label === "Finder" ? "Macintosh HD" : crumb.label)}
            availableBytes={freeBytes}
            language={language}
            statusText={changeStatusText ?? (searchStatusText ? null : statusText)}
            sourceText={`● ${locName} · ${source.enumerationError ? t("browseReadFailed") : source.enumerationState === "loading" ? t("browseEnumerationLoading") : completion === "complete" ? t("browseEnumerationCompleteShort") : t("browseEnumerationPartialShort")}${freeSuffix}`}
            live
            t={t}
          />
        );
        if (pane?.wideMultiPane) {
          return focused && multiStatusSlot ? createPortal(statusBarNode, multiStatusSlot) : null;
        }
        return focused && statusHost ? createPortal(statusBarNode, statusHost) : statusBarNode;
      })()}
    </div>
  );
}

function browseShellMenuErrorKey(error: unknown) {
  const code = error instanceof Error ? error.message : "";
  switch (code) {
    case "shell_menu_selection_mixed_folders": return "browseShellMenuMixedFolders";
    case "shell_menu_selection_limit": return "browseShellMenuSelectionLimit";
    case "shell_menu_already_open": return "browseShellMenuAlreadyOpen";
    case "shell_menu_not_packaged":
    case "shell_menu_helper_not_packaged":
    case "shell_menu_helper_unavailable": return "browseShellMenuHelperNotPackaged";
    case "shell_menu_helper_path_invalid": return "browseShellMenuHelperPathInvalid";
    case "shell_menu_helper_start_failed": return "browseShellMenuHelperStartFailed";
    case "shell_menu_helper_write_failed": return "browseShellMenuHelperWriteFailed";
    case "shell_menu_helper_wait_failed": return "browseShellMenuHelperWaitFailed";
    case "shell_menu_helper_response_invalid": return "browseShellMenuHelperResponseInvalid";
    case "shell_menu_helper_abnormal_exit": return "browseShellMenuHelperAbnormalExit";
    case "shell_menu_com_initialization_failed": return "browseShellMenuComFailed";
    case "shell_menu_create_failed": return "browseShellMenuCreateFailed";
    case "shell_menu_selection_invalid":
    case "shell_menu_entry_changed_or_unavailable":
    case "shell_menu_identity_unavailable": return "browseShellMenuSelectionChanged";
    case "shell_menu_entry_unavailable": return "browseShellMenuSelectionChanged";
    default: return "browseShellMenuUnavailable";
  }
}

export function BrowseLocationPicker({
  detached,
  source,
  t
}: {
  detached: boolean;
  source: ReturnType<typeof useBrowseSourceOwner>;
  t: ReturnType<typeof useI18nContext>["t"];
}) {
  const unavailable = usePane()?.restoreError;
  const { locationState, locations, locationError, admissionLoading, admissionError,
    chooseFolder, openKnownLocation, loadLocations, activateLocation } = source;
  return <BrowseStartContent detached={detached} unavailable={unavailable} t={t}
    locationState={locationState} locations={locations} locationError={locationError}
    admissionLoading={admissionLoading} admissionError={admissionError}
    chooseFolder={chooseFolder} openKnownLocation={openKnownLocation}
    loadLocations={loadLocations} activateLocation={activateLocation} />;
}

type StartSource = Pick<ReturnType<typeof useBrowseSourceOwner>,
  "locationState" | "locations" | "locationError" | "admissionLoading" | "admissionError" |
  "chooseFolder" | "openKnownLocation" | "loadLocations" | "activateLocation">;

// Pane focus and toolbar layout change on every return. The cards only
// depend on location data and admission state.
const BrowseStartContent = memo(function BrowseStartContent({
  detached, unavailable, t, ...source
}: StartSource & {
  detached: boolean;
  unavailable?: string;
  t: ReturnType<typeof useI18nContext>["t"];
}) {
  const onScroll = useScrollActivity();
  const showLoading = source.locationState === "loading" && source.locations.length === 0;
  const showFailed = source.locationState === "failed" && source.locations.length === 0;
  const showEmpty = source.locationState === "ready" && source.locations.length === 0;
  const places = useBrowsePlaces({
    enabled: true,
    // Favorites and recent places belong to navigation, not the start cards.
    includeSaved: false,
    openPath: source.openKnownLocation,
    t
  });

  return (
    <div className="browse-mode" data-browse-source-owner="browse" data-browse-state="locations" onScroll={onScroll}>
      <header className="browse-start-heading">
        <div className="min-w-0">
          <h2>{detached ? t("fileLibraryBrowseDetachedTitle") : t("browseLocationsTitle")}</h2>
          <p>{detached ? t("fileLibraryBrowseDetachedDesc") : t("browseLocationsDesc")}</p>
        </div>
        <button
          className="browse-action browse-start-choose"
          type="button"
          disabled={source.admissionLoading}
          data-browse-choose-folder="true"
          onClick={() => void source.chooseFolder()}
        >
          <FolderOpen size={15} aria-hidden="true" />
          {t("browseChooseFolder")}
        </button>
      </header>

      {unavailable && <div role="alert" className="grid min-w-0 gap-2 p-3 text-sm">
        <p>{t("wbUnavailableFolder")}</p>
        <p className="break-all">{unavailable}</p>
        <button type="button" className="browse-action justify-self-start" disabled={source.admissionLoading}
          onClick={() => void source.openKnownLocation(unavailable)}>{t("wbRetryFolder")}</button>
      </div>}
      {source.locationError ? (
        <NoticeBanner tone="warning" title={t("browseLocationUnavailable")}>
          {t("browseLocationsDesc")}
        </NoticeBanner>
      ) : null}
      {source.admissionError ? (
        <NoticeBanner tone="error" title={t("browseChooseFolderError")}>
          {t("browseChooseFolderErrorDesc")}
        </NoticeBanner>
      ) : null}
      {places.openFailed ? (
        <NoticeBanner tone="warning" title={t("browsePlaceOpenFailedTitle")}>
          {t("browsePlaceOpenFailedDesc")}
        </NoticeBanner>
      ) : null}

      <BrowsePlacesSection places={places} t={t} />

      <StartDevices places={places} busy={source.admissionLoading} t={t} />

      <div className="browse-location-panel">
        <div className="browse-start-library-heading">
          <h3 className="browse-location-section-title">{t("browseLocationsLibraryTitle")}</h3>
          <button
            className="browse-action"
            type="button"
            disabled={source.locationState === "loading" || source.admissionLoading}
            onClick={() => { void source.loadLocations(); void places.reload(); }}
          >
            <RefreshCw size={15} aria-hidden="true" />
            {t("browseLocationsRetry")}
          </button>
        </div>
        {showLoading ? (
          <StateBlock
            tone="info"
            title={t("browseLocationsLoading")}
            primaryAction={<LoaderCircle className="animate-spin" size={18} aria-label={t("browseLocationsLoading")} />}
          />
        ) : showFailed ? (
          <StateBlock
            tone="error"
            title={t("browseLocationsEmptyTitle")}
            description={t("browseLocationsEmptyDesc")}
          />
        ) : showEmpty ? (
          <StateBlock
            title={t("browseLocationsEmptyTitle")}
            description={t("browseLocationsEmptyDesc")}
          />
        ) : (
          <div className="browse-location-grid" data-browse-locations="true">
            {source.locations.map((location) => (
              <BrowseLocationCard key={locationKey(location)} location={location} source={source} t={t} />
            ))}
          </div>
        )}
      </div>
    </div>
  );
});

function StartDevices({ places, busy, t }: {
  places: ReturnType<typeof useBrowsePlaces>;
  busy: boolean;
  t: ReturnType<typeof useI18nContext>["t"];
}) {
  const { mounted } = places;
  if (!mounted.locations.length && !mounted.failed && !mounted.loading) return null;
  const groups = [
    { title: t("navThisComputer"), locations: mounted.locations.filter(item => item.kind !== "cloud_provider" && !["removable", "network"].includes(item.volume?.kind ?? "")) },
    { title: t("navExternalDevices"), locations: mounted.locations.filter(item => item.kind !== "cloud_provider" && ["removable", "network"].includes(item.volume?.kind ?? "")) },
    { title: t("filesCloudProvider"), locations: mounted.locations.filter(item => item.kind === "cloud_provider") }
  ];
  return <div className="browse-start-devices">
    {mounted.loading && !mounted.locations.length && <p role="status">{t("browseLocationsLoading")}</p>}
    {mounted.failed && <p role="status">{t("filesVolumesUnavailable")}</p>}
    {groups.map(({ title, locations }) => locations.length > 0 && (
      <section key={title} aria-label={title}>
        <h3 className="browse-location-section-title">{title}</h3>
        <div className="browse-device-grid">
          <MountedVolumeList mounted={{ ...mounted, locations }} t={t} startPage busy={busy || places.openingKey !== null}
            onOpen={item => void places.openPlace(projectKnownLocations([item], t)[0]!)} />
        </div>
      </section>
    ))}
  </div>;
}

function BrowsePlacesSection({
  places,
  t
}: {
  places: ReturnType<typeof useBrowsePlaces>;
  t: ReturnType<typeof useI18nContext>["t"];
}) {
  const shortcuts = places.entries.filter((entry) => entry.kind === "system" && !entry.volume);
  if (places.state === "loading" && shortcuts.length === 0) {
    return (
      <section className="browse-places" data-browse-places-state="loading" aria-busy="true">
        <h3 className="browse-location-section-title">{t("browsePlacesTitle")}</h3>
        <p className="browse-mode-description">{t("browsePlacesLoading")}</p>
      </section>
    );
  }
  if (shortcuts.length === 0) {
    return (
      <section className="browse-places" data-browse-places-state={places.state}>
        <h3 className="browse-location-section-title">{t("browsePlacesTitle")}</h3>
        <p className="browse-mode-description">{places.state === "failed" ? t("browsePlacesUnavailable") : t("browsePlacesEmpty")}</p>
      </section>
    );
  }
  return (
    <section className="browse-places" data-browse-places-state={places.state} aria-label={t("browsePlacesTitle")}>
      <h3 className="browse-location-section-title">{t("browsePlacesTitle")}</h3>
      <div className="browse-location-grid" data-browse-places="true">
        {/* 起始页的「常用位置」只放系统文件夹；磁盘卷与收藏/最近位置另有归属 */}
        {shortcuts.map((entry) => (
          <BrowsePlaceCard key={entry.key} entry={entry} places={places} t={t} />
        ))}
      </div>
    </section>
  );
}

const placeIcons: Record<string, typeof Folder> = {
  "system:home": House,
  "system:desktop": Monitor,
  "system:downloads": Download,
  "system:documents": FileText
};

function BrowsePlaceCard({
  entry,
  places,
  t
}: {
  entry: BrowsePlaceEntry;
  places: ReturnType<typeof useBrowsePlaces>;
  t: ReturnType<typeof useI18nContext>["t"];
}) {
  const opening = places.openingKey === entry.key;
  const Icon = placeIcons[entry.key] ?? Folder;
  return (
    <article
      className={`browse-location-card browse-place-card${entry.openable ? "" : " is-unavailable"}`}
      data-browse-place={entry.kind}
      data-shortcut={entry.key}
      data-browse-place-openable={entry.openable ? "true" : "false"}
    >
      <button
        className="browse-place-button"
        type="button"
        disabled={!entry.openable || places.openingKey !== null}
        data-browse-place-action="open"
        title={entry.label}
        onClick={() => void places.openPlace(entry)}
      >
        <span className="browse-location-card-icon browse-place-icon" aria-hidden="true">
          {opening ? <LoaderCircle className="animate-spin" size={16} /> : <Icon size={18} />}
        </span>
        <strong className="browse-place-name">{entry.label}</strong>
        <span className="browse-place-meta">{opening ? t("browseLocationOpening") : browsePlaceStatusLabel(entry, t)}</span>
      </button>
    </article>
  );
}

function BrowseLocationCard({
  location,
  source,
  t
}: {
  location: LocationDescriptor;
  source: StartSource;
  t: ReturnType<typeof useI18nContext>["t"];
}) {
  const activatable = isActivatableLocation(location);
  const statusLabel = locationAvailabilityLabel(location.availability, t);
  const opening = source.admissionLoading && activatable;
  return (
    <article
      className={`browse-location-card${activatable ? "" : " is-unavailable"}`}
      data-browse-location="true"
      data-browse-location-availability={location.availability}
      data-browse-location-openable={activatable ? "true" : "false"}
    >
      <div className="browse-location-card-header">
        <span className="browse-location-card-icon" aria-hidden="true"><Folder size={17} /></span>
        <div className="min-w-0">
          <strong className="browse-location-title">{location.displayName}</strong>
          <span className={`browse-location-status${activatable ? " is-ready" : " is-unavailable"}`}>
            <span aria-hidden="true">•</span>
            {statusLabel}
          </span>
        </div>
      </div>
      <div className="browse-location-actions">
        <button
          className="browse-location-open"
          type="button"
          disabled={!activatable || source.admissionLoading}
          data-browse-location-action="open"
          onClick={() => void source.activateLocation(location)}
        >
          {opening ? <LoaderCircle className="animate-spin" size={15} aria-hidden="true" /> : null}
          {opening ? t("browseLocationOpening") : t("browseLocationOpen")}
        </button>
      </div>
    </article>
  );
}

function locationKey(location: LocationDescriptor): string {
  return location.ref.kind === "managed"
    ? `managed:${location.ref.scanRootId}`
    : `ephemeral:${location.ref.browseSessionId}:${location.ref.locationId}`;
}
