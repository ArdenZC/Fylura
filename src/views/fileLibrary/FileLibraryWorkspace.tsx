import { matchesFileShortcut } from "../../utils/hotkeys";
import { FileLibraryWorkbench } from "./workbench/FileLibraryWorkbench";
import { PathBar, usePaneLocation } from "./workbench/PathBar";
import { usePane, usePaneQuerySelector } from "./workbench/PaneContext";
import { usePreviewExperience } from "./preview/PreviewExperienceProvider";
import { ArrowDownWideNarrow, ArrowLeft, ArrowRight, ChevronDown, ChevronRight, Columns3, Filter, Grid2X2, List, PanelLeftClose, PanelLeftOpen, PanelRightClose, PanelRightOpen } from "lucide-react";
import { lazy, startTransition, useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { createPortal, flushSync } from "react-dom";
import { FILE_SHORTCUTS, matchesAcceleratorEvent } from "../../utils/hotkeys";
import { useSettingsContext, useChromeContext, useI18nContext } from "../../contexts/AppContexts";
import type { WorkspaceViewMode } from "../../fileWorkspace";
import { playViewSwap } from "../../utils/motion";
import { isBrowserMockEnabled } from "../../utils/runtimeMode";
import { useFileLibraryExperience } from "./FileLibraryExperienceProvider";
import { isManagedLibraryBrowserFixture, type FileLibraryMode } from "./fileLibraryExperience";
import { ContextPanelPresentationProvider } from "./context/contextPanelPresentation";
import { LibraryNavigationSurfaceProvider } from "./library/libraryNavigationSurface";
import { FileLibraryNavigation } from "./navigation/FileLibraryNavigation";
import { isFileLibraryShortcutExcludedTarget } from "./fileLibraryInteraction";
import { PreviewExperienceProvider } from "./preview/PreviewExperienceProvider";
import { ZenFloatingQuickPreview } from "./preview/ZenFloatingQuickPreview";
import { ZenPinnedPreview } from "./preview/ZenPinnedPreview";
import {
  FileLibraryCommandBarSurfaceProvider,
  type FileLibraryCommandBarSurface,
  type FileLibraryCommandBarSurfaceOwner
} from "./fileLibraryCommandBarSurface";
import { FileManagementToolbar } from "./management/FileManagementToolbar";
import "./fileLibraryWorkspace.css";
import "./fileLibraryV340.css";
import "./macFinderV340.css";

const LibraryMode = lazy(() => import("./library/LibraryMode").then((module) => ({ default: module.LibraryMode })));
const BrowseMode = lazy(() => import("./browse/BrowseMode").then((module) => ({ default: module.BrowseMode })));

export type FileLibraryLayout = "large" | "medium" | "compact";

const LARGE_LAYOUT_MIN = 1120;
export const layoutForWidth = (width: number): FileLibraryLayout => {
  if (width >= LARGE_LAYOUT_MIN) return "large";
  if (width >= 820) return "medium";
  return "compact";
};

const LIBRARY_TREE_PREFERENCE_KEY = "fylura:file-tree-open";
const LIBRARY_TREE_WIDTH_KEY = "fylura:file-tree-width";
const TREE_WIDTH_DEFAULT = 156;
const TREE_WIDTH_MIN = 156;
const TREE_WIDTH_MAX = 340;
const LIST_AND_GAP_MIN = 544;

// The browser sizes the grid. React needs pixel precision only while the
// navigation column is constrained by the remaining space for the file list.
export function workspaceLayoutWidth(width: number) {
  if (width >= LARGE_LAYOUT_MIN) return LARGE_LAYOUT_MIN;
  if (width < LIST_AND_GAP_MIN + TREE_WIDTH_MIN) return 0;
  return Math.min(width, LIST_AND_GAP_MIN + TREE_WIDTH_MAX);
}

export function treeLayout(workspaceWidth: number, treeWidth: number, wideMultiPane = false) {
  const maxTreeWidth = Math.min(TREE_WIDTH_MAX, workspaceWidth - LIST_AND_GAP_MIN);
  const dockTree = !wideMultiPane && maxTreeWidth >= TREE_WIDTH_MIN;
  return { dockTree, maxTreeWidth, visibleTreeWidth: dockTree ? Math.min(treeWidth, maxTreeWidth) : 0 };
}

export function clampTreeWidth(width: number) {
  if (!Number.isFinite(width)) return TREE_WIDTH_DEFAULT;
  return Math.min(TREE_WIDTH_MAX, Math.max(TREE_WIDTH_MIN, Math.round(width)));
}

function readTreeWidthPreference() {
  try {
    const stored = Number(window.localStorage.getItem(LIBRARY_TREE_WIDTH_KEY));
    return stored > 0 ? clampTreeWidth(stored) : TREE_WIDTH_DEFAULT;
  } catch {
    return TREE_WIDTH_DEFAULT;
  }
}

function readTreeOpenPreference() {
  try {
    return window.localStorage.getItem(LIBRARY_TREE_PREFERENCE_KEY) !== "false";
  } catch {
    return true;
  }
}

function formatFriendlySubpanePath(raw: string): string {
  const normalized = raw.replaceAll("\\", "/").replace(/\/+$/, "");
  const stripped = normalized
    .replace(/^[A-Za-z]:\/U3\/Finder\//i, "")
    .replace(/^[A-Za-z]:\/U[0-9]+\//i, "")
    .replace(/^\/mock\/home\//i, "");
  if (!stripped) return raw;
  return stripped.split("/").filter(Boolean).join(" / ");
}

export function FileLibraryWorkspace({ active = true }: { active?: boolean }) { return <FileLibraryWorkbench Pane={FileLibraryPane} active={active}/>; }

function FileLibraryPane() {
  const pane = usePane();
  /* v5：工作区操作挂在标签行。插槽只存在一份，只有焦点窗格往里挂；
     多窗格时其余窗格不渲染，避免某个窗格头上多出一整行。 */
  const tabActionsSlot = useWorkbenchSlot("[data-wb-tab-actions-portal], [data-wb-tab-actions]");
  const tabNavigationSlot = useWorkbenchSlot("[data-wb-tab-navigation]");
  const ownsTabActions = Boolean(tabActionsSlot) && pane?.focused === true;
  const multiToolbarSlot = useMultiToolbarSlot(Boolean(pane?.wideMultiPane));
  const ownsMultiToolbar = Boolean(pane?.wideMultiPane && pane?.focused && multiToolbarSlot);
  const query = usePaneQuerySelector();
  const { controller, state } = useFileLibraryExperience();
  const locationError = usePaneLocation();
  const { t } = useI18nContext();
  const { platform } = useChromeContext();
  const { settings } = useSettingsContext();
  const { folderFilterShortcut } = settings;
  const workspaceRef = useRef<HTMLDivElement | null>(null);
  const navigationToggleRef = useRef<HTMLButtonElement | null>(null);
  const paneVisible = pane?.visible ?? true;
  const [measuredWidth, setWorkspaceWidth] = useState<number | null>(null);
  const workspaceWidth = measuredWidth ?? 0;
  const layout = layoutForWidth(workspaceWidth);
  const [navigationOpen, setNavigationOpen] = useState(false);
  const [treeOpen, setTreeOpen] = useState(readTreeOpenPreference);
  const [treeWidth, setTreeWidth] = useState(readTreeWidthPreference);
  const [commandBarSurface, setCommandBarSurface] = useState<FileLibraryCommandBarSurface | null>(null);

  const registerSurface = useCallback((surface: FileLibraryCommandBarSurface) => {
    setCommandBarSurface((current) => current?.owner === surface.owner
      && current.search === surface.search
      && current.actions === surface.actions
      && current.enabled === surface.enabled
      && current.count === surface.count
      && current.filterBadges === surface.filterBadges
      ? current
      : surface);
  }, []);
  const clearSurface = useCallback((owner: FileLibraryCommandBarSurfaceOwner) => {
    setCommandBarSurface((current) => current?.owner === owner ? null : current);
  }, []);

  // Let the initial ResizeObserver delivery measure the shell after browser layout.
  // On return only a changed width needs a synchronous update before paint.
  const lastLayoutWidth = useRef<number | null>(null);
  useLayoutEffect(() => {
    const element = workspaceRef.current;
    if (!element || !paneVisible) return;
    if (typeof ResizeObserver === "undefined") {
      setWorkspaceWidth(workspaceLayoutWidth(element.clientWidth));
      return;
    }

    const measure = (revealing: boolean) => {
      const width = element.clientWidth;
      if (!width) return;
      const next = workspaceLayoutWidth(width);
      if (lastLayoutWidth.current === next) return;
      const first = lastLayoutWidth.current === null;
      lastLayoutWidth.current = next;
      if (first) startTransition(() => setWorkspaceWidth(next));
      else if (revealing) flushSync(() => setWorkspaceWidth(next));
      else setWorkspaceWidth(next);
    };
    const observer = new ResizeObserver(() => measure(false));
    if (lastLayoutWidth.current === null) {
      // A synchronous clientWidth read here would force layout during the mount commit.
      observer.observe(element);
      return () => observer.disconnect();
    }
    const frame = requestAnimationFrame(() => {
      measure(true);
      observer.observe(element);
    });
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
    };
  }, [paneVisible]);

  const history = state.workspace.session;
  // The default inspector belongs to the wide layout. Persist only explicit
  // choices so shrinking a window cannot turn that default into a modal sheet.
  const contextOpen = history.presentation.contextOpen ??
    (platform !== "darwin" && state.mode === "browse" && layout === "large" && !pane?.wideMultiPane);

  /* 检查器是文件页单栏宽屏的常驻右栏（DESIGN-SPEC 5.6）。多窗格并排时自动收起浮动检查器避免遮挡窗格列表，用户仍可点击工具栏按需唤出。 */
  const prevWideMultiRef = useRef(Boolean(pane?.wideMultiPane));
  useEffect(() => {
    const nowMulti = Boolean(pane?.wideMultiPane);
    if (!prevWideMultiRef.current && nowMulti && history.presentation.contextOpen) {
      controller.setContextOpen(false);
    }
    prevWideMultiRef.current = nowMulti;
  }, [pane?.wideMultiPane, history.presentation.contextOpen, controller]);

  const viewMode = history.presentation.viewMode
    ?? (state.mode === "browse" && platform === "darwin" ? "columns" : "list");
  const targetLabel = state.mode === "library"
    ? t("fileLibraryModeLibrary")
    : state.detachedBrowse ? t("navStart") : state.workspace.browse?.location.displayName ?? t("fileLibraryNoFolderOpen");

  // Finder-style columns are a browsing mode, not a per-folder preference:
  // after navigating into a folder the new history entry starts empty, so the
  // pane re-applies the mode the user last chose.
  const columnModeSticky = useRef(false);
  const previousViewModeRef = useRef(viewMode);
  const changeViewMode = useCallback((nextViewMode: WorkspaceViewMode) => {
    if (nextViewMode === controller.getState().workspace.session.presentation.viewMode) return;
    columnModeSticky.current = nextViewMode === "columns";
    controller.setViewMode(nextViewMode);
  }, [controller]);
  useLayoutEffect(() => {
    if (previousViewModeRef.current === viewMode) return;
    previousViewModeRef.current = viewMode;
    playViewSwap(workspaceRef.current?.querySelector(".file-library-content-slot"));
  }, [viewMode]);
  useEffect(() => {
    if (columnModeSticky.current && history.presentation.viewMode === undefined && viewMode !== "columns") {
      controller.setViewMode("columns");
    }
  }, [controller, history.presentation.viewMode, viewMode]);

  const closeNavigation = useCallback(() => setNavigationOpen(false), []);
  // The inspector needs a wide layout. The tree only needs room for the file list.
  const { dockTree, maxTreeWidth, visibleTreeWidth } = treeLayout(workspaceWidth, treeWidth, pane?.wideMultiPane);
  const treeInline = dockTree && treeOpen;
  const navigationVisible = dockTree ? treeOpen : navigationOpen;
  useLayoutEffect(() => {
    if (dockTree) setNavigationOpen(false);
  }, [dockTree]);
  const toggleNavigation = useCallback(() => {
    if (dockTree) {
      setTreeOpen((open) => {
        const next = !open;
        try { window.localStorage.setItem(LIBRARY_TREE_PREFERENCE_KEY, String(next)); } catch { /* optional preference */ }
        return next;
      });
      return;
    }
    const nextOpen = !navigationOpen;
    // Drawer presentation may only own one overlay: opening the tree gives the
    // inspector back to the layout rather than stacking two overlays.
    if (nextOpen && contextOpen) controller.setContextOpen(false);
    setNavigationOpen(nextOpen);
  }, [contextOpen, controller, dockTree, navigationOpen]);
  /** Live width during a drag: state only, so pointer moves stay cheap. */
  const previewTreeWidth = useCallback((width: number) => {
    setTreeWidth(clampTreeWidth(width));
  }, []);
  /** Committed width: the release, the keyboard step or the reset. */
  const commitTreeWidth = useCallback((width: number) => {
    const next = clampTreeWidth(width);
    setTreeWidth(next);
    try { window.localStorage.setItem(LIBRARY_TREE_WIDTH_KEY, String(next)); } catch { /* optional preference */ }
  }, []);
  const toggleContext = useCallback(() => {
    const nextOpen = !contextOpen;
    if (nextOpen && layout !== "large") setNavigationOpen(false);
    controller.setContextOpen(nextOpen);
  }, [contextOpen, controller, layout]);

  const handoffPinnedPreview = useCallback(() => {
    setNavigationOpen(false);
    controller.setContextOpen(false);
    return true;
  }, [controller]);

  useEffect(() => {
    // A resize can move both inline surfaces into modal presentation without
    // a new click. Keep one File Library overlay owner in that transition.
    if (!dockTree && navigationOpen && contextOpen) controller.setContextOpen(false);
  }, [contextOpen, controller, dockTree, navigationOpen]);

  useEffect(() => {
    const handleLocalSearchShortcut = (event: globalThis.KeyboardEvent) => {
      if (pane && (!pane.focused || !pane.visible)) return;
      if (isFileLibraryShortcutExcludedTarget(event.target) || document.querySelector('[aria-modal="true"]')) return;
      if (matchesFileShortcut(event, "backShortcut", settings, platform) && (history.historyIndex > 0 || state.detachedBrowse && history.currentTarget !== null)) {
        event.preventDefault();
        void controller.back();
        return;
      }
      if (matchesFileShortcut(event, "forwardShortcut", settings, platform) && history.historyIndex >= 0 && history.historyIndex < history.history.length - 1) {
        event.preventDefault();
        void controller.forward();
        return;
      }
      focusLocalFileLibrarySearch(event, commandBarSurface, folderFilterShortcut, platform);
    };
    window.addEventListener("keydown", handleLocalSearchShortcut);
    return () => window.removeEventListener("keydown", handleLocalSearchShortcut);
  }, [commandBarSurface, pane?.focused, pane?.visible, folderFilterShortcut, platform, settings, controller, history, state.detachedBrowse]);

  const paneBadgeLetter = ["A", "B", "C", "D"][pane?.paneIndex ?? 0] ?? "A";
  const visiblePath = state.detachedBrowse ? "" : pane?.routingHint;
  const rawSubpanePath = visiblePath || targetLabel;
  const subpaneDisplayPath = visiblePath ? formatFriendlySubpanePath(visiblePath) : targetLabel;
  const [editingSubpanePath, setEditingSubpanePath] = useState(false);
  const [subpanePathDraft, setSubpanePathDraft] = useState("");
  const subpanePathInputRef = useRef<HTMLInputElement | null>(null);

  const openSubpanePathEditor = useCallback(() => {
    setSubpanePathDraft(visiblePath || "");
    setEditingSubpanePath(true);
    requestAnimationFrame(() => {
      subpanePathInputRef.current?.focus();
      subpanePathInputRef.current?.select();
    });
  }, [visiblePath]);

  const submitSubpanePath = useCallback(async (nextPath: string) => {
    const trimmed = nextPath.trim();
    if (!trimmed) {
      setEditingSubpanePath(false);
      return;
    }
    if (platform !== "win32" && platform !== "darwin" && !isBrowserMockEnabled()) {
      setEditingSubpanePath(false);
      return;
    }
    try {
      await controller.workspace.releaseReadmittableHistorySessions();
      await controller.openBrowse(
        {
          platform: platform === "darwin" ? "macos" : "windows",
          routingHint: trimmed,
          displayHint: trimmed
        },
        () => pane?.visible ?? true
      );
      await controller.workspace.releaseReadmittableHistorySessions();
    } catch {
      /* retain previous pane location on invalid path */
    } finally {
      setEditingSubpanePath(false);
    }
  }, [controller, pane?.visible, platform]);
  const finderSingleSlot = useFinderSingleSlot(platform === "darwin" && state.mode === "browse" && !pane?.wideMultiPane && (pane?.focused ?? true));
  const browseOwnsLocationRow = (platform === "win32" || platform === "darwin") && state.mode === "browse" && layout === "large" && !pane?.wideMultiPane;
  const dockedNavigationSlot = browseOwnsLocationRow && ownsTabActions && tabNavigationSlot && !finderSingleSlot ? tabNavigationSlot : undefined;
  const dockedInspectorSlot = (browseOwnsLocationRow || Boolean(pane?.wideMultiPane)) && ownsTabActions && tabActionsSlot ? tabActionsSlot : undefined;

  // The flex shell sizes independently. Skip descendant layout until the
  // first nonzero observation so the compact fallback never flashes.
  const workspaceStyle: React.CSSProperties | undefined = measuredWidth === null
    ? { contentVisibility: "hidden" }
    : dockTree ? { "--file-tree-width": `${visibleTreeWidth}px` } as React.CSSProperties : undefined;

  const locationRowNode = (
    <div className={`file-library-location-row${pane?.wideMultiPane ? " is-shared-multi" : ""}${finderSingleSlot ? " is-finder-inline" : ""}`} data-toolbar-pane={pane?.id}>
      <PathBar locationError={locationError} />
      <WorkspaceCommandBar
        fixtureControls={isManagedLibraryBrowserFixture() && <div className="file-library-mode-switch" role="tablist" aria-label="Managed Library compatibility fixture">
        {(["library", "browse"] as const).map((mode) => <button className="file-library-mode-button" key={mode} role="tab" aria-selected={state.mode === mode} data-file-library-mode={mode} onClick={() => void controller.switchMode(mode)}>{mode === "library" ? t("fileLibraryModeLibrary") : t("fileLibraryModeBrowse")}</button>)}
      </div>}
        mode={state.mode}
        targetLabel={targetLabel}
        canGoBack={history.historyIndex > 0 || (state.detachedBrowse && history.currentTarget !== null)}
        canGoForward={history.historyIndex >= 0 && history.historyIndex < history.history.length - 1}
        onBack={() => void controller.back()}
        onForward={() => void controller.forward()}
        navigationOpen={navigationVisible}
        onNavigationToggle={toggleNavigation}
        navigationToggleRef={navigationToggleRef}
        hideNavigationToggle={Boolean(pane?.wideMultiPane || finderSingleSlot)}
        localSearch={commandBarSurface?.search}
        sourceActions={commandBarSurface?.actions}
        count={commandBarSurface?.count}
        contextOpen={contextOpen}
        onContextToggle={toggleContext}
        dockedNavigationSlot={dockedNavigationSlot}
        dockedInspectorSlot={dockedInspectorSlot}
        viewMode={viewMode}
        onViewModeChange={changeViewMode}
        onSyncViewToAllPanes={pane?.wideMultiPane ? (nextMode) => {
          columnModeSticky.current = nextMode === "columns";
          pane.syncViewModeToAllPanes?.(nextMode);
        } : undefined}
        platform={platform}
        t={t}
      />
    </div>
  );

  return (
    <LibraryNavigationSurfaceProvider>
      <FileLibraryCommandBarSurfaceProvider value={{ registerSurface, clearSurface }}>
        <PreviewExperienceProvider
          workspace={controller.workspace}
          onPinHandoff={handoffPinnedPreview}
          prepareOpen={() => {
            setNavigationOpen(false);
            controller.setContextOpen(false);
          }}
        >
          <div
            ref={workspaceRef}
            className="file-library-workspace"
            data-layout={layout}
            data-platform={platform}
            data-mode={state.mode}
            data-browse-location-row={browseOwnsLocationRow ? "inline" : undefined}
            data-wide-multipane={pane?.wideMultiPane ? "true" : "false"}
            data-detached-browse={state.detachedBrowse ? "true" : "false"}
            data-context-open={contextOpen ? "true" : "false"}
            data-file-library-navigation-open={navigationVisible ? "true" : "false"}
            data-tree-inline={treeInline ? "true" : "false"}
            style={workspaceStyle}
          >
            {pane?.wideMultiPane ? (
              <>
                {ownsMultiToolbar && multiToolbarSlot ? createPortal(locationRowNode, multiToolbarSlot) : null}
                <header className="wb-subpane-head" data-subpane-focused={pane.focused ? "true" : "false"}>
                  <span className="wb-subpane-badge">
                    <span className="wb-glass-label">{t("wbPane")} </span>{paneBadgeLetter}
                    {pane.focused && <span className="wb-glass-label"> · {t("wbCurrentPaneShort")}</span>}
                  </span>
                  {editingSubpanePath ? (
                    <form
                      className="wb-subpane-path-form"
                      onSubmit={(event) => {
                        event.preventDefault();
                        void submitSubpanePath(subpanePathDraft);
                      }}
                    >
                      <input
                        ref={subpanePathInputRef}
                        className="wb-subpane-path-input"
                        aria-label={t("wbPathInput")}
                        value={subpanePathDraft}
                        placeholder={t("fmPathHint")}
                        onChange={(event) => setSubpanePathDraft(event.target.value)}
                        onBlur={() => setEditingSubpanePath(false)}
                        onKeyDown={(event) => {
                          if (event.key === "Escape") {
                            event.preventDefault();
                            event.stopPropagation();
                            setEditingSubpanePath(false);
                          }
                        }}
                      />
                    </form>
                  ) : (
                    <span
                      className="wb-subpane-path wb-subpane-path-trigger"
                      title={rawSubpanePath}
                      onDoubleClick={openSubpanePathEditor}
                    >
                      {subpaneDisplayPath}
                    </span>
                  )}
                  {commandBarSurface?.filterBadges?.map((badge) => (
                    <button
                      key={badge.key}
                      type="button"
                      className="wb-subpane-chip"
                      onClick={(event) => {
                        event.stopPropagation();
                        badge.onClear();
                      }}
                    >
                      <span>{badge.label}</span>
                      <span aria-hidden="true">×</span>
                    </button>
                  ))}
                  {commandBarSurface?.count !== undefined ? (
                    <span className="wb-subpane-count">
                      {t("statusItems").replace("{count}", String(commandBarSurface.count))}
                    </span>
                  ) : null}
                </header>
              </>
            ) : finderSingleSlot ? createPortal(locationRowNode, finderSingleSlot) : browseOwnsLocationRow || measuredWidth === null ? null : locationRowNode}

            {tabActionsSlot === null ? <FileManagementToolbar /> : null}
            {ownsTabActions && tabActionsSlot ? createPortal(<FileManagementToolbar docked />, tabActionsSlot) : null}
            <ContextPanelPresentationProvider
              layout={layout}
              paneOverlay={pane?.wideMultiPane === true}
            >
              <div className="file-library-workspace-body">
                <aside
                  id={pane ? `file-library-navigation-slot-${pane.id}` : "file-library-navigation-slot"}
                  className="file-library-navigation-slot"
                  data-workspace-slot="navigation"
                  aria-hidden={!navigationVisible}
                  inert={!navigationVisible ? true : undefined}
                >
                  {(dockTree || navigationVisible) && (pane?.visible ?? true) ? (
                    <FileLibraryNavigation
                      controller={controller}
                      state={state}
                      layout={dockTree ? "large" : "drawer"}
                      platform={platform}
                      t={t}
                      onClose={closeNavigation}
                    />
                  ) : null}
                  {treeInline ? (
                    <TreeResizeHandle
                      width={visibleTreeWidth}
                      maxWidth={maxTreeWidth}
                      onPreview={previewTreeWidth}
                      onCommit={commitTreeWidth}
                      label={t("fileLibraryTreeResize")}
                    />
                  ) : null}
                </aside>
                {dockTree && !treeOpen ? (
                  <button
                    type="button"
                    className="file-library-tree-handle"
                    onClick={toggleNavigation}
                    aria-label={t("fileLibraryNavigationOpen")}
                    title={t("fileLibraryNavigationOpen")}
                  >
                    <ChevronRight size={12} aria-hidden="true" />
                  </button>
                ) : null}

                <main className="file-library-content-slot" data-workspace-slot="content">
                  <div className="file-library-content-body">
                    {state.mode === "library"
                      ? <LibrarySourceSlot />
                      : <BrowseMode contextOpen={contextOpen} locationRow={browseOwnsLocationRow && !finderSingleSlot ? locationRowNode : undefined} />}
                  </div>
                </main>

              </div>
              {pane?.wideMultiPane ? null : <div className="file-library-status-host" data-file-library-status-host="" />}
            </ContextPanelPresentationProvider>
          </div>
          <PanePreviewLifecycle />
          <ZenFloatingQuickPreview />
          <ZenPinnedPreview />
        </PreviewExperienceProvider>
      </FileLibraryCommandBarSurfaceProvider>
    </LibraryNavigationSurfaceProvider>
  );
}

/**
 * v5：标签行右侧的操作插槽。只有焦点窗格渲染工具条，避免多标签/多窗格
 * 同时往同一个节点里塞出两三行重复按钮。
 */
function useWorkbenchSlot(selector: string) {
  // Undefined while resolving. Only mount an inline toolbar for a confirmed missing slot.
  const [slot, setSlot] = useState<HTMLElement | null>();
  useLayoutEffect(() => {
    const host = document.querySelector<HTMLElement>(selector);
    // Let the initial toolbar and pane measurements commit together. A sync
    // update here mounts the full toolbar while the pane is still hidden.
    startTransition(() => setSlot(host));
  }, [selector]);
  return slot;
}

function useMultiToolbarSlot(active: boolean) {
  const [slot, setSlot] = useState<HTMLElement | null>(null);
  const pane = usePane();
  useLayoutEffect(() => {
    if (!active) {
      setSlot(null);
      return;
    }
    let observedRoot: HTMLElement | null = null;
    let observer: MutationObserver | null = null;
    const sync = () => {
      const workbench = pane?.rootRef.current?.closest<HTMLElement>("[data-workbench]") ?? null;
      const nextSlot = workbench?.querySelector<HTMLElement>("[data-wb-multi-bar-slot]") ?? null;
      setSlot((current) => current === nextSlot ? current : nextSlot);
      if (observer && workbench && workbench !== observedRoot) {
        observer.disconnect();
        observer.observe(workbench, { childList: true, subtree: true });
        observedRoot = workbench;
      }
    };
    observer = new MutationObserver(sync);
    const initialRoot = pane?.rootRef.current?.closest<HTMLElement>("[data-workbench]") ?? document.body;
    observer.observe(initialRoot, { childList: true, subtree: true });
    sync();
    const raf = window.requestAnimationFrame(sync);
    return () => {
      window.cancelAnimationFrame(raf);
      observer.disconnect();
    };
  }, [active, pane?.id, pane?.rootRef]);
  return slot;
}

function useFinderSingleSlot(active: boolean) {
  const [slot, setSlot] = useState<HTMLElement | null>(null);
  useLayoutEffect(() => {
    if (!active) {
      setSlot(null);
      return;
    }
    const workbench = document.querySelector<HTMLElement>("[data-workbench]");
    const sync = () => {
      const target = document.querySelector<HTMLElement>('[data-workbench][data-finder-single="true"] [data-wb-finder-inline-slot]');
      setSlot(target);
    };
    sync();
    if (!workbench || typeof MutationObserver === "undefined") return;
    const observer = new MutationObserver(sync);
    observer.observe(workbench, { attributes: true, attributeFilter: ["data-finder-single"] });
    return () => observer.disconnect();
  }, [active]);
  return slot;
}

/**
 * Pointer-captured column resizer. Dragging updates the width live, releasing
 * commits it to the stored preference; keyboard and double-click provide the
 * same reach without a pointer.
 */
function TreeResizeHandle({
  maxWidth,
  width,
  onPreview,
  onCommit,
  label
}: {
  maxWidth: number;
  width: number;
  onPreview: (width: number) => void;
  onCommit: (width: number) => void;
  label: string;
}) {
  const drag = useRef<{ x: number; width: number } | null>(null);
  // The last previewed width also lives in a ref so a pointerup that arrives in
  // the same task as the final pointermove still commits the newest value.
  const latest = useRef(width);
  latest.current = width;
  const endDrag = (event: React.PointerEvent<HTMLDivElement>) => {
    drag.current = null;
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
  };
  return (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      aria-valuenow={width}
      aria-valuemin={TREE_WIDTH_MIN}
      aria-valuemax={maxWidth}
      tabIndex={0}
      className="file-library-tree-resizer"
      onPointerDown={(event) => {
        event.preventDefault();
        event.currentTarget.setPointerCapture(event.pointerId);
        drag.current = { x: event.clientX, width };
      }}
      onPointerMove={(event) => {
        if (!drag.current) return;
        const next = Math.min(maxWidth, drag.current.width + (event.clientX - drag.current.x));
        latest.current = next;
        onPreview(next);
      }}
      onPointerUp={(event) => {
        if (!drag.current) return;
        const committed = latest.current;
        endDrag(event);
        onCommit(committed);
      }}
      // A cancelled gesture (Escape, OS interruption) must not keep the
      // previewed width: restore the width the drag started from.
      onPointerCancel={(event) => {
        if (!drag.current) return;
        const original = drag.current.width;
        endDrag(event);
        onPreview(original);
      }}
      onLostPointerCapture={() => {
        if (!drag.current) return;
        const original = drag.current.width;
        drag.current = null;
        onPreview(original);
      }}
      onDoubleClick={() => onCommit(TREE_WIDTH_DEFAULT)}
      onKeyDown={(event) => {
        const step = event.shiftKey ? 24 : 8;
        if (event.key === "ArrowLeft") { event.preventDefault(); onCommit(width - step); }
        else if (event.key === "ArrowRight") { event.preventDefault(); onCommit(Math.min(maxWidth, width + step)); }
        else if (event.key === "Home") { event.preventDefault(); onCommit(TREE_WIDTH_DEFAULT); }
      }}
    />
  );
}

export function focusLocalFileLibrarySearch(
  event: globalThis.KeyboardEvent,
  surface: Pick<FileLibraryCommandBarSurface, "enabled" | "searchInputRef"> | null,
  accelerator: string = FILE_SHORTCUTS.folderFilterShortcut,
  platform: NodeJS.Platform | "browser" = event.metaKey ? "darwin" : "browser"
) {
  if (event.keyCode === 229 || document.querySelector('[aria-modal="true"]') || event.isComposing || event.defaultPrevented) return false;
  if (event.altKey || isFileLibraryShortcutExcludedTarget(event.target)) return false;
  const isSlash = event.key === "/" && !event.ctrlKey && !event.metaKey && !event.shiftKey;
  if (!isSlash && !matchesAcceleratorEvent(event, accelerator, platform)) return false;
  const input = surface?.enabled ? surface.searchInputRef.current : null;
  if (!input) return false;
  event.preventDefault();
  input.focus();
  input.select();
  return true;
}

type WorkspaceCommandBarProps = {
  fixtureControls?: ReactNode;
  /** Kept for the internal Library/Browse projection; no user-visible switch. */
  mode: FileLibraryMode;
  targetLabel: string;
  canGoBack: boolean;
  canGoForward: boolean;
  onBack: () => void;
  onForward: () => void;
  navigationOpen?: boolean;
  onNavigationToggle?: () => void;
  navigationToggleRef?: RefObject<HTMLButtonElement | null>;
  hideNavigationToggle?: boolean;
  localSearch?: ReactNode;
  sourceActions?: ReactNode;
  /** 已载入条目数，头部「N 项」（原型在排序图标左侧） */
  count?: number;
  viewMode?: WorkspaceViewMode;
  onViewModeChange?: (viewMode: WorkspaceViewMode) => void;
  onSyncViewToAllPanes?: (viewMode: WorkspaceViewMode) => void;
  /** Passed in rather than read from context so the bar stays renderable in
   * isolation; the column mode is a macOS browsing form. */
  platform?: string;
  contextOpen?: boolean;
  onContextToggle?: () => void;
  dockedNavigationSlot?: HTMLElement;
  dockedInspectorSlot?: HTMLElement;
  t: ReturnType<typeof useI18nContext>["t"];
};

/**
 * ADR-0016: the ordinary Files workspace exposes one user-visible mode.
 * Browse is the only presented content surface, so the previous Library /
 * Browse Folder tablist is intentionally absent. Managed Library keeps its
 * components, backend query authority, selection, tags and Saved Views; it is
 * simply no longer a first-class switch in the normal file manager chrome.
 */
export function WorkspaceCommandBar({
  fixtureControls,
  mode,
  targetLabel,
  canGoBack,
  canGoForward,
  onBack,
  onForward,
  navigationOpen = false,
  onNavigationToggle = () => undefined,
  navigationToggleRef,
  hideNavigationToggle = false,
  localSearch,
  sourceActions,
  count,
  viewMode = "list",
  onViewModeChange,
  onSyncViewToAllPanes,
  platform,
  contextOpen = false,
  onContextToggle = () => undefined,
  dockedNavigationSlot,
  dockedInspectorSlot,
  t
}: WorkspaceCommandBarProps) {
  const pane = usePane();
  const queryMenuRef = useRef<HTMLDetailsElement | null>(null);
  const navigationToggle = (
    <button
      ref={navigationToggleRef}
      className="file-library-command-button file-library-nav-toggle"
      type="button"
      aria-label={navigationOpen ? t("fileLibraryNavigationClose") : t("fileLibraryNavigationOpen")}
      aria-expanded={navigationOpen}
      aria-controls={pane ? `file-library-navigation-slot-${pane.id}` : "file-library-navigation-slot"}
      data-file-library-nav-toggle="true"
      onClick={onNavigationToggle}
    >
      {navigationOpen ? <PanelLeftClose size={15} aria-hidden="true" /> : <PanelLeftOpen size={15} aria-hidden="true" />}
      <span>{t("fileLibraryNavigationLabel")}</span>
    </button>
  );
  const inspectorToggle = (
    <button
      className="file-library-command-button file-library-context-toggle"
      type="button"
      aria-label={contextOpen ? t("fileLibraryContextClose") : t("fileLibraryContextOpen")}
      aria-expanded={contextOpen}
      aria-pressed={contextOpen}
      data-file-library-context-toggle="true"
      onClick={onContextToggle}
    >
      {contextOpen ? <PanelRightClose size={15} aria-hidden="true" /> : <PanelRightOpen size={15} aria-hidden="true" />}
      <span>{t("fileLibraryContextLabel")}</span>
    </button>
  );

  return (
    <div className="file-library-command-bar" role="toolbar" aria-label={t("fileLibraryToolbarLabel")} data-file-library-presented-mode={mode}>
      {fixtureControls}
      <div className="file-library-command-group file-library-history-controls">
        <button
          className="file-library-command-button"
          type="button"
          aria-label={t("fileLibraryBack")}
          disabled={!canGoBack}
          onClick={onBack}
        >
          <ArrowLeft size={15} aria-hidden="true" />
          <span>{t("fileLibraryBack")}</span>
        </button>
        <button
          className="file-library-command-button"
          type="button"
          aria-label={t("fileLibraryForward")}
          disabled={!canGoForward}
          onClick={onForward}
        >
          <ArrowRight size={15} aria-hidden="true" />
          <span>{t("fileLibraryForward")}</span>
        </button>
      </div>

      {hideNavigationToggle ? null : dockedNavigationSlot ? createPortal(
        <div className="wb-tab-panel-control" data-toolbar-pane={pane?.id}>{navigationToggle}</div>,
        dockedNavigationSlot
      ) : navigationToggle}
      <div className="file-library-command-target" title={targetLabel} aria-label={targetLabel}>
        <span className="file-library-command-target-label">{targetLabel}</span>
        {platform === "darwin" ? <ChevronDown size={12} className="fx-target-caret" aria-hidden="true" /> : null}
      </div>

      {localSearch ? <div className="file-library-command-search" data-file-library-command-search="true">{localSearch}</div> : null}
      {count !== undefined && platform !== "darwin" && !pane?.wideMultiPane ? (
        <span className="file-library-command-count" data-file-library-command-count={count}>
          {t("statusItems").replace("{count}", String(count))}
        </span>
      ) : null}
      {sourceActions ? mode === "library" ? <div className="file-library-command-actions" data-file-library-source-actions="true">{sourceActions}</div> : (
        <>
          <details ref={queryMenuRef} className="file-library-query-menu" data-file-library-query-menu onBlur={(event) => {
            if (!event.currentTarget.contains(event.relatedTarget)) event.currentTarget.open = false;
          }} onKeyDown={(event) => {
            if (event.key === "Escape" && !event.defaultPrevented) {
              event.preventDefault(); event.currentTarget.open = false;
              event.currentTarget.querySelector("summary")?.focus();
            }
          }}>
            <summary className="file-library-command-button" aria-label={t("fileLibrarySortFilter")} title={t("fileLibrarySortFilter")}><Filter size={14} aria-hidden="true" /></summary>
            <div className="file-library-command-actions" data-file-library-source-actions="true">
              {sourceActions}
              {onSyncViewToAllPanes ? (
                <button
                  type="button"
                  className="file-library-command-button zc-sync-panes-btn"
                  data-wb-sync-views="true"
                  onClick={() => onSyncViewToAllPanes(viewMode)}
                >
                  <span aria-hidden="true">⇄</span>
                  <span>{t("fileLibrarySyncViewToAllPanes")}</span>
                </button>
              ) : null}
            </div>
          </details>
          <button
            type="button"
            className="file-library-command-button file-library-sort-quick-btn"
            aria-label={t("u3Sort")}
            title={t("u3Sort")}
            onClick={() => {
              const details = queryMenuRef.current;
              if (!details) return;
              details.open = !details.open;
              if (details.open) {
                requestAnimationFrame(() => details.querySelector<HTMLElement>("[data-browse-sort]")?.focus());
              }
            }}
          >
            <ArrowDownWideNarrow size={14} aria-hidden="true" />
          </button>
        </>
      ) : null}

      <div className="file-library-view-switch" role="group" aria-label={t("fileLibraryViewModeLabel")} data-file-library-view-mode={viewMode}>
        <button
          className="file-library-command-button"
          type="button"
          aria-label={t("fileLibraryViewList")}
          aria-pressed={viewMode === "list"}
          data-file-library-view="list"
          onClick={() => onViewModeChange?.("list")}
        >
          <List size={15} aria-hidden="true" />
          <span>{t("fileLibraryViewList")}</span>
        </button>
        <button
          className="file-library-command-button"
          type="button"
          aria-label={t("fileLibraryViewGrid")}
          aria-pressed={viewMode === "grid"}
          data-file-library-view="grid"
          onClick={() => onViewModeChange?.("grid")}
        >
          <Grid2X2 size={15} aria-hidden="true" />
          <span>{t("fileLibraryViewGrid")}</span>
        </button>
        {/* Finder-style columns are a macOS browsing form, not a replacement
         * for independent panes: the pane keeps its own navigation stack. */}
        {platform === "darwin" ? (
          <button
            className="file-library-command-button"
            type="button"
            aria-label={t("fileLibraryViewColumns")}
            aria-pressed={viewMode === "columns"}
            data-file-library-view="columns"
            onClick={() => onViewModeChange?.("columns")}
          >
            <Columns3 size={15} aria-hidden="true" />
            <span>{t("fileLibraryViewColumns")}</span>
          </button>
        ) : null}
      </div>

      <span className="file-library-more-slot" data-wb-more-slot={(!pane || pane.focused) ? "active" : undefined} />

      {dockedInspectorSlot ? createPortal(
        <div className="wb-tab-panel-control wb-tab-inspector-control" data-toolbar-pane={pane?.id}>{inspectorToggle}</div>,
        dockedInspectorSlot
      ) : inspectorToggle}
    </div>
  );
}

function LibrarySourceSlot() {
  return (
    <div className="file-library-library-adapter" data-library-migration-adapter="library-source-owner" data-library-source-slot="library">
      <LibraryMode />
    </div>
  );
}

function PanePreviewLifecycle() {
  const pane = usePane(); const { controller } = usePreviewExperience();
  const register = pane?.registerPreview;
  useEffect(() => { register?.(controller); return () => register?.(null); }, [controller, register]);
  useEffect(() => { if (pane && !pane.focused) controller.close("escape"); }, [controller, pane?.focused]);
  return null;
}
