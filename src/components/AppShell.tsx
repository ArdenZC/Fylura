import {
  Brush,
  ChevronRight,
  Clock3,
  Cloud,
  Cpu,
  HardDrive,
  House,
  Inbox,
  Folder,
  LoaderCircle,
  LockKeyhole,
  Minus,
  PanelLeft,
  PanelLeftClose,
  PanelLeftOpen,
  Radar,
  RotateCw,
  Search,
  Settings,
  Sparkles,
  Square,
  Trash2,
  TriangleAlert,
  X,
  Zap
} from "lucide-react";
import { useRailMotion } from "./motion/useRailMotion";
import { useAppearance } from "../appearance/preferences";
import { lazy, memo, Suspense, useCallback, useDeferredValue, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { tauriApi } from "../api/tauriApi";
import { CommandModal, type SpotlightRecentFileItem } from "./CommandModal";
import { OnboardingDialog } from "./OnboardingDialog";
import { requestOnboardingReopen } from "./onboardingReopen";
import { ViewErrorBoundary } from "./ErrorBoundary";
import { AmbientMesh, CloseChoiceDialog, WorkspaceTopActions } from "./ShellChrome";
import { BrandMark } from "./ui/BrandMark";
import { PressMotion } from "./motion/PressMotion";
import { SegmentedMotion } from "./motion/SegmentedMotion";
import { CountBadge } from "./motion/CountBadge";
import { prepareWorkspaceText } from "../utils/prepareWorkspaceText";
import { playOverlayEnter, playOverlayExit, playLibraryEnter, playPageEnter, prefersReducedMotion } from "../utils/motion";
import { AppearanceLayer } from "../appearance/AppearanceLayer";
import { requestBatchRename, requestSettingsSection } from "./spotlight/commandRegistry";
import { useCommandContext, useI18nContext, useNavigationContext, useThemeContext, useWindowContext } from "../contexts/AppContexts";
import { useAppStore } from "../store/useAppStore";
import { useWatcherStatusStore } from "../store/useWatcherStatusStore";
import { deriveWatcherPresentation, watcherPresentationNeedsAttention } from "../utils/watcherPresentation";
import { mountedLocations } from "../views/fileLibrary/navigation/mountedLocations";
import { useFileManagementStore } from "../views/fileLibrary/management/fileManagementStore";
import { useFileLibraryStore } from "../store/useFileLibraryStore";
import { useFileLibraryInspectorStore, useFileLibrarySelectionStore } from "../store/useFileLibraryV2Store";
import { organizationPlanPendingReview, useOrganizationPlanStore } from "../store/useOrganizationPlanStore";
import { useOperationQueueStore } from "../store/useOperationQueueStore";
import { isActiveCleanupTrashItem, isActiveSafeTrashLog } from "../views/history/historyModel";
import { useBackgroundIndexerStore } from "../store/useBackgroundIndexerStore";
import { resolveAIProcessingMode, useAIProcessingModeStore, type AIProcessingModeState } from "../store/useAIProcessingModeStore";
import type { DashboardStats, LibraryScope } from "../types/domain";
import type { Translator, View } from "../types/ui";
import { formatDate } from "../utils/format";
import { cn, focusVisibleState, statusToast, toastTone } from "../utils/tw";
import { libraryScopeLabel, readableError } from "../utils/viewHelpers";
import { projectAcceptedFileLibraryActivation } from "../utils/fileLibraryActivation";
import { useSearchNavigationHandoff } from "../hooks/useSearchNavigationHandoff";
import type { SearchContinuation } from "../api/windowApi";
import { FileLibraryExperienceProvider, useFileLibraryExperience } from "../views/fileLibrary/FileLibraryExperienceProvider";
import { ScannerView } from "../views/scanner/ScannerView";
import { PageHeader, pageFrame, softPanel, viewStage } from "../views/shared/ui";
import { APP_SHELL_CONTENT_ID, ModalHost, acquireMainDepth } from "./modal/ModalPortal";

const StorageCleanupView = lazy(() => import("../views/cleanup/StorageCleanupView").then((module) => ({ default: module.StorageCleanupView })));
const OrganizeSuggestionsView = lazy(() => import("../views/organize/OrganizeSuggestionsView").then((module) => ({ default: module.OrganizeSuggestionsView })));
const loadFileLibraryWorkspace = () => import("../views/fileLibrary/FileLibraryWorkspace");
const FileLibraryWorkspace = lazy(() => loadFileLibraryWorkspace().then((module) => ({ default: module.FileLibraryWorkspace })));
const TimelineView = lazy(() => import("../views/timeline/TimelineView").then((module) => ({ default: module.TimelineView })));
const AutomationWorkspace = lazy(() => import("../views/automation/AutomationWorkspace").then((module) => ({ default: module.AutomationWorkspace })));
const RestoreView = lazy(() => import("../views/restore/RestoreView").then((module) => ({ default: module.RestoreView })));
const loadSettingsView = () => import("../views/settings/SettingsView");
const SettingsView = lazy(() => loadSettingsView().then((module) => ({ default: module.SettingsView })));

// Import only code for the pressed destination. Click still owns mounting,
// including data requests. React.lazy handles any failure on actual navigation.
function warmNavigationTarget(id: NavItemId) {
  if (id === "settings") void loadSettingsView().catch(() => undefined);
  if (id === "library") {
    void Promise.allSettled([
      loadFileLibraryWorkspace(),
      import("../views/fileLibrary/browse/BrowseMode")
    ]);
  }
}

const appRoot = cn(pageFrame, "zc-app-frame");
const searchWindowRoot =
  "relative h-full w-full overflow-hidden bg-transparent text-[var(--zc-text-primary)]";
const noDrag = "[-webkit-app-region:no-drag]";
const viewStageClass = viewStage;

/**
 * Shared presentation hooks. Kept as named constants so the shell retheming
 * stays a one-line change and the design contract remains inspectable.
 */
const spotlightButton = "zc-titlebar-search";
export const windowsControlButton = "zc-window-control";
export const windowsCloseButton = "zc-window-control zc-window-control-close";

function sidebarWindowAction(action: "close" | "minimize" | "maximize") {
  return action === "close" ? windowsCloseButton : windowsControlButton;
}

type NavItemId = View | "global-search";
type NavItem = { id: NavItemId; label: string; icon: typeof Radar; action?: "open_search" };
type NavGroup = { id: "primary" | "advanced" | "settings"; label: string; items: NavItem[] };

/**
 * Three-state sidebar: expanded (216), icon rail (64) and hidden.
 *
 * The toggle walks expanded → rail → hidden → expanded so every state stays
 * reachable from one predictable control, and its label always states what
 * the next click does.
 */
export type SidebarMode = "expanded" | "rail" | "hidden";

export function resolveSidebarMode(hidden: boolean, rail: boolean): SidebarMode {
  if (hidden) return "hidden";
  return rail ? "rail" : "expanded";
}

export function nextSidebarMode(mode: SidebarMode): SidebarMode {
  if (mode === "expanded") return "rail";
  if (mode === "rail") return "hidden";
  return "expanded";
}

export function sidebarToggleLabel(mode: SidebarMode, t: Translator) {
  if (mode === "expanded") return t("shellCollapseSidebar");
  if (mode === "rail") return t("shellHideSidebar");
  return t("shellShowSidebar");
}

/**
 * Narrow windows converge to the icon rail: the global navigation stays
 * reachable without eating the file list's width. The stored preference is not
 * overwritten, so widening the window restores the user's own choice.
 */
const NARROW_RAIL_QUERY = "(max-width: 1180px)";

export function useNarrowRail() {
  const [narrow, setNarrow] = useState(() => {
    try { return window.matchMedia(NARROW_RAIL_QUERY).matches; } catch { return false; }
  });
  useEffect(() => {
    let query: MediaQueryList;
    try { query = window.matchMedia(NARROW_RAIL_QUERY); } catch { return; }
    const update = () => setNarrow(query.matches);
    update();
    query.addEventListener("change", update);
    return () => query.removeEventListener("change", update);
  }, []);
  return narrow;
}

export function AppShell() {
  const { isSearchMode, setIsCommandOpen, hotkeyLabel, isCommandOpen, platform } = useCommandContext();
  const { isCloseChoiceOpen, onCancelCloseChoice, requestClose, resolveCloseChoice } = useWindowContext();
  const { view, setView } = useNavigationContext();
  const [hasOpenedLibrary, setHasOpenedLibrary] = useState(view === "library");
  const [continuation, setContinuation] = useState<SearchContinuation>();
  useLayoutEffect(() => { if (!isCommandOpen) setContinuation(undefined); }, [isCommandOpen]);
  const continueSearch = useCallback((seed: SearchContinuation) => {
    setContinuation(seed);
    setIsCommandOpen(true);
  }, [setIsCommandOpen]);
  useEffect(() => { if (view === "library") setHasOpenedLibrary(true); }, [view]);
  // The spotlight is not a ModalPortal, so it participates in the same main
  // depth counter explicitly.
  useEffect(() => (isCommandOpen ? acquireMainDepth() : undefined), [isCommandOpen]);
  const viewStageRef = useRef<HTMLDivElement | null>(null);
  const viewMotionReadyRef = useRef(false);
  useLayoutEffect(() => {
    if (!viewMotionReadyRef.current) {
      viewMotionReadyRef.current = true;
      return;
    }
    if (view === "library" && platform === "win32" && viewStageRef.current
      && document.documentElement.dataset.appearance === "liquid") {
      return playLibraryEnter(viewStageRef.current);
    }
    playPageEnter(viewStageRef.current);
  }, [view]);
  const { language, t } = useI18nContext();
  const firstOverview = useRef(view === "scanner");
  useLayoutEffect(() => {
    const initial = firstOverview.current;
    firstOverview.current = false;
    if (!isSearchMode && platform === "win32" && language === "zh") return prepareWorkspaceText(t, initial);
  }, [isSearchMode, platform, language, t]);
  const stats = useFileLibraryStore((state) => state.stats);
  const scope = useFileLibraryStore((state) => state.scope);
  const sidebarHidden = useAppStore((state) => state.sidebarHidden);
  const sidebarRail = useAppStore((state) => state.sidebarRail);
  const setSidebarHidden = useAppStore((state) => state.setSidebarHidden);
  const setSidebarRail = useAppStore((state) => state.setSidebarRail);
  const { effectiveTheme } = useThemeContext();
  const density = useAppStore((state) => state.density);
  const previewActionCount = useOrganizationPlanStore((state) => organizationPlanPendingReview(state.plans, state.activePlan));
  const executionIntent = useOperationQueueStore((state) => state.executionIntent);
  const spotlightTriggerRef = useRef<HTMLButtonElement | null>(null);
  const requestCloseRef = useRef(requestClose);
  requestCloseRef.current = requestClose;

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void tauriApi.onMainWindowCloseRequested(() => requestCloseRef.current()).then((dispose) => {
      if (disposed) dispose();
      else unlisten = dispose;
    }).catch((error) => {
      if (!disposed) console.error("Main window close listener failed", error);
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  const groups = useMemo(() => navGroups(t), [t]);
  const activeLabel = view === "automation"
    ? t("automationIntentWorkspaceTitle")
    : groups.flatMap((group) => group.items).find((item) => item.id === view)?.label ?? viewLabel(view, t);
  const scopeText = libraryScopeLabel(scope, t("allIndexedFiles"), t("noFolderSelected"));
  const headingDescription = viewDescription(view, stats, scope, scopeText, view === "preview" && executionIntent?.source === "organize" ? executionIntent.allowedPreviewIds.size : previewActionCount, t);
  const storedSidebarMode = resolveSidebarMode(sidebarHidden, sidebarRail);
  const narrow = useNarrowRail();
  const sidebarMode: SidebarMode = storedSidebarMode === "hidden"
    ? "hidden"
    : narrow ? "rail" : storedSidebarMode;

  const cycleSidebar = useCallback(() => {
    // Narrow windows only swap between the rail and full hiding; the rail is
    // already the widest presentation that fits.
    const next = narrow
      ? (sidebarMode === "hidden" ? "rail" : "hidden")
      : nextSidebarMode(sidebarMode);
    setSidebarHidden(next === "hidden");
    setSidebarRail(next === "rail");
  }, [narrow, setSidebarHidden, setSidebarRail, sidebarMode]);

  return (
    <FileLibraryExperienceProvider active={!isSearchMode && (view === "library" || hasOpenedLibrary)} prepareLocations>
      {!isSearchMode && <SearchLibraryHandoff continueSearch={continueSearch} />}
      {isSearchMode ? <SearchWindow /> : (
        <div className={appRoot} data-density={density} data-platform={platform === "darwin" ? "macos" : platform}>
          <AppearanceLayer
            dark={effectiveTheme === "dark"}
            prepareRaster={platform === "win32" && !hasOpenedLibrary && view !== "library"}
          />
          <PressMotion />
          <SegmentedMotion />
          <AmbientMesh />
          <div id={APP_SHELL_CONTENT_ID} className="zc-shell">
            <Titlebar
              mode={sidebarMode}
              onCycleSidebar={cycleSidebar}
              activeLabel={activeLabel}
              context={topbarContext(view, t)}
              spotlightTriggerRef={spotlightTriggerRef}
              hotkeyLabel={hotkeyLabel}
              onOpenSearch={() => setIsCommandOpen(true)}
              t={t}
            />
            <div className="zc-shell-body" data-sidebar-mode={sidebarMode}>
              <Sidebar
                groups={groups}
                mode={sidebarMode}
                canExpand={!narrow}
                onExpand={() => { setSidebarHidden(false); setSidebarRail(false); }}
              />
              <div className="zc-app-workspace">
                <main data-workspace-view={view} data-flush={view === "library" || view === "settings" ? "true" : undefined}>
                  {view !== "library" && view !== "settings" && view !== "automation" && view !== "scanner" ? (
                    <ShellViewHeading
                      view={view}
                      activeLabel={activeLabel}
                      headingDescription={headingDescription}
                      actions={view === "organize" ? (
                        <button
                          type="button"
                          className={cn("zc-quiet-pill", focusVisibleState)}
                          onClick={() => window.dispatchEvent(new CustomEvent("zc:organize-regenerate"))}
                        >
                          <RotateCw size={13.5} aria-hidden="true" />
                          <span>{language === "en" ? "Regenerate suggestions" : "重新生成建议"}</span>
                        </button>
                      ) : view === "cleanup" ? (
                        <div className="flex flex-wrap items-center gap-2">
                          <button type="button" className={cn("zc-quiet-pill", focusVisibleState)} onClick={() => setView("safe_trash")}>
                            {t("openSafeTrash")}
                          </button>
                        </div>
                      ) : view === "safe_trash" ? (
                        <div className="flex flex-wrap items-center gap-2">
                          <button
                            type="button"
                            className={cn("zc-quiet-text-btn", focusVisibleState)}
                            onClick={() => setView("restore")}
                          >
                            {t("safeTrashViewHistory")}
                          </button>
                          <button
                            type="button"
                            className={cn("zc-quiet-pill", focusVisibleState)}
                            onClick={() => window.dispatchEvent(new CustomEvent("zc:trash-refresh"))}
                          >
                            <RotateCw size={13.5} aria-hidden="true" />
                            <span>{t("safeTrashRefresh")}</span>
                          </button>
                        </div>
                      ) : view === "restore" ? (
                        <div className="flex flex-wrap items-center gap-2">
                          <button type="button" className={cn("zc-quiet-text-btn", focusVisibleState)} onClick={() => setView("safe_trash")}>
                            {t("openSafeTrash")}
                          </button>
                          <button
                            type="button"
                            className={cn("zc-quiet-pill", focusVisibleState)}
                            onClick={() => {
                              const payload = JSON.stringify(useOperationQueueStore.getState().operationLogs, null, 2);
                              const blob = new Blob([payload], { type: "application/json;charset=utf-8" });
                              const url = URL.createObjectURL(blob);
                              const anchor = document.createElement("a");
                              anchor.href = url;
                              anchor.download = `fylura-history-${new Date().toISOString().slice(0, 10)}.json`;
                              anchor.click();
                              window.setTimeout(() => URL.revokeObjectURL(url), 1000);
                            }}
                          >
                            {t("historyExportRecords")}
                          </button>
                        </div>
                      ) : undefined}
                    />
                  ) : null}
                  <ToastContainer />
                  <div className={viewStageClass} ref={viewStageRef}>
                    {(hasOpenedLibrary || view === "library") && <div hidden={view !== "library"} className="h-full min-h-0 min-w-0">
                      <ViewErrorBoundary>
                        <Suspense fallback={<ViewLoading />}>
                          <LibraryStage active={view === "library"} />
                        </Suspense>
                      </ViewErrorBoundary>
                    </div>}
                    {view !== "library" && <ViewErrorBoundary key={view}>
                      <AppViewContent />
                    </ViewErrorBoundary>}
                  </div>
                </main>
              </div>
            </div>
            {isCommandOpen && <CommandLauncher continuation={continuation} restoreFocusRef={spotlightTriggerRef} />}
            {isCloseChoiceOpen && (
              <CloseChoiceDialog t={t} onCancel={onCancelCloseChoice} onChoose={resolveCloseChoice} />
            )}
            <OnboardingDialog />
          </div>
          <ModalHost />
        </div>
      )}
    </FileLibraryExperienceProvider>
  );
}

/**
 * One 44px glass titlebar replaces the previous two stacked bars (a 38px
 * window chrome plus a 46px workspace header). It carries the app mark, the
 * current route breadcrumb, the only global search entry, display controls and
 * the platform window cluster.
 */
export function Titlebar({
  mode,
  onCycleSidebar,
  activeLabel,
  context,
  spotlightTriggerRef,
  hotkeyLabel,
  onOpenSearch,
  t
}: {
  mode: SidebarMode;
  onCycleSidebar: () => void;
  activeLabel: string;
  context: string;
  spotlightTriggerRef: React.RefObject<HTMLButtonElement | null>;
  hotkeyLabel: string;
  onOpenSearch: () => void;
  t: Translator;
}) {
  const { isWindows } = useWindowContext();
  const label = sidebarToggleLabel(mode, t);

  return (
    <header className="zc-titlebar" aria-label={t("appName")}>
      <div className="zc-titlebar-lead">
        {!isWindows && <MacWindowControls />}
        <button
          type="button"
          className={cn("zc-titlebar-toggle", noDrag)}
          data-sidebar-mode={mode}
          aria-label={label}
          title={label}
          aria-expanded={mode !== "hidden"}
          aria-controls={mode === "hidden" ? undefined : "zc-main-sidebar"}
          onClick={onCycleSidebar}
        >
          {mode === "expanded" ? <PanelLeftClose size={16} /> : mode === "rail" ? <PanelLeft size={16} /> : <PanelLeftOpen size={16} />}
        </button>
        <div className="zc-titlebar-crumb">
          <strong>{activeLabel}</strong>
          <span aria-hidden="true">/</span>
          <span>{context}</span>
        </div>
      </div>
      <div className="flex min-w-0 items-center justify-center">
        <button ref={spotlightTriggerRef} className={cn(spotlightButton, noDrag)} onClick={onOpenSearch}>
          <Search size={15} aria-hidden="true" />
          <span className="min-w-0 truncate text-left">{t("topbarSearch")}</span>
          <kbd>{hotkeyLabel}</kbd>
        </button>
      </div>
      <div className="zc-titlebar-trail">
        <WorkspaceTopActions />
        {isWindows && <WindowsControls />}
      </div>
    </header>
  );
}

function SearchWindow() {
  return (
    <div className={searchWindowRoot}>
      <CommandLauncher standalone />
    </div>
  );
}

function CommandLauncher({
  standalone = false,
  continuation,
  restoreFocusRef
}: {
  continuation?: SearchContinuation;
  standalone?: boolean;
  restoreFocusRef?: React.RefObject<HTMLElement | null>;
}) {
  const { commandInputRef, setIsCommandOpen, platform } = useCommandContext();
  const { view, setView, onError } = useNavigationContext();
  const { t } = useI18nContext();
  const { controller } = useFileLibraryExperience();
  const activeSurface = useFileManagementStore(state => !standalone && view === "library" ? state.surface : null);
  const folder = activeSurface?.();
  const filterCurrentFolder = folder?.visible && folder.browse && folder.folderFilterRef?.current ? (text: string) => {
    const current = useFileManagementStore.getState().surface?.();
    const input = current?.folderFilterRef?.current;
    if (!input?.isConnected || !current?.visible || !current.browseSource || !current.browse ||
        current.browse.sessionId !== folder.browse?.sessionId ||
        current.browse.pathRef.id !== folder.browse.pathRef.id ||
        current.folderFilterRef !== folder.folderFilterRef) return null;
    current.browseSource.setQueryText(text);
    return input;
  } : undefined;
  const isBackgroundIndexing = useBackgroundIndexerStore((state) => state.isBackgroundIndexing);
  const currentBackgroundRoot = useBackgroundIndexerStore((state) => state.currentRoot);
  const pendingBackgroundRoots = useBackgroundIndexerStore((state) => state.pendingRoots.length);
  const setSelectedFileId = useFileLibraryStore((state) => state.setSelectedFileId);
  const openGlobalEntry = useOpenSearchParent();
  const [recentFiles, setRecentFiles] = useState<SpotlightRecentFileItem[]>([]);
  const activateFileLibraryFile = useCallback(
    (fileId: string) => projectAcceptedFileLibraryActivation(fileId, {
      setExplicitSelection: useFileLibrarySelectionStore.getState().setExplicit,
      loadDetail: useFileLibraryInspectorStore.getState().loadDetail
    }),
    []
  );

  useEffect(() => {
    if (standalone) return;
    let disposed = false;
    void tauriApi.getPagedFiles(12, 0).then((res) => {
      if (disposed) return;
      const items = (res?.files ?? [])
        .filter((item) => !item.is_stale)
        .sort((a, b) => Date.parse(b.modified_at || "") - Date.parse(a.modified_at || ""))
        .slice(0, 5)
        .map((item) => ({
          id: item.id,
          name: item.name,
          path: item.path,
          extension: item.extension || "",
          managed: true
        }));
      setRecentFiles(items);
    }).catch(() => undefined);
    return () => { disposed = true; };
  }, [standalone]);

  const commandClosingRef = useRef(false);
  function closeCommand() {
    if (standalone || commandClosingRef.current) return;
    commandClosingRef.current = true;
    const dialog = document.querySelector<HTMLElement>("[data-command-modal]");
    const finish = () => {
      commandClosingRef.current = false;
      setIsCommandOpen(false);
    };
    if (!dialog || prefersReducedMotion()) {
      finish();
      return;
    }
    dialog.setAttribute("data-closing", "true");
    dialog.getAnimations().forEach((animation) => animation.cancel());
    void playOverlayExit(dialog, "modal").then(finish);
  }

  const revealRecentInBrowse = useCallback((file: SpotlightRecentFileItem) => {
    const slash = Math.max(file.path.lastIndexOf("/"), file.path.lastIndexOf("\\"));
    const folderPath = slash > 0 ? file.path.slice(0, slash) : file.path;
    setSelectedFileId(file.id);
    activateFileLibraryFile(file.id);
    setView("library");
    void controller.openBrowse({
      platform: platform === "darwin" ? "macos" : "windows",
      routingHint: folderPath
    }).catch(() => undefined);
    closeCommand();
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activateFileLibraryFile, controller, platform, setSelectedFileId, setView]);

  return (
    <CommandModal
      continuation={continuation}
      inputRef={commandInputRef}
      setView={setView}
      setSelectedFileId={setSelectedFileId}
      openGlobalEntry={openGlobalEntry}
      activateFileLibraryFile={activateFileLibraryFile}
      onFilterCurrentFolder={filterCurrentFolder}
      onClose={closeCommand}
      platform={platform}
      t={t}
      onError={onError}
      standalone={standalone}
      restoreFocusRef={restoreFocusRef}
      recentFiles={standalone ? undefined : recentFiles}
      onOpenRecentFile={standalone ? undefined : revealRecentInBrowse}
      onRevealRecentFile={standalone ? undefined : revealRecentInBrowse}
      onOpenBatchRename={standalone ? undefined : () => {
        setView("library");
        requestBatchRename();
        closeCommand();
      }}
      backgroundStatus={{
        isRunning: isBackgroundIndexing,
        currentRoot: currentBackgroundRoot,
        pending: pendingBackgroundRoots
      }}
    />
  );
}

function MacWindowControls() {
  const { handleWindowAction } = useWindowContext();
  const { t } = useI18nContext();

  return (
    <div role="group" className={cn("zc-mac-controls", noDrag)} aria-label={t("windowControls")}>
      <button type="button" data-action="close" onClick={() => handleWindowAction("close")} aria-label={t("close")}>
        <X size={9} strokeWidth={3} aria-hidden="true" />
      </button>
      <button type="button" data-action="minimize" onClick={() => handleWindowAction("minimize")} aria-label={t("minimize")}>
        <Minus size={10} strokeWidth={3} aria-hidden="true" />
      </button>
      <button type="button" data-action="maximize" onClick={() => handleWindowAction("maximize")} aria-label={t("maximize")}>
        <svg width="8" height="8" viewBox="0 0 8 8" fill="currentColor" aria-hidden="true"><path d="M1 1h5L1 6zm6 6H2l5-5z" /></svg>
      </button>
    </div>
  );
}

function WindowsControls() {
  const { handleWindowAction } = useWindowContext();
  const { t } = useI18nContext();

  return (
    <div className={cn("zc-window-controls", noDrag)} aria-label={t("windowControls")}>
      <button type="button" className={sidebarWindowAction("minimize")} data-action="minimize" onClick={() => handleWindowAction("minimize")} aria-label={t("minimize")}>
        <Minus size={15} strokeWidth={1.6} />
      </button>
      <button type="button" className={sidebarWindowAction("maximize")} data-action="maximize" onClick={() => handleWindowAction("maximize")} aria-label={t("maximize")}>
        <Square size={11} strokeWidth={1.6} />
      </button>
      <button type="button" className={sidebarWindowAction("close")} data-action="close" onClick={() => handleWindowAction("close")} aria-label={t("close")}>
        <X size={15} strokeWidth={1.6} />
      </button>
    </div>
  );
}

export const Sidebar = memo(function Sidebar({
  groups,
  mode = "expanded",
  canExpand = true,
  onExpand = () => undefined
}: {
  groups: NavGroup[];
  mode?: SidebarMode;
  canExpand?: boolean;
  onExpand?: () => void;
}) {
  const { view, setView } = useNavigationContext();
  const { t } = useI18nContext();
  const previewActionCount = useOrganizationPlanStore((state) => organizationPlanPendingReview(state.plans, state.activePlan));
  const operationLogs = useOperationQueueStore((state) => state.operationLogs);
  const [cleanupTrashItemCount, setCleanupTrashItemCount] = useState<number | null>(null);
  const aiModeStatus = useAIProcessingModeStore((state) => state.status);
  const aiModeSettings = useAIProcessingModeStore((state) => state.settings);
  const aiModeError = useAIProcessingModeStore((state) => state.error);
  const loadAIProcessingMode = useAIProcessingModeStore((state) => state.load);
  const rail = mode === "rail";
  const liquid = useAppearance(state => state.value.style === "liquid");
  const floating = rail && liquid;
  const lens = useRailMotion(floating, view);
  const [hint, setHint] = useState<{ label: string; top: number } | null>(null);
  const hintTimer = useRef<number | undefined>(undefined);
  const clearHint = () => {
    window.clearTimeout(hintTimer.current);
    setHint(null);
  };
  useEffect(() => {
    if (!floating) return;
    window.addEventListener("resize", clearHint);
    return () => {
      window.removeEventListener("resize", clearHint);
      clearHint();
    };
  }, [floating]);

  function railLabel(label: string) {
    if (!rail) return {};
    if (!floating) return { title: label, "aria-label": label };
    const show = (button: HTMLButtonElement) => {
      const rect = button.getBoundingClientRect();
      const sidebar = button.closest("aside");
      if (sidebar) setHint({ label, top: rect.top + rect.height / 2 - sidebar.getBoundingClientRect().top });
    };
    return {
      "aria-label": label,
      onMouseEnter: (event: React.MouseEvent<HTMLButtonElement>) => {
        if (event.buttons) return;
        const button = event.currentTarget;
        hintTimer.current = window.setTimeout(() => show(button), 240);
      },
      onPointerDown: clearHint,
      onMouseLeave: clearHint,
      onFocus: (event: React.FocusEvent<HTMLButtonElement>) => {
        if (event.currentTarget.matches(":focus-visible")) show(event.currentTarget);
      },
      onBlur: clearHint,
      onClickCapture: clearHint,
      onKeyDown: (event: React.KeyboardEvent) => { if (event.key === "Escape") clearHint(); }
    };
  }

  const [wsMenuOpen, setWsMenuOpen] = useState(false);
  const wsMenuRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    void loadAIProcessingMode();
  }, [loadAIProcessingMode]);

  useEffect(() => {
    if (view === "safe_trash" || view === "restore") {
      // Reuse the history view's current generation, including manual refreshes.
      const onCount = (event: Event) => setCleanupTrashItemCount((event as CustomEvent<number | null>).detail);
      window.addEventListener("zc:cleanup-trash-count", onCount);
      return () => window.removeEventListener("zc:cleanup-trash-count", onCount);
    }
    let disposed = false;
    const refreshCleanupCount = () => {
      void tauriApi.listCleanupTrashBatches().then((batches) => {
        if (!disposed) {
          setCleanupTrashItemCount(
            batches.reduce(
              (sum, batch) => sum + (batch.items ? batch.items.filter(isActiveCleanupTrashItem).length : (batch.totalItems ?? 0)),
              0
            )
          );
        }
      }).catch(() => {
        if (!disposed) setCleanupTrashItemCount(null);
      });
    };
    refreshCleanupCount();
    window.addEventListener("zc:safe-trash-updated", refreshCleanupCount);
    return () => {
      disposed = true;
      window.removeEventListener("zc:safe-trash-updated", refreshCleanupCount);
    };
  }, [view]);

  const safeTrashCount = useMemo(() => {
    const moveLogs = operationLogs.filter(isActiveSafeTrashLog).length;
    return cleanupTrashItemCount === null ? 0 : moveLogs + cleanupTrashItemCount;
  }, [cleanupTrashItemCount, operationLogs]);

  useEffect(() => {
    if (!wsMenuOpen) return undefined;
    const close = (event: PointerEvent) => {
      if (event.target instanceof Node && !wsMenuRef.current?.contains(event.target)) setWsMenuOpen(false);
    };
    const esc = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setWsMenuOpen(false);
        wsMenuRef.current?.querySelector<HTMLButtonElement>(".zc-sidebar-account")?.focus();
      }
    };
    document.addEventListener("pointerdown", close);
    document.addEventListener("keydown", esc);
    return () => {
      document.removeEventListener("pointerdown", close);
      document.removeEventListener("keydown", esc);
    };
  }, [wsMenuOpen]);

  useEffect(() => {
    if (floating && wsMenuOpen) wsMenuRef.current?.querySelector<HTMLButtonElement>('[role="menuitem"]')?.focus();
  }, [floating, wsMenuOpen]);

  function openAISettings() {
    openAIProcessingModeSettings(setView, requestSettingsSection);
  }

  return (
    <aside
      id="zc-main-sidebar"
      className="zc-sidebar"
      aria-label={t("appName")}
      aria-hidden={mode === "hidden" ? true : undefined}
      inert={mode === "hidden" ? true : undefined}
      data-sidebar-mode={mode}
    >
      {floating && hint && !wsMenuOpen && <span aria-hidden="true" className="ap-rail-hint" style={{ top: hint.top }}>{hint.label}</span>}
      <div className="zc-sidebar-brand">
        <BrandMark size="sidebar" decorative />
        <div className="zc-sidebar-brand-text">
          <strong>{t("appName")}</strong>
          <span>{t("appTagline")}</span>
        </div>
      </div>
      {rail && canExpand ? (
        <button
          type="button"
          className="zc-sidebar-expand"
          {...railLabel(t("shellShowSidebar"))}
          onClick={onExpand}
        >
          {floating ? <><BrandMark size="sidebar" decorative /><PanelLeftOpen size={19} aria-hidden="true" /></> : <ChevronRight size={13} aria-hidden="true" />}
        </button>
      ) : null}
      <nav onScroll={clearHint} className="zc-sidebar-nav" aria-label={t("mainNavigationLabel")}>
        {floating && <span ref={lens} className="ap-rail-lens" aria-hidden="true"><span className="ap-rail-reflection" /></span>}
        {groups.map((group) => (
          <section className="zc-nav-group" data-nav-group={group.id} key={group.id}>
            {group.label ? <span className="zc-nav-group-label">{group.label}</span> : null}
            {group.items.map((item) => (
              <button
                key={item.id}
                className="zc-nav-item"
                data-no-press={floating || undefined}
                {...railLabel(item.label)}
                onPointerDownCapture={(event) => {
                  if (event.isPrimary && event.button === 0 && item.id !== view) warmNavigationTarget(item.id);
                }}
                onClick={() => { if (item.action !== "open_search") setView(item.id as View); }}
                aria-current={view === item.id ? "page" : undefined}
                data-nav-target={item.id}
                data-nav-action={item.action ?? undefined}
                data-has-badge={
                  item.id === "organize" && previewActionCount > 0
                    ? "primary"
                    : item.id === "safe_trash" && safeTrashCount > 0
                      ? "warn"
                      : undefined
                }
              >
                {floating ? (
                  <span className="ap-rail-symbol" aria-hidden="true">
                    <item.icon size={23} strokeWidth={1.8} />
                    <item.icon className="ap-rail-ink" size={23} strokeWidth={2.25} />
                  </span>
                ) : <item.icon size={16} strokeWidth={1.7} aria-hidden="true" />}
                <span className="zc-nav-text">{item.label}</span>
                {item.id === "organize" && previewActionCount > 0 && (
                  <CountBadge
                    className="zc-nav-badge"
                    value={previewActionCount}
                    label={t("organizePendingBadge").replace("{count}", previewActionCount.toLocaleString())}
                  />
                )}
                {item.id === "safe_trash" && safeTrashCount > 0 && (
                  <CountBadge
                    className="zc-nav-badge zc-nav-badge-neutral"
                    value={safeTrashCount}
                    label={t("safeTrashPendingBadge").replace("{count}", safeTrashCount.toLocaleString())}
                  />
                )}
              </button>
            ))}
          </section>
        ))}
      </nav>
      <div className="zc-sidebar-footer" ref={wsMenuRef}>
        {wsMenuOpen ? (
          <div className="zc-ws-popover" role="menu" aria-label={t("localWorkspace")}
            onKeyDown={event => {
              if (!floating || !["ArrowUp", "ArrowDown", "Home", "End"].includes(event.key)) return;
              const entries = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>('[role="menuitem"]'));
              const index = entries.indexOf(event.target as HTMLButtonElement);
              const next = event.key === "Home" ? 0 : event.key === "End" ? entries.length - 1
                : (index + (event.key === "ArrowDown" ? 1 : -1) + entries.length) % entries.length;
              event.preventDefault();
              event.stopPropagation();
              entries[next]?.focus();
            }}>
            <button type="button" role="menuitem" className={cn("zc-ws-menu-item", focusVisibleState)} onClick={() => { setWsMenuOpen(false); requestOnboardingReopen(); }}>
              {t("onboardingReopenIntro")}
            </button>
            <button type="button" role="menuitem" className={cn("zc-ws-menu-item", focusVisibleState)} onClick={() => { setWsMenuOpen(false); setView("automation"); }}>
              {t("automation")}
            </button>
            <button type="button" role="menuitem" className={cn("zc-ws-menu-item", focusVisibleState)} onClick={() => { setWsMenuOpen(false); openAISettings(); }}>
              {t("settingsAI")}
            </button>
            <button type="button" role="menuitem" className={cn("zc-ws-menu-item", focusVisibleState)} onClick={() => { setWsMenuOpen(false); setView("restore"); }}>
              {t("history")}
            </button>
          </div>
        ) : null}
        <button
          type="button"
          className={cn("zc-sidebar-account zc-sidebar-account-btn", focusVisibleState)}
          aria-haspopup="menu"
          aria-expanded={wsMenuOpen}
          {...railLabel(t("localWorkspace"))}
          onClick={() => setWsMenuOpen((open) => !open)}
        >
          <span className="zc-sidebar-avatar" aria-hidden="true">
            <HardDrive size={13} strokeWidth={1.8} />
          </span>
          <div className="zc-sidebar-account-text">
            <strong>{t("localWorkspace")}</strong>
            {/* The subtitle states the mode the app actually reports, so it can
                never contradict the AI status block below it. */}
            <span>{t("localOnly")} · {sidebarMode({ status: aiModeStatus, settings: aiModeSettings, error: aiModeError }, t).title}</span>
          </div>
        </button>
        <AIProcessingModeStatus
          state={{ status: aiModeStatus, settings: aiModeSettings, error: aiModeError }}
          t={t}
          onCheckSettings={openAISettings}
        />
      </div>
    </aside>
  );
});

export function ShellViewHeading({
  view,
  activeLabel,
  headingDescription,
  actions
}: {
  view: View;
  activeLabel: string;
  headingDescription: string;
  actions?: React.ReactNode;
}) {
  return <PageHeader title={activeLabel} description={headingDescription} actions={actions} />;
}

export const ToastContainer = memo(function ToastContainer() {
  const toast = useAppStore((state) => state.toast);
  const watcherRoots = useWatcherStatusStore((state) => state.roots);
  const { t } = useI18nContext();
  const clearToast = useAppStore((state) => state.clearToast);
  const { view } = useNavigationContext();
  const previousViewRef = useRef(view);

  useEffect(() => {
    if (!toast || toast.type === "error") return;
    const timeout = window.setTimeout(clearToast, toast.type === "success" ? 2200 : 3200);
    return () => window.clearTimeout(timeout);
  }, [clearToast, toast]);

  useEffect(() => {
    if (previousViewRef.current !== view) {
      previousViewRef.current = view;
      if (toast?.type === "success") clearToast();
    }
  }, [clearToast, toast, view]);

  // Durable warnings are a projection, not one-shot global errors. A newer
  // healthy snapshot removes only its root's warning; unrelated errors retain
  // their existing lifetime and take priority over the watcher projection.
  const watcherWarning = Object.values(watcherRoots)
    .map(deriveWatcherPresentation)
    .find(watcherPresentationNeedsAttention);
  const visibleToast = toast ?? (watcherWarning ? { message: t(watcherWarning.messageKey), type: "error" as const } : null);
  const [renderedToast, setRenderedToast] = useState(visibleToast);
  const [renderedTransient, setRenderedTransient] = useState(Boolean(toast));
  const [toastClosing, setToastClosing] = useState(false);
  const toastRef = useRef<HTMLDivElement | null>(null);
  const toastTokenRef = useRef(0);

  useEffect(() => {
    if (visibleToast) {
      toastTokenRef.current += 1;
      setRenderedTransient(Boolean(toast));
      setRenderedToast(visibleToast);
      setToastClosing(false);
      window.requestAnimationFrame(() => playOverlayEnter(toastRef.current, "toast"));
      return;
    }
    if (!renderedToast) return;
    // Durable watcher/index errors are projections of store state, not timed
    // toasts: resolve them in the same frame instead of holding a stale alert.
    if (!renderedTransient) {
      setRenderedToast(null);
      return;
    }
    const token = ++toastTokenRef.current;
    setToastClosing(true);
    void playOverlayExit(toastRef.current, "toast").then(() => {
      if (token !== toastTokenRef.current) return;
      setRenderedToast(null);
      setToastClosing(false);
    });
    // The toast lifetime is owned by the store; this effect only animates the
    // visual presence and never schedules a second clear.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [visibleToast?.message, visibleToast?.type, renderedTransient, toast]);

  if (!renderedToast) return null;

  if (renderedToast.type === "success") {
    return (
      <div ref={toastRef} data-toast="success" data-closing={toastClosing ? "true" : undefined} className="fixed bottom-5 right-5 z-50 max-w-sm rounded-[var(--zc-radius-field)] border border-[var(--zc-success-border)] bg-[var(--zc-success-soft)] px-3 py-2 text-xs font-medium text-[var(--zc-success-text)] shadow-[var(--zc-shadow-raised)]" role="status">
        {renderedToast.message}
      </div>
    );
  }

  return (
    <div ref={toastRef} data-toast={renderedToast.type} data-closing={toastClosing ? "true" : undefined} className={cn(statusToast, toastTone(renderedToast.type))} role={renderedToast.type === "error" ? "alert" : "status"}>
      {renderedToast.message}
    </div>
  );
});

// Keep the first deferred render local to the library, including on direct entry.
const LibraryStage = memo(function LibraryStage({ active }: { active: boolean }) {
  const ready = useDeferredValue(true, false);
  useLayoutEffect(() => {
    if (!active || ready) return;
    // Start the read-only volume query on entry. The picker and navigation
    // share the request even when it has just completed. Never probe locations on pointer hover.
    void mountedLocations.prepareEntry();
  }, [active, ready]);
  return ready ? <FileLibraryWorkspace active={active} /> : <ViewLoading />;
});

function ViewLoading() {
  const { t } = useI18nContext();
  return <div role="status" className="zc-delayed-loading flex h-full min-h-32 items-center justify-center p-6 text-xs text-[var(--zc-text-tertiary)]"><span>{t("loading")}</span></div>;
}

// Only remember which lazy modules have rendered. No page state or DOM is retained.
const renderedViews = new Set<View>();

const AppViewContent = memo(function AppViewContent() {
  const { view } = useNavigationContext();

  // The parent is keyed by view. Let a cold module resolve in a deferred
  // render without committing a Suspense fallback for each navigation.
  // The native window opens on Overview. Include it in the shell commit to avoid a second layout.
  const ready = useDeferredValue(true, view === "scanner" || renderedViews.has(view));
  useEffect(() => {
    if (ready) renderedViews.add(view);
  }, [ready, view]);
  const loading = <ViewLoading />;
  let content;
  if (view === "scanner") content = <ScannerView />;
  else if (view === "cleanup") content = <StorageCleanupView />;
  else if (view === "organize") content = <OrganizeSuggestionsView />;
  else if (view === "preview") content = <TimelineView />;
  else if (view === "automation") content = <AutomationWorkspace />;
  else if (view === "restore") content = <RestoreView />;
  else if (view === "safe_trash") content = <RestoreView safeTrashOnly />;
  else content = <SettingsView />;
  return <Suspense fallback={loading}>{ready ? content : loading}</Suspense>;
});

export function shouldShowAIProcessingModeStatus(state: AIProcessingModeState) {
  const mode = resolveAIProcessingMode(state);
  return mode === "failed" || mode === "local" || mode === "cloud";
}

export function AIProcessingModeStatus({
  state,
  t,
  onCheckSettings
}: {
  state: AIProcessingModeState;
  t: Translator;
  onCheckSettings?: () => void;
}) {
  const resolvedMode = resolveAIProcessingMode(state);
  if (!shouldShowAIProcessingModeStatus(state)) return null;
  const mode = sidebarMode(state, t);
  return (
    <div className={cn(softPanel, "mt-1 flex items-start gap-2 p-2 text-xs")} data-ai-processing-mode={resolvedMode}>
      <AIProcessingModeIcon mode={mode.id} />
      <div className="min-w-0 flex-1">
        <strong className="block text-xs text-[var(--zc-text-primary)]">{mode.title}</strong>
        <span className="block text-[11px] leading-4 text-[var(--zc-text-secondary)]">{mode.description}</span>
        {mode.id === "failed" && onCheckSettings ? (
          <button
            className={cn("mt-1 rounded px-1 py-0.5 text-[11px] font-semibold text-[var(--zc-warning-text)] hover:bg-[var(--zc-warning-soft)]", focusVisibleState)}
            onClick={onCheckSettings}
          >
            {t("modeCheckSettings")}
          </button>
        ) : null}
      </div>
    </div>
  );
}

function AIProcessingModeIcon({ mode }: { mode: ReturnType<typeof resolveAIProcessingMode> }) {
  const iconClass = "mt-0.5 shrink-0";
  if (mode === "loading") {
    return <LoaderCircle data-ai-mode-icon="loader" size={15} className={cn(iconClass, "animate-spin text-[var(--zc-info-text)]")} />;
  }
  if (mode === "failed") {
    return <TriangleAlert data-ai-mode-icon="warning" size={15} className={cn(iconClass, "text-[var(--zc-warning-text)]")} />;
  }
  if (mode === "disabled") {
    return <LockKeyhole data-ai-mode-icon="disabled" size={15} className={cn(iconClass, "text-[var(--zc-neutral-text)]")} />;
  }
  if (mode === "local") {
    return <Cpu data-ai-mode-icon="local" size={15} className={cn(iconClass, "text-[var(--zc-success-text)]")} />;
  }
  return <Cloud data-ai-mode-icon="cloud" size={15} className={cn(iconClass, "text-[var(--zc-info-text)]")} />;
}

export function openAIProcessingModeSettings(
  setView: (view: View) => void,
  openSection: (sectionId: string) => void
) {
  setView("settings");
  openSection("settings-ai");
}

function viewDescription(
  view: View,
  stats: DashboardStats,
  scope: LibraryScope,
  scopeText: string,
  previewActionCount: number,
  t: Translator
): string {
  switch (view) {
    case "scanner":
      return `${t("lastScan")}: ${stats.lastScannedAt ? formatDate(stats.lastScannedAt) : t("notScannedYet")}`;
    case "cleanup":
      return t("viewDescCleanup");
    case "organize":
      return t("viewDescOrganize");
    case "library":
      return fileLibraryHeadingDescription(scope, stats.totalFiles, scopeText, t);
    case "preview":
      return previewActionCount > 0
        ? `${previewActionCount.toLocaleString()} ${t("items")} · ${t("viewDescPreview")}`
        : t("viewDescPreview");
    case "automation":
      return t("automationIntentDescription");
    case "restore":
      return t("viewDescRestore");
    case "safe_trash":
      return t("historySafetyBoundary");
    case "settings":
      return t("viewDescSettings");
  }
}

export function navGroups(t: Translator): NavGroup[] {
  return [
    {
      id: "primary",
      label: "",
      items: [
        // ADR-0016 four core jobs. Files is the default destination and opens
        // in Browse without any Managed Library scope or index authorization.
        // Global search deliberately has no rail entry: its only entry point is
        // the titlebar field plus Ctrl/⌘ K (DESIGN-SPEC §4.3).
        { id: "library", label: t("filesWorkspace"), icon: Folder },
        { id: "organize", label: t("organizeFiles"), icon: Sparkles },
        { id: "cleanup", label: t("storageCleanup"), icon: Brush },
        { id: "safe_trash", label: t("safeTrashNav"), icon: Trash2 }
      ]
    },
    {
      id: "advanced",
      label: t("navWorkflow"),
      items: [
        { id: "automation", label: t("automation"), icon: Zap },
        { id: "restore", label: t("historyNav"), icon: Clock3 }
      ]
    },
    {
      id: "settings",
      label: t("navSystem"),
      items: [
        { id: "scanner", label: t("overview"), icon: House },
        { id: "settings", label: t("settingsPageTitle"), icon: Settings }
      ]
    }
  ];
}

export function fileLibraryHeadingDescription(
  scope: LibraryScope,
  scopedTotal: number,
  scopeText: string,
  t: Translator
) {
  const prefix = `${t("currentScope")}: ${scopeText}`;
  return scope.kind === "current_scan" && scope.roots.length === 0
    ? prefix
    : `${prefix} · ${scopedTotal.toLocaleString()} ${t("files")}`;
}

function viewLabel(view: View, t: Translator) {
  if (view === "cleanup") return t("storageCleanup");
  if (view === "organize") return t("organizeFiles");
  if (view === "preview") return t("previewExecute");
  return t("overview");
}

function topbarContext(view: View, t: Translator) {
  switch (view) {
    case "scanner": return t("topbarOverviewContext");
    case "library": return t("topbarFilesStorageContext");
    case "organize": return t("topbarOrganizeContext");
    case "cleanup": return t("topbarCleanupContext");
    case "restore": return t("topbarHistoryContext");
    case "safe_trash": return t("topbarSafeTrashContext");
    case "automation": return t("topbarAutomationContext");
    case "preview": return t("topbarPreviewContext");
    case "settings": return t("topbarSettingsContext");
  }
}

function sidebarMode(
  state: AIProcessingModeState,
  t: Translator
) {
  const mode = resolveAIProcessingMode(state);
  if (mode === "loading") return { id: mode, title: t("modeLoading"), description: t("modeLoadingDesc") };
  if (mode === "failed") return { id: mode, title: t("modeFailed"), description: t("modeFailedDesc") };
  if (mode === "disabled") return { id: mode, title: t("modeAIDisabled"), description: t("modeAIDisabledDesc") };
  if (mode === "local") return { id: mode, title: t("modeAILocal"), description: t("modeAILocalDesc") };
  return { id: mode, title: t("modeAICloud"), description: t("modeAICloudDesc") };
}

function useOpenSearchParent() {
  const { controller } = useFileLibraryExperience();
  const { platform } = useCommandContext();
  return useCallback(async (id: string, accept: () => boolean | Promise<boolean>) => {
    if (platform !== "win32" && platform !== "darwin" && platform !== "browser") return false;
    return (await controller.openBrowse({
      platform: platform === "darwin" ? "macos" : "windows",
      routingHint: "", globalEntryId: id
    }, accept)) !== null;
  }, [controller, platform]);
}

function SearchLibraryHandoff({ continueSearch }: { continueSearch: (seed: SearchContinuation) => void }) {
  const setView = useAppStore((state) => state.setView);
  const showError = useAppStore((state) => state.showError);
  const openGlobalEntry = useOpenSearchParent();
  const activateFile = useCallback((fileId: string) => projectAcceptedFileLibraryActivation(fileId, {
    setExplicitSelection: useFileLibrarySelectionStore.getState().setExplicit,
    loadDetail: useFileLibraryInspectorStore.getState().loadDetail
  }), []);
  useSearchNavigationHandoff(false, setView, activateFile, showError, openGlobalEntry, continueSearch);
  return null;
}
