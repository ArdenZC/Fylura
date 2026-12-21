import { useAppearance } from "../../../appearance/preferences";
import { LinkedNavigation } from "./LinkedNavigation";
import { WorkbenchLayout } from "./WorkbenchLayout";
import { isTauri } from "@tauri-apps/api/core";
import { FolderComparison } from "../compare/FolderComparison";
import { FileLibraryNavigation } from "../navigation/FileLibraryNavigation";
import { LibraryNavigationSurfaceProvider } from "../library/libraryNavigationSurface";
import { ArrowLeft, Copy, FolderInput, List, PanelLeftClose, PanelLeftOpen, Plus, X } from "lucide-react";
import {
  startTransition,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  memo,
  useSyncExternalStore,
  type ComponentType,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import {
  FileLibraryExperienceProvider,
  useFileLibraryExperience,
} from "../FileLibraryExperienceProvider";
import { isFileLibraryShortcutExcludedTarget } from "../fileLibraryInteraction";
import { FILE_SHORTCUTS, matchesAcceleratorEvent, matchesFileShortcut } from "../../../utils/hotkeys";
import { useSettingsContext, useChromeContext, useI18nContext } from "../../../contexts/AppContexts";
import { playOverlayEnter, playOverlayExit, playPaneEnter, prefersReducedMotion } from "../../../utils/motion";
import { defaultFileLibraryProjection } from "../../../store/useFileLibraryV2Store";
import { useFileLibraryStore } from "../../../store/useFileLibraryStore";
import { useAppStore } from "../../../store/useAppStore";
import { useOperationQueueStore } from "../../../store/useOperationQueueStore";
import { useFileManagementStore } from "../management/fileManagementStore";
import type { LibraryScope } from "../../../types/domain";
import type { WorkspacePlatform } from "../../../types/fileWorkspace";
import type { WorkspaceViewMode } from "../../../fileWorkspace";
import type { PreviewExperienceController } from "../preview/previewExperienceController";
import { PaneContext, type PaneContextValue } from "./PaneContext";
import {
  navigationTargetFromLibraryRestoreLocator,
} from "../../../fileWorkspace/workspaceSession";
import {
  FileWorkbenchModel,
  workbenchTargetKey,
  type WorkbenchPane,
  type WorkbenchTab,
} from "./workbenchModel";
import {
  clearExpandedTreePaths,
  readExpandedTreePaths,
  hasWorkbenchToRestore,
  readPersistedWorkbench,
  serializeWorkbenchSnapshot,
  writeExpandedTreePaths,
  writePersistedWorkbench,
  type PersistedWorkbenchPane,
  type PersistedWorkbench,
} from "./workbenchPersistence";
import type { Translator } from "../../../types/ui";
import { useWorkbenchDrag } from "./useWorkbenchDrag";
import { DragNavigatorView } from "./DragNavigator";
import { NamedWorkspaces } from "./NamedWorkspaces";
import { useNativeFileDrop } from "./useNativeFileDrop";
import { fileLibraryPathPlatform, mutationRefreshKey } from "../pathSemantics";
import "./workbench.css";
/* v5：文件页复刻层，必须排在工作台与文件库样式之后 */
import "../../../styles/v5-files.css";
import "../../../styles/v342-flagship.css";
/**
 * A 16px glyph that states the current pane arrangement, so the menu trigger
 * communicates the layout without a text label.
 */
function PaneLayoutIcon({ count, layout }: { count: number; layout: "columns" | "grid" }) {
  return (
    <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" className="wb-pane-layout-icon">
      {count === 1 ? (
        <>
          <rect x="1.5" y="2" width="13" height="12" rx="2" />
          <line x1="5.3" y1="2" x2="5.3" y2="14" />
        </>
      ) : count === 2 ? (
        <>
          <rect x="1.5" y="2" width="13" height="12" rx="2" />
          <line x1="8" y1="2" x2="8" y2="14" />
        </>
      ) : count === 3 ? (
        <>
          <rect x="1.5" y="2" width="13" height="12" rx="2" />
          <line x1="6" y1="2" x2="6" y2="14" />
          <line x1="10.5" y1="2" x2="10.5" y2="14" />
        </>
      ) : layout === "grid" ? (
        <>
          <rect x="1.5" y="1.5" width="5.5" height="5.5" rx="1.4" />
          <rect x="9" y="1.5" width="5.5" height="5.5" rx="1.4" />
          <rect x="1.5" y="9" width="5.5" height="5.5" rx="1.4" />
          <rect x="9" y="9" width="5.5" height="5.5" rx="1.4" />
        </>
      ) : (
        <>
          <rect x="1.5" y="2" width="13" height="12" rx="2" />
          <line x1="5" y1="2" x2="5" y2="14" />
          <line x1="8" y1="2" x2="8" y2="14" />
          <line x1="11" y1="2" x2="11" y2="14" />
        </>
      )}
    </svg>
  );
}
function tabLabel(tab: WorkbenchTab, t: Translator) {
  const pane = tab.panes.find((pane) => pane.id === tab.activePaneId)!;
  if (pane.controller.getState().detachedBrowse && pane.controller.getState().workspace.session.currentTarget) return t("navStart");
  return (
    pane.path.split(/[/\\]/).filter(Boolean).at(-1) ||
    t(
      pane.controller.getState().mode === "library"
        ? "fileLibraryModeLibrary"
        : "wbNewFolderTab",
    )
  );
}

interface WorkbenchProps {
  Pane: ComponentType;
  active?: boolean;
}

export function FileLibraryWorkbench(props: WorkbenchProps) {
  const { replaceRoot } = useFileLibraryExperience();
  const [preset, setPreset] = useState<{ snapshot: PersistedWorkbench; generation: number }>();
  return <WorkbenchSession key={preset?.generation ?? 0} {...props} initial={preset?.snapshot}
    switchTo={replaceRoot && ((snapshot) => {
      const actions = useFileManagementStore.getState();
      if (actions.transferOpen || actions.transferActive || actions.transferRunning ||
          actions.pendingAction || actions.pendingTransfer) return;
      replaceRoot();
      setPreset({ snapshot, generation: (preset?.generation ?? 0) + 1 });
    })} />;
}

function WorkbenchSession({
  Pane,
  active: workspaceActive = true,
  initial,
  switchTo,
}: WorkbenchProps & {
  initial?: PersistedWorkbench;
  switchTo?: (snapshot: PersistedWorkbench) => void;
}) {
  const { controller: rootController } = useFileLibraryExperience();
  const { platform } = useChromeContext();
  const { settings } = useSettingsContext();
  const { newTabShortcut, closeTabShortcut } = settings;
  const { language, t } = useI18nContext();
  const tRef = useRef(t);
  tRef.current = t;
  const [model] = useState(() => new FileWorkbenchModel(rootController));
  const state = useSyncExternalStore(model.subscribe, model.getSnapshot);
  const root = useRef<HTMLDivElement | null>(null);
  const [capacity, setCapacity] = useState({ columns: 0, twoRows: false });
  const [targets, setTargets] = useState<Record<string, string>>({});
  const previews = useRef(new Map<string, PreviewExperienceController>());
  const [mutationEpochs, setMutationEpochs] = useState<Record<string, number>>(
    {},
  );
  const [showWorkspaces, setShowWorkspaces] = useState(false);
  const [restoreErrors, setRestoreErrors] = useState<Record<string, PersistedWorkbenchPane>>({});
  // A fresh pane can mount visibly and measure its real width on the first
  // commit. Hidden panes report zero and otherwise need a second layout.
  const [workspaceReady, setWorkspaceReady] = useState(() => !initial && !hasWorkbenchToRestore());
  const restoreStarted = useRef(workspaceReady);
  const workspaceReadyRef = useRef(false);
  workspaceReadyRef.current = workspaceReady;
  const pendingDispose = useRef<ReturnType<typeof setTimeout> | null>(null);
  const active = state.tabs.find((tab) => tab.id === state.activeTabId)!;
  // Start keeps the last location for Back, so a path change alone cannot update the title.
  const titleOwner = active.panes.find(pane => pane.id === active.activePaneId)!.controller;
  const activeLabel = useSyncExternalStore(
    useCallback((notify: () => void) => titleOwner.subscribe(notify), [titleOwner]),
    () => tabLabel(active, t),
    () => tabLabel(active, t),
  );
  const grid = active.paneCount === 4 && active.layout === "grid";
  const wide = grid ? capacity.columns >= 2 && capacity.twoRows : capacity.columns >= active.paneCount;
  const visiblePanes = active.panes.slice(0, active.paneCount);
  const activeLetter = "ABCD"[visiblePanes.findIndex(pane => pane.id === active.activePaneId)];
  const destinationPane = visiblePanes.find((pane) => pane.id === targets[active.id] && pane.id !== active.activePaneId)
    ?? visiblePanes.find((pane) => pane.id !== active.activePaneId);

  useEffect(() => {
    if (restoreStarted.current) return;
    let cancelled = false;
    const saved = initial ?? readPersistedWorkbench();
    if (!saved) {
      restoreStarted.current = true;
      setWorkspaceReady(true);
      return () => {
        cancelled = true;
      };
    }

    const restoreWorkspace = async () => {
      const runtimeTabs: WorkbenchTab[] = [];
      const treeTransfers: Array<{
        sourcePaneId: string;
        runtimePaneId: string;
        paths: string[];
      }> = [];
      for (let tabIndex = 0; tabIndex < saved.tabs.length; tabIndex += 1) {
        const savedTab = saved.tabs[tabIndex];
        let runtimeTab =
          tabIndex === 0 ? model.getSnapshot().tabs[0] : model.newTab();
        if (!runtimeTab) break;
        model.setPaneCount(runtimeTab.id, savedTab.panes.length);
        model.setPaneCount(runtimeTab.id, savedTab.paneCount);
        model.setLayout(runtimeTab.id, savedTab.layout);
        model.setSizes(runtimeTab.id, "columnSizes", savedTab.columnSizes);
        model.setSizes(runtimeTab.id, "rowSizes", savedTab.rowSizes);
        runtimeTab = model
          .getSnapshot()
          .tabs.find((tab) => tab.id === runtimeTab!.id)!;
        const restoredActivePane = runtimeTab.panes[savedTab.activePaneIndex];
        if (restoredActivePane) model.activate(runtimeTab.id, restoredActivePane.id);
        runtimeTabs.push(runtimeTab);
        savedTab.panes.forEach((savedPane, paneIndex) => {
          const runtimePane = runtimeTab.panes[paneIndex];
          if (!runtimePane) return;
          if (savedPane.path) model.updatePath(runtimePane.id, savedPane.path);
          if (!initial) treeTransfers.push({
            sourcePaneId: savedPane.id,
            runtimePaneId: runtimePane.id,
            paths: readExpandedTreePaths(savedPane.id),
          });
        });
      }
      const runtimePaneIds = new Set(
        runtimeTabs.flatMap((tab) => tab.panes.map((pane) => pane.id)),
      );
      treeTransfers.forEach((transfer) =>
        writeExpandedTreePaths(transfer.runtimePaneId, transfer.paths),
      );
      treeTransfers.forEach((transfer) => {
        if (!runtimePaneIds.has(transfer.sourcePaneId))
          clearExpandedTreePaths(transfer.sourcePaneId);
      });

      const restorePane = async (
        runtimePane: WorkbenchPane,
        savedPane: PersistedWorkbenchPane,
        keepActive: boolean,
      ) => {
        if (cancelled) return;
        let ownedEpoch = runtimePane.controller.workspace.session.requestEpoch;
        try {
          // Hidden tab/pane providers suspend their controller on mount. Resume
          // before re-admitting the saved navigation locator; inactive routes
          // are suspended again after their navigation intent is restored.
          await runtimePane.controller.resume();
          if (cancelled) return;
          if (savedPane.restore?.locator.kind === "browse") {
            const pendingAdmission = runtimePane.controller.restoreBrowse(
              savedPane.restore.locator,
            );
            // restoreBrowse advances the request epoch synchronously before
            // awaiting path revalidation.  Record that request so its own
            // failure remains visible, while a newer user navigation still
            // suppresses this stale result.
            ownedEpoch = runtimePane.controller.workspace.session.requestEpoch;
            const admitted = await pendingAdmission;
            if (!admitted) throw new Error(tRef.current("wbNavigationFailed"));
            const presentation = savedPane.restore.presentation;
            if (presentation?.browseQuery) runtimePane.controller.setBrowseQuery(presentation.browseQuery);
            if (presentation?.viewMode) runtimePane.controller.setViewMode(presentation.viewMode);
            if (presentation?.contextOpen !== undefined) runtimePane.controller.setContextOpen(presentation.contextOpen);
          } else if (savedPane.restore?.locator.kind === "library") {
            const target = navigationTargetFromLibraryRestoreLocator(
              savedPane.restore.locator,
            );
            const navigated = target && runtimePane.controller.navigate(target);
            ownedEpoch = runtimePane.controller.workspace.session.requestEpoch;
            if (!navigated)
              throw new Error(tRef.current("wbNavigationFailed"));
          }
        } catch {
          if (
            cancelled ||
            runtimePane.controller.workspace.session.requestEpoch !== ownedEpoch
          )
            return;
          setRestoreErrors((current) => ({
            ...current,
            [runtimePane.id]: savedPane,
          }));
        } finally {
          if (!keepActive) await runtimePane.controller.suspend();
        }
      };

      // Re-admit the root controller first, then restore other panes one at a
      // time. Every Browse route gets fresh backend authority on this launch.
      const rootSaved = saved.tabs[0]?.panes[0];
      const rootRuntime = runtimeTabs[0]?.panes[0];
      if (rootSaved && rootRuntime) {
        const keepActive = workspaceActive
          && saved.activeTabIndex === 0
          && (saved.tabs[0]?.activePaneIndex === 0);
        await restorePane(rootRuntime, rootSaved, keepActive);
      }
      for (let tabIndex = 0; tabIndex < runtimeTabs.length; tabIndex += 1) {
        for (let paneIndex = 0; paneIndex < runtimeTabs[tabIndex].panes.length; paneIndex += 1) {
          if (tabIndex === 0 && paneIndex === 0) continue;
          const runtimePane = runtimeTabs[tabIndex].panes[paneIndex];
          const savedPane = saved.tabs[tabIndex]?.panes[paneIndex];
          const savedTab = saved.tabs[tabIndex];
          const keepActive = workspaceActive
            && tabIndex === saved.activeTabIndex
            && (paneIndex === savedTab?.activePaneIndex);
          if (runtimePane && savedPane) await restorePane(runtimePane, savedPane, keepActive);
        }
      }
      const selectedTab = runtimeTabs[saved.activeTabIndex] ?? runtimeTabs[0];
      const selectedPane =
        selectedTab?.panes[saved.tabs[saved.activeTabIndex]?.activePaneIndex ?? 0];
      if (selectedTab && selectedPane) model.activate(selectedTab.id, selectedPane.id);
      if (!cancelled) setWorkspaceReady(true);
    };
    let started = false;
    const startTimer = setTimeout(() => {
      started = true;
      restoreStarted.current = true;
      void restoreWorkspace();
    }, 0);
    return () => {
      cancelled = true;
      clearTimeout(startTimer);
      if (!started) restoreStarted.current = false;
    };
  }, [model]);

  const capture = useCallback(() => {
    const runtime: WorkspacePlatform | null =
      platform === "win32" ? "windows" : platform === "darwin" ? "macos" : null;
    const snapshot = serializeWorkbenchSnapshot(model.getSnapshot(), runtime);
    // Keep unavailable locations retryable across a restart, until the user
    // chooses a new location. Never substitute old runtime IDs.
    for (const tab of snapshot?.tabs ?? []) {
      for (const pane of tab.panes) {
        const failed = restoreErrors[pane.id];
        if (failed && !pane.restore) {
          pane.path = failed.path;
          pane.restore = failed.restore;
        }
      }
    }
    return snapshot;
  }, [model, platform, restoreErrors]);

  useEffect(() => {
    if (!workspaceReady) return;
    let timer: ReturnType<typeof setTimeout> | null = null;
    const persistNow = () => {
      const snapshot = capture();
      if (snapshot) writePersistedWorkbench(snapshot);
    };
    const persist = () => {
      if (timer) clearTimeout(timer);
      timer = setTimeout(persistNow, 180);
    };
    const flush = () => {
      if (timer) clearTimeout(timer);
      persistNow();
    };
    const onVisibilityChange = () => {
      if (document.visibilityState === "hidden") flush();
    };
    const unsubscribe = state.tabs.map((tab) =>
      tab.panes.map((pane) => pane.controller.subscribe(persist)),
    ).flat(2);
    window.addEventListener("pagehide", flush);
    document.addEventListener("visibilitychange", onVisibilityChange);
    persist();
    return () => {
      if (timer) clearTimeout(timer);
      flush();
      window.removeEventListener("pagehide", flush);
      document.removeEventListener("visibilitychange", onVisibilityChange);
      unsubscribe.forEach((stop) => stop());
    };
  }, [model, capture, state.activeTabId, state.tabs, workspaceReady]);
  useLayoutEffect(() => {
    if (useFileManagementStore.getState().activePaneId !== active.activePaneId)
      useFileManagementStore.getState().activatePane(active.activePaneId);
  }, [active.activePaneId]);
  const locked = useFileManagementStore((s) => s.transferOpen);
  const transferActive = useFileManagementStore((s) => s.transferActive);
  const transferLocked = locked || transferActive;
  // Basket reads and background pane refreshes do not affect the layout.
  const presetLocked = useFileManagementStore(s => s.transferRunning || !!s.pendingAction || !!s.pendingTransfer);
  const transferSource = useFileManagementStore(s => destinationPane?.path ? s.surfaces : null);
  const focus = useCallback(
    (tabId: string, paneId: string) => {
      if (useFileManagementStore.getState().transferOpen) return;
      const current = model.getSnapshot();
      if (
        current.activeTabId === tabId &&
        current.tabs.find((tab) => tab.id === tabId)?.activePaneId === paneId &&
        useFileManagementStore.getState().activePaneId === paneId
      )
        return;
      useFileManagementStore.getState().activatePane(paneId);
      model.activate(tabId, paneId);
    },
    [model],
  );
  // Only explicit tab actions move focus. Session restoration and pane updates
  // should leave the current editor or file selection alone.
  const focusTabAfterChange = useRef(false);
  useLayoutEffect(() => {
    if (!focusTabAfterChange.current) return;
    focusTabAfterChange.current = false;
    const selected = root.current?.querySelector<HTMLElement>('.wb-tabs [role="tab"][aria-selected="true"]');
    selected?.focus({ preventScroll: true });
  }, [state.activeTabId, state.tabs]);
  useEffect(() => {
    if (!workspaceActive || state.tabs.length < 2) return;
    const strip = root.current?.querySelector<HTMLElement>(".wb-tabs");
    const tab = strip?.querySelector<HTMLElement>('.wb-tab[data-active="true"]');
    if (!strip || !tab) return;
    // The toolbar can take space after the pane mounts. Keep the close button
    // visible too, without scrolling the surrounding workbench.
    const reveal = () => {
      if (strip.scrollWidth <= strip.clientWidth) return;
      const bounds = strip.getBoundingClientRect();
      const item = tab.getBoundingClientRect();
      const delta = item.right > bounds.right ? item.right - bounds.right : Math.min(0, item.left - bounds.left);
      if (delta) strip.scrollLeft += delta;
    };
    const observer = new ResizeObserver(reveal);
    observer.observe(strip);
    observer.observe(tab);
    return () => observer.disconnect();
  }, [workspaceActive, state.activeTabId, state.tabs.length]);
  const add = useCallback(() => {
    if (useFileManagementStore.getState().transferOpen) return;
    focusTabAfterChange.current = true;
    const tab = model.newTab();
    if (!tab) {
      focusTabAfterChange.current = false;
      useAppStore.getState().showError(t("wbTabLimit"));
    } else focus(tab.id, tab.activePaneId);
  }, [focus, model, t]);
  const closeTab = useCallback(
    (tabId: string) => {
      const management = useFileManagementStore.getState();
      if (management.transferOpen || management.transferActive) return;
      model
        .getSnapshot()
        .tabs.find((tab) => tab.id === tabId)
        ?.panes.forEach((pane) => clearExpandedTreePaths(pane.id));
      focusTabAfterChange.current = true;
      void model.close(tabId);
    },
    [model],
  );
  useEffect(() => {
    const el = root.current;
    if (!el) return;
    const observer = new ResizeObserver(() => {
      // Hidden workbenches have no layout. Preserve the last usable capacity.
      const width = el.clientWidth;
      if (width === 0) return;
      // Only crossing a pane breakpoint changes the layout. Avoid a workbench
      // render for every pixel of a continuous window resize.
      const columns = Math.min(4, Math.floor(width / 500));
      const twoRows = el.clientHeight >= 640;
      startTransition(() => setCapacity(previous =>
        previous.columns === columns && previous.twoRows === twoRows ? previous : { columns, twoRows }
      ));
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  useEffect(() => {
    if (pendingDispose.current) clearTimeout(pendingDispose.current);
    return () => {
      pendingDispose.current = setTimeout(() => {
        void model.dispose();
      }, 0);
    };
  }, [model]);
  useEffect(() => {
    let lastSearchSession =
      rootController.getState().workspace.browse?.initialPage?.sessionId;
    const unsubscribe = rootController.subscribe((next) => {
      const admission = next.workspace.browse;
      if (!workspaceReadyRef.current) return;
      if (admission?.initialPage && admission.sessionId !== lastSearchSession) {
        lastSearchSession = admission.sessionId;
        const tab = model
          .getSnapshot()
          .tabs.find((tab) =>
            tab.panes.some((pane) => pane.controller === rootController),
          );
        const rootPane = tab?.panes.find(
          (pane) => pane.controller === rootController,
        );
        if (
          !tab ||
          model.getSnapshot().activeTabId !== tab.id ||
          tab.activePaneId !== rootPane?.id
        )
          model.revealRoot();
      }
    });
    return () => {
      unsubscribe();
    };
  }, [model, rootController]);
  useEffect(() => {
    const key = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      const nextPane = matchesFileShortcut(event, "paneShortcut", settings, platform);
      if (workspaceActive && (event.key === "F6" || nextPane && !isFileLibraryShortcutExcludedTarget(event.target)) && !event.defaultPrevented &&
          !document.querySelector('[aria-modal="true"]') && !useFileManagementStore.getState().transferOpen) {
        event.preventDefault();
        const snapshot = model.getSnapshot();
        const tab = snapshot.tabs.find((item) => item.id === snapshot.activeTabId)!;
        const index = tab.panes.findIndex((pane) => pane.id === tab.activePaneId);
        const next = tab.panes[(index + (!nextPane && event.shiftKey ? -1 : 1) + tab.paneCount) % tab.paneCount];
        focus(tab.id, next.id);
        requestAnimationFrame(() => root.current?.querySelector<HTMLElement>(`[data-pane-id="${next.id}"]`)?.focus());
        return;
      }
      if (
        !workspaceActive ||
        event.defaultPrevented ||
        isFileLibraryShortcutExcludedTarget(event.target) ||
        event.altKey ||
        !(event.ctrlKey || event.metaKey) ||
        document.querySelector('[aria-modal="true"]') ||
        useFileManagementStore.getState().transferOpen
      )
        return;
      const snapshot = model.getSnapshot();
      const tab = snapshot.tabs.find(
        (item) => item.id === snapshot.activeTabId,
      )!;
      if (matchesFileShortcut(event, "compareShortcut", settings, platform)) {
        const trigger = root.current?.querySelector<HTMLButtonElement>(".u3-compare-trigger button");
        if (!trigger || trigger.disabled) return;
        event.preventDefault();
        trigger.focus();
        trigger.click();
      } else if (matchesAcceleratorEvent(event, newTabShortcut ?? FILE_SHORTCUTS.newTabShortcut, platform)) {
        event.preventDefault();
        add();
      } else if (matchesAcceleratorEvent(event, closeTabShortcut ?? FILE_SHORTCUTS.closeTabShortcut, platform)) {
        event.preventDefault();
        closeTab(tab.id);
      } else if (event.key === "Tab") {
        event.preventDefault();
        const index = snapshot.tabs.indexOf(tab);
        const next =
          snapshot.tabs[
            (index + (event.shiftKey ? -1 : 1) + snapshot.tabs.length) %
              snapshot.tabs.length
          ];
        if (next.id !== tab.id) {
          focusTabAfterChange.current = true;
          focus(next.id, next.activePaneId);
        }
      }
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [add, closeTab, focus, model, workspaceActive, newTabShortcut, closeTabShortcut, platform, settings]);
  const beforeMutation = useCallback(async () => {
    await Promise.all(
      [...previews.current.values()].map((preview) =>
        preview.closeForFileOperation(),
      ),
    );
  }, []);
  const afterMutation = useCallback(
    async (directories: string[]) => {
      // These strings only route projection refresh, never filesystem authorization.
      const pathPlatform = fileLibraryPathPlatform(platform);
      const key = (path: string) => mutationRefreshKey(path, pathPlatform);
      const touched = new Set(directories.map(key).filter((path): path is string => path !== null));
      const affected = model
        .getSnapshot()
        .tabs.flatMap((tab) => tab.panes)
        .filter(
          (pane) => {
            const panePath = key(pane.path);
            return pane.controller.getState().mode === "library"
              || (panePath !== null && touched.has(panePath));
          },
        );
      setMutationEpochs((epochs) => {
        const next = { ...epochs };
        affected.forEach((pane) => {
          next[pane.id] = (next[pane.id] ?? 0) + 1;
        });
        return next;
      });
    },
    [model, platform],
  );
  useEffect(() => useOperationQueueStore.subscribe((state, previous) => {
    const restoredPaths = state.lastRestoreResult === previous.lastRestoreResult ? []
      : state.lastRestoreResult.flatMap((log) => log.restore_status === "restored" ? [log.path_before, log.path_after] : []);
    const cleanupPaths = state.cleanupRestoreResult === previous.cleanupRestoreResult ? []
      : state.cleanupRestoreResult?.logs.flatMap((log) => log.status === "restored" ? [log.originalPath, log.trashPath] : []) ?? [];
    const affected = new Set<string>();
    for (const path of [...restoredPaths, ...cleanupPaths]) {
      const normalized = path.replaceAll("\\", "/");
      const separator = normalized.lastIndexOf("/");
      if (separator >= 0) affected.add(normalized.slice(0, separator + 1));
    }
    if (affected.size > 0) void afterMutation([...affected]);
  }), [afterMutation]);
  const focusedSurface = transferSource?.[active.activePaneId]?.read();
  const canTransfer = !!destinationPane?.path && !!focusedSurface && focusedSurface.count !== 0 && !transferLocked;
  const {
    feedback: internalDrop,
    flyout,
    onPointerDown,
    onPointerMove,
    onPointerUp,
    onPointerCancel,
    onLostPointerCapture,
    onClickCapture,
  } = useWorkbenchDrag({
    workbenchRef: root,
    model,
    wide,
    active: workspaceActive,
    locked: transferLocked,
    nativeDragOut: isTauri() && (platform === "win32" || platform === "darwin"),
    focus,
    t,
  });
  const externalDrop = useNativeFileDrop({
    workbenchRef: root,
    model,
    wide,
    active: workspaceActive,
    locked: transferLocked,
    focus,
    t,
  });
  // Unhiding four virtualized panes in one React commit produced a ~520ms
  // script task at 4× CPU. Reveal them one per frame; identity, paths and
  // controllers stay owned by the existing pane model.
  const [paneReveal, setPaneReveal] = useState<{ tabId: string; count: number }>({ tabId: active.id, count: active.paneCount });
  useEffect(() => {
    if (paneReveal.tabId !== active.id) {
      setPaneReveal({ tabId: active.id, count: active.paneCount });
      return undefined;
    }
    if (paneReveal.count > active.paneCount) {
      setPaneReveal({ tabId: active.id, count: active.paneCount });
      return undefined;
    }
    if (paneReveal.count >= active.paneCount) return undefined;
    const frame = requestAnimationFrame(() => {
      setPaneReveal((current) => current.tabId === active.id
        ? { tabId: current.tabId, count: Math.min(active.paneCount, current.count + 1) }
        : current);
    });
    return () => cancelAnimationFrame(frame);
  }, [active.id, active.paneCount, paneReveal]);
  const revealCount = paneReveal.tabId === active.id ? Math.min(paneReveal.count, active.paneCount) : active.paneCount;
  const paneMotionRef = useRef<{ count: number; ids: string[] } | null>(null);
  useLayoutEffect(() => {
    // PaneHost already marks inactive tabs and unrevealed panes as hidden.
    // Reading offsetParent here would force layout on every workbench commit.
    const panes = [...(root.current?.querySelectorAll<HTMLElement>(".wb-pane:not([hidden])") ?? [])];
    const ids = panes.map((pane) => pane.getAttribute("data-pane-id") ?? "");
    const previous = paneMotionRef.current;
    paneMotionRef.current = { count: revealCount, ids };
    if (!previous || previous.count === revealCount) return;
    // Only the panes that did not exist before land in; re-running the entrance
    // on every existing pane made a layout change look like a full refresh.
    const previousIds = new Set(previous.ids);
    panes.forEach((pane, index) => {
      const newlyRevealed = index >= previous.count || !previousIds.has(ids[index]);
      if (newlyRevealed) playPaneEnter(pane);
    });
  }, [revealCount, active.layout, active.id, active.activePaneId, workspaceReady, workspaceActive, wide]);

  const [paneMenuOpen, setPaneMenuOpen] = useState(false);
  const [paneMenuClosing, setPaneMenuClosing] = useState(false);
  const liquid = useAppearance(s => s.value.style === "liquid");
  const [multiTreeOverride, setMultiTreeOpen] = useState<boolean | undefined>();
  const multiTreeOpen = multiTreeOverride ?? !liquid;
  const paneMenuRef = useRef<HTMLDivElement | null>(null);
  const paneMenuTriggerRef = useRef<HTMLButtonElement | null>(null);
  const paneMenuTimerRef = useRef<number | null>(null);

  const changePaneCount = useCallback((tabId: string, nextCount: number) => {
    const tabBefore = model.getSnapshot().tabs.find((item) => item.id === tabId);
    const sourcePane = tabBefore?.panes.find((p) => p.id === tabBefore.activePaneId) ?? tabBefore?.panes[0];
    const sourcePath = sourcePane?.path?.trim() ?? "";
    model.setPaneCount(tabId, nextCount);
    if (!sourcePath || nextCount <= 1) return;
    const tabAfter = model.getSnapshot().tabs.find((item) => item.id === tabId);
    if (!tabAfter) return;
    const runtimePlatform: WorkspacePlatform = platform === "darwin" ? "macos" : "windows";
    tabAfter.panes.slice(0, nextCount).forEach((targetPane) => {
      if (targetPane.id === sourcePane?.id || targetPane.path.trim()) return;
      if (targetPane.controller.getState().workspace.session.currentTarget !== null) return;
      void targetPane.controller.resume().then(() => {
        if (targetPane.path.trim() || targetPane.controller.getState().workspace.session.currentTarget !== null) return null;
        return targetPane.controller.openBrowse({ platform: runtimePlatform, routingHint: sourcePath });
      }).then((res) => {
        if (res && !targetPane.path.trim()) {
          model.updatePath(targetPane.id, sourcePath, workbenchTargetKey(targetPane.controller.getState().workspace.session.currentTarget));
        }
      }).catch(() => undefined);
    });
  }, [model, platform]);

  function closePaneMenuNow(restore = false) {
    if (paneMenuTimerRef.current !== null) {
      window.clearTimeout(paneMenuTimerRef.current);
      paneMenuTimerRef.current = null;
    }
    setPaneMenuClosing(false);
    setPaneMenuOpen(false);
    if (restore) paneMenuTriggerRef.current?.focus({ preventScroll: true });
  }

  function dismissPaneMenu(restore = false) {
    if (!paneMenuOpen || paneMenuClosing || paneMenuTimerRef.current !== null) return;
    if (prefersReducedMotion()) {
      closePaneMenuNow(restore);
      return;
    }
    if (restore) paneMenuTriggerRef.current?.focus({ preventScroll: true });
    setPaneMenuClosing(true);
    paneMenuTimerRef.current = window.setTimeout(() => {
      paneMenuTimerRef.current = null;
      closePaneMenuNow(restore);
    }, 130);
  }

  // Keep the latest dismiss closure for document listeners without re-running
  // the entrance on every render (hover, focus and size changes re-render).
  const dismissPaneMenuRef = useRef(dismissPaneMenu);
  dismissPaneMenuRef.current = dismissPaneMenu;

  useEffect(() => {
    if (!paneMenuOpen) return;
    playOverlayEnter(paneMenuRef.current, "menu", { origin: "top right" });
  }, [paneMenuOpen]);

  useEffect(() => {
    if (!paneMenuOpen) return undefined;
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target;
      if (!(target instanceof Node)) return;
      if (paneMenuRef.current?.contains(target) || paneMenuTriggerRef.current?.contains(target)) return;
      dismissPaneMenuRef.current(false);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      dismissPaneMenuRef.current(true);
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [paneMenuOpen]);

  useEffect(() => {
    if (!paneMenuClosing) return;
    void playOverlayExit(paneMenuRef.current, "menu");
  }, [paneMenuClosing]);

  useEffect(() => () => {
    if (paneMenuTimerRef.current !== null) window.clearTimeout(paneMenuTimerRef.current);
  }, []);

  useEffect(() => {
    if (initial && workspaceReady) paneMenuTriggerRef.current?.focus();
  }, [initial, workspaceReady]);

  const isFinderSingle = platform === "darwin" && state.tabs.length === 1 && active.paneCount === 1;

  return (
    <div
      ref={root}
      className="wb-workbench"
      data-workbench
      data-workbench-ready={workspaceReady ? "true" : "false"}
      data-platform={platform}
      data-tab-count={state.tabs.length}
      data-finder-single={isFinderSingle ? "true" : undefined}
      data-pane-count={active.paneCount}
      data-wide={wide}
    >
      {flyout && <DragNavigatorView view={flyout} t={t} />}
      <header className="wb-tabs-row">
        <div className="wb-tab-navigation" data-wb-tab-navigation>
          {active.paneCount > 1 && wide ? (
            <div className="wb-tab-panel-control">
              <button
                type="button"
                className="file-library-command-button file-library-nav-toggle"
                data-file-library-nav-toggle="true"
                aria-label={multiTreeOpen ? t("fileLibraryNavigationClose") : t("fileLibraryNavigationOpen")}
                aria-expanded={multiTreeOpen}
                onClick={() => setMultiTreeOpen(!multiTreeOpen)}
              >
                {multiTreeOpen ? <PanelLeftClose size={15} aria-hidden="true" /> : <PanelLeftOpen size={15} aria-hidden="true" />}
                <span>{t("fileLibraryNavigationLabel")}</span>
              </button>
            </div>
          ) : null}
        </div>
        <div className="wb-tabs" role="tablist" aria-label={t("wbTabs")} data-single-tab={state.tabs.length === 1 ? "true" : undefined}>
          {state.tabs.map((tab, index) => (
            <div
              key={tab.id}
              className="wb-tab"
              data-active={tab.id === state.activeTabId}
            >
              <button
                role="tab"
                aria-label={`${t("wbTabPrefix")}: ${tab === active ? activeLabel : tabLabel(tab, t)}`}
                id={`wb-tab-${tab.id}`}
                data-drag-tab={tab.id}
                aria-controls={`wb-panel-${tab.id}`}
                aria-selected={tab.id === state.activeTabId}
                tabIndex={tab.id === state.activeTabId ? 0 : -1}
                disabled={locked}
                title={
                  tab.panes.find((pane) => pane.id === tab.activePaneId)
                    ?.path || t("fileLibraryModeLibrary")
                }
                onClick={() => focus(tab.id, tab.activePaneId)}
                onKeyDown={(event) => {
                  if (
                    !["ArrowLeft", "ArrowRight", "Home", "End"].includes(
                      event.key,
                    )
                  )
                    return;
                  event.preventDefault();
                  const nextIndex =
                    event.key === "Home"
                      ? 0
                      : event.key === "End"
                        ? state.tabs.length - 1
                        : (index +
                            (event.key === "ArrowLeft" ? -1 : 1) +
                            state.tabs.length) %
                          state.tabs.length;
                  const next = state.tabs[nextIndex];
                  focus(next.id, next.activePaneId);
                  root.current
                    ?.querySelector<HTMLElement>(`#wb-tab-${next.id}`)
                    ?.focus();
                }}
              >
                <span className="wb-tab-label">{tab === active ? activeLabel : tabLabel(tab, t)}</span>
                {tab.paneCount > 1 && <span className="wb-tab-pane-count">{tab.paneCount}</span>}
              </button>
              <button
                className="wb-tab-close"
                disabled={transferLocked}
                aria-label={`${t("wbCloseTab")} ${index + 1}`}
                onClick={() => closeTab(tab.id)}
              >
                <X size={12} />
              </button>
            </div>
          ))}
        </div>
        <button
          className="wb-icon wb-new-tab-btn"
          disabled={locked}
          title={t("wbNewTab")}
          aria-label={t("wbNewTab")}
          onClick={add}
        >
          <Plus size={16} />
        </button>
        <div className="wb-finder-inline-slot" data-wb-finder-inline-slot="" />
        {/* v5：工作区级操作挂在标签行右侧，按原型精确顺序排列 */}
        <div className="wb-tab-actions" data-wb-tab-actions="">
          <div className="wb-tab-actions-portal" data-wb-tab-actions-portal="" />
          {active.paneCount === 1 && platform !== "darwin" ? (
            <button
              type="button"
              className="wb-quick-compare-btn"
              aria-label={t("wbCompareQuick")}
              disabled={locked}
              onClick={() => changePaneCount(active.id, 2)}
            >
              <List size={13.5} aria-hidden="true" />
              <span>{t("wbCompareQuick")}</span>
            </button>
          ) : null}
          {wide && destinationPane && <LinkedNavigation key={JSON.stringify(["linked-navigation", active.id, ...visiblePanes.map(p => p.id)])}
            panes={visiblePanes} activeId={active.activePaneId} destinationId={destinationPane.id} locked={locked || transferLocked} />}
          {active.paneCount >= 2 ? <FolderComparison key={JSON.stringify([active.id, ...visiblePanes.map(pane => pane.id)])} compact={!wide} paneIds={visiblePanes.map((pane) => pane.id)} activate={(id) => focus(active.id, id)} /> : null}
          <div className="wb-pane-menu" data-pane-menu data-open={paneMenuOpen ? "true" : "false"}>
            <button
              ref={paneMenuTriggerRef}
              type="button"
              className="wb-pane-menu-trigger"
              aria-label={t("wbPaneCount")}
              aria-expanded={paneMenuOpen}
              aria-haspopup="dialog"
              title={`${t("wbPaneCount")}: ${active.paneCount}`}
              data-pane-count={active.paneCount}
              onClick={() => {
                if (paneMenuOpen && (paneMenuClosing || paneMenuTimerRef.current !== null)) {
                  setPaneMenuClosing(false);
                  if (paneMenuTimerRef.current !== null) {
                    window.clearTimeout(paneMenuTimerRef.current);
                    paneMenuTimerRef.current = null;
                  }
                  playOverlayEnter(paneMenuRef.current, "menu", { origin: "top right" });
                  return;
                }
                if (paneMenuOpen) {
                  dismissPaneMenu(true);
                } else {
                  setPaneMenuClosing(false);
                  setPaneMenuOpen(true);
                }
              }}
            >
              <PaneLayoutIcon count={active.paneCount} layout={active.layout} />
              <span className="wb-pane-menu-text">
                {active.paneCount === 1
                  ? (language === "en" ? "1 Pane" : "单栏")
                  : active.paneCount === 2
                    ? (language === "en" ? "2 Panes" : "双栏")
                    : active.paneCount === 3
                      ? (language === "en" ? "3 Panes" : "三栏")
                      : (language === "en" ? "4 Grid" : "四宫格")}
              </span>
              <span className="wb-pane-menu-count">{active.paneCount}</span>
            </button>
            {paneMenuOpen ? <div
              ref={paneMenuRef}
              className="wb-pane-menu-panel"
              data-closing={paneMenuClosing ? "true" : undefined}
              aria-hidden={paneMenuClosing ? true : undefined}
              inert={paneMenuClosing ? true : undefined}
              role="group"
              aria-label={t("wbPaneLayoutGroup")}
              onClick={(event) => {
                if ((event.target as Element).closest("button")) {
                  closePaneMenuNow(false);
                }
              }}
            >
              <div className="wb-pane-menu-row">
                <span className="wb-pane-menu-label">{t("wbPaneCount")}</span>
                <div className="wb-seg" role="group" aria-label={t("wbPaneCount")}>
                  {[1, 2, 3, 4].map((count) => (
                    <button
                      key={count}
                      type="button"
                      disabled={locked}
                      aria-pressed={active.paneCount === count}
                      aria-label={`${t("wbPane")} × ${count}`}
                      onClick={() => changePaneCount(active.id, count)}
                    >
                      {count}
                    </button>
                  ))}
                </div>
              </div>
              {active.paneCount === 4 ? (
                <div className="wb-pane-menu-row">
                  <span className="wb-pane-menu-label">{t("wbLayout")}</span>
                  <div className="wb-seg" role="group" aria-label={t("wbLayout")}>
                    <button type="button" disabled={locked} aria-pressed={active.layout === "grid"} onClick={() => model.setLayout(active.id, "grid")}>2 × 2</button>
                    <button type="button" disabled={locked} aria-pressed={active.layout === "columns"} onClick={() => model.setLayout(active.id, "columns")}>{t("wbColumns")}</button>
                  </div>
                </div>
              ) : null}
              {active.paneCount > 1 ? (
                <>
                  <div className="wb-pane-menu-row">
                    <span className="wb-pane-menu-label">{t("wbActivePane")}</span>
                    <div className="wb-seg" role="group" aria-label={t("wbActivePane")}>
                      {visiblePanes.map((pane, index) => (
                        <button
                          key={pane.id}
                          type="button"
                          disabled={locked}
                          aria-label={`${t("wbPane")} ${index + 1}`}
                          aria-pressed={active.activePaneId === pane.id}
                          onClick={() => focus(active.id, pane.id)}
                        >
                          {index + 1}
                        </button>
                      ))}
                    </div>
                  </div>
                  <div className="wb-pane-menu-row">
                    <span className="wb-pane-menu-label">{t("wbDestinationPane")}</span>
                    <select
                      aria-label={t("wbDestinationPane")}
                      value={destinationPane?.id ?? ""}
                      disabled={locked}
                      onChange={(event) => setTargets((current) => ({ ...current, [active.id]: event.target.value }))}
                    >
                      {visiblePanes.filter((pane) => pane.id !== active.activePaneId).map((pane) =>
                        <option key={pane.id} value={pane.id}>{t("wbPane")} {visiblePanes.indexOf(pane) + 1}: {pane.path || t("wbNewFolderTab")}</option>)}
                    </select>
                  </div>
                  <div className="wb-pane-menu-actions">
                    <button type="button" disabled={!canTransfer} onClick={() => useFileManagementStore.getState().requestAction("copy_other")}>
                      <Copy size={14} aria-hidden="true" />{t("wbCopyOther")}
                    </button>
                    <button type="button" disabled={!canTransfer} onClick={() => useFileManagementStore.getState().requestAction("move_other")}>
                      <FolderInput size={14} aria-hidden="true" />{t("wbMoveOther")}
                    </button>
                    <button
                      type="button"
                      disabled={locked || visiblePanes[0].id === active.activePaneId}
                      onClick={() => model.movePane(active.id, active.activePaneId, -1)}
                    >
                      <ArrowLeft size={14} aria-hidden="true" />{t("wbReorderPane")}
                    </button>
                    <button
                      type="button"
                      disabled={transferLocked}
                      onClick={() => {
                        clearExpandedTreePaths(active.activePaneId);
                        void model.closePane(active.id, active.activePaneId);
                      }}
                    >
                      <X size={14} aria-hidden="true" />{t("wbClosePane")}
                    </button>
                  </div>
                  <p className="wb-pane-menu-hint">{!wide ? t("wbCompactPane") : t("wbDragHint")}</p>
                </>
              ) : null}
              <div className="wb-pane-menu-actions">
                <button type="button" aria-haspopup="dialog" disabled={!workspaceReady || transferLocked}
                  onClick={() => setShowWorkspaces(true)}>
                  <PaneLayoutIcon count={4} layout="grid" />{t("wbWorkspaces")}
                </button>
              </div>
            </div> : null}
          </div>
          <div className="wb-tab-cta" data-wb-tab-cta="" />
        </div>
      </header>
      {showWorkspaces && <NamedWorkspaces capture={capture}
        locked={!switchTo || transferLocked || presetLocked}
        open={snapshot => switchTo?.(snapshot)} close={() => setShowWorkspaces(false)}
        restoreFocus={() => paneMenuTriggerRef.current} />}
      {active.paneCount > 1 ? (
        <div
          className={wide ? "wb-multi-toolbar" : "wb-multi-toolbar is-narrow-switcher"}
          data-wb-multi-toolbar="true"
          role="region"
          aria-label={t("fileLibraryToolbarLabel")}
        >
          <div className="wb-mt-panes" role="tablist" aria-label={t("wbActivePane")}>
            {visiblePanes.map((pane, idx) => {
              const letter = "ABCD"[idx] ?? String(idx + 1);
              const shortName = pane.path.split(/[/\\]/).filter(Boolean).at(-1)
                || pane.controller.getState().workspace.browse?.location.displayName
                || t("fileLibraryNoFolderOpen");
              const isSel = pane.id === active.activePaneId;
              return (
                <button
                  key={pane.id}
                  type="button"
                  role="tab"
                  className="wb-mt-pane-btn"
                  aria-label={`${t("wbPane")} ${letter} · ${shortName}`}
                  tabIndex={isSel ? 0 : -1}
                  aria-selected={isSel}
                  onKeyDown={event => {
                    if (event.nativeEvent.isComposing || event.keyCode === 229 || event.altKey || event.ctrlKey || event.metaKey) return;
                    const count = visiblePanes.length;
                    const next = event.key === "Home" ? 0
                      : event.key === "End" ? count - 1
                      : event.key === "ArrowLeft" ? (idx + count - 1) % count
                      : event.key === "ArrowRight" ? (idx + 1) % count : -1;
                    if (next < 0 || locked) return;
                    event.preventDefault();
                    event.stopPropagation();
                    const button = event.currentTarget.parentElement?.querySelectorAll<HTMLButtonElement>('[role="tab"]')[next];
                    button?.focus();
                    focus(active.id, visiblePanes[next].id);
                  }}
                  disabled={locked}
                  title={`${letter}: ${pane.path || shortName} (F6)`}
                  onClick={() => focus(active.id, pane.id)}
                >
                  <span className="wb-mt-k">{letter}</span>
                  <span className="wb-mt-lbl">{shortName}</span>
                </button>
              );
            })}
          </div>
          {wide ? <div className="wb-mt-shared-slot" data-wb-multi-bar-slot="" /> : null}
        </div>
      ) : null}
      {state.tabs.map((tab) => {
        const isMultiTab = tab.paneCount > 1 && wide;
        const tabFocusedPane = tab.panes.find((p) => p.id === tab.activePaneId) ?? tab.panes[0];
        return (
        <div
          key={tab.id}
          id={`wb-panel-${tab.id}`}
          role="tabpanel"
          aria-labelledby={`wb-tab-${tab.id}`}
          className="wb-tab-panel"
          hidden={state.activeTabId !== tab.id}
          data-multiple={isMultiTab}
          data-multi-tree={isMultiTab && multiTreeOpen ? "open" : undefined}
        >
          {isMultiTab && multiTreeOpen && state.activeTabId === tab.id && tabFocusedPane ? (
            <aside className="wb-shared-multi-tree" aria-label={t("fileLibraryNavigationLabel")}>
              <SharedMultiPaneSidebar
                pane={tabFocusedPane}
                paneIndex={tab.panes.indexOf(tabFocusedPane)}
                platform={platform}
                t={t}
                onUpdateLocation={(path, key) => model.updatePath(tabFocusedPane.id, path, key ?? null)}
              />
            </aside>
          ) : null}
          <WorkbenchLayout tab={tab} model={model} wide={wide} revealCount={tab.id === active.id ? revealCount : tab.paneCount} label={t("wbResizePane")} disabled={locked}>
          {tab.panes.map((pane, index) => {
            const tabReveal = tab.id === active.id ? revealCount : tab.paneCount;
            const visible =
              workspaceReady && workspaceActive &&
              state.activeTabId === tab.id &&
              index < tab.paneCount && index < tabReveal && (wide || tab.activePaneId === pane.id);
            return (
              <PaneHost
                key={pane.id}
                pane={pane}
                paneIndex={index}
                panePath={pane.path}
                panePathTargetKey={pane.pathTargetKey}
                Pane={Pane}
                visible={visible}
                retained={workspaceReady}
                focused={visible && tab.activePaneId === pane.id}
                wideMultiPane={tab.paneCount > 1 && wide}
                syncViewModeToAllPanes={(nextMode) => {
                  tab.panes.slice(0, tab.paneCount).forEach((p) => p.controller.setViewMode(nextMode));
                }}
                targetPaneId={tab.id === active.id && pane.id === active.activePaneId ? destinationPane?.id : tab.activePaneId}
                mutationEpoch={mutationEpochs[pane.id] ?? 0}
                restoreError={restoreErrors[pane.id]?.path || (restoreErrors[pane.id] ? t("wbNavigationFailed") : "")}
                activate={() => focus(tab.id, pane.id)}
                activateTarget={() => {
                  if (destinationPane) focus(tab.id, destinationPane.id);
                }}
                updateLocation={(path, targetKey) => {
                  model.updatePath(pane.id, path, targetKey ?? null);
                  if (path) {
                    setRestoreErrors((current) => {
                      if (!current[pane.id]) return current;
                      const next = { ...current };
                      delete next[pane.id];
                      return next;
                    });
                  }
                }}
                registerPreview={(preview) => {
                  if (preview) previews.current.set(pane.id, preview);
                  else previews.current.delete(pane.id);
                }}
                beforeMutation={beforeMutation}
                afterMutation={afterMutation}
                onPointerDown={(event) => onPointerDown(event, tab.id, pane.id, visible)}
                onPointerMove={onPointerMove}
                onPointerUp={onPointerUp}
                onPointerCancel={onPointerCancel}
                onLostPointerCapture={onLostPointerCapture}
                onClickCapture={onClickCapture}
                internalDrop={internalDrop?.paneId === pane.id ? `${t(internalDrop.action === "copy" ? "wbCopyOther" : "wbMoveOther")} → ${internalDrop.label}` : undefined}
                externalDrop={externalDrop?.paneId === pane.id ? `${externalDrop.count} ${t(externalDrop.count === 1 ? "wbDropItem" : "wbDropItems")} → ${externalDrop.label}` : undefined}
              />
            );
          })}
          </WorkbenchLayout>
        </div>
        );
      })}
      {active.paneCount > 1 && wide ? (
        <div className="wb-multi-status-slot" data-wb-multi-status-slot=""
          data-active-pane-label={activeLetter ? `${t("wbPane")} ${activeLetter}` : undefined} />
      ) : null}
    </div>
  );
}

const SharedMultiPaneSidebar = memo(function SharedMultiPaneSidebar({
  pane,
  paneIndex,
  platform,
  t,
  onUpdateLocation
}: {
  pane: WorkbenchPane;
  paneIndex: number;
  platform: string;
  t: Translator;
  onUpdateLocation: (path: string, targetKey?: string | null) => void;
}) {
  const subscribe = useCallback((listener: () => void) => pane.controller.subscribe(listener), [pane.controller]);
  const getSnapshot = useCallback(() => pane.controller.getState(), [pane.controller]);
  const paneState = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const scope = useFileLibraryStore((s) => s.scope);
  const setScope = useFileLibraryStore((s) => s.setScope);
  const navPlatform = platform === "darwin" || platform === "win32" ? platform : "browser";
  return (
    <div ref={rootRef} className="wb-shared-multi-tree-inner">
      <PaneContext.Provider
        value={{
          id: pane.id,
          paneIndex,
          rootRef,
          projection: pane.projection,
          scope: scope as LibraryScope,
          setScope,
          routingHint: pane.path,
          pathTargetKey: pane.pathTargetKey,
          visible: true,
          focused: true,
          wideMultiPane: true,
          updateLocation: onUpdateLocation,
          registerPreview: () => undefined,
          activate: () => undefined,
          activateTarget: () => undefined,
          beforeMutation: async () => undefined,
          afterMutation: async () => undefined
        }}
      >
        <LibraryNavigationSurfaceProvider>
          <FileLibraryNavigation
            controller={pane.controller}
            state={paneState}
            layout="large"
            platform={navPlatform}
            t={t}
            onClose={() => undefined}
          />
        </LibraryNavigationSurfaceProvider>
      </PaneContext.Provider>
    </div>
  );
});
/**
 * PaneHost renders a full Files workspace (tree, list, status bar). The
 * workbench re-renders on every pane-count/focus change; without memoisation a
 * 1→4 switch re-rendered all four workspaces in one React commit (~520ms at
 * 4× CPU). The comparator keeps pane identity and visible/focus/drop state,
 * while ignoring per-render pointer wrappers whose captured pane/tab ids are
 * stable and whose mutable inputs are compared explicitly.
 */
const PaneHost = memo(function PaneHost({
  pane,
  paneIndex,
  panePath,
  panePathTargetKey,
  Pane,
  mutationEpoch,
  restoreError,
  retained,
  syncViewModeToAllPanes,
  ...props
}: Omit<
  PaneContextValue,
  | "id"
  | "rootRef"
  | "projection"
  | "scope"
  | "setScope"
  | "routingHint"
  | "updateLocation"
  | "registerPreview"
> & {
  pane: WorkbenchPane;
  paneIndex: number;
  /** Primitive snapshot: the pane object is mutated in place by the model, so
   * comparing `pane.path` during memoisation would always see the new value. */
  panePath: string;
  panePathTargetKey: string | null;
  Pane: ComponentType;
  mutationEpoch: number;
  restoreError: string;
  retained: boolean;
  updateLocation: (path: string, targetKey?: string | null) => void;
  registerPreview: (preview: PreviewExperienceController | null) => void;
  onPointerDown: (event: ReactPointerEvent<HTMLDivElement>) => void;
  onPointerMove: (event: ReactPointerEvent<HTMLDivElement>) => void;
  onPointerUp: (event: ReactPointerEvent<HTMLDivElement>) => void;
  onPointerCancel: (event: ReactPointerEvent<HTMLDivElement>) => void;
  onLostPointerCapture: (event: ReactPointerEvent<HTMLDivElement>) => void;
  onClickCapture: (event: ReactMouseEvent<HTMLDivElement>) => void;
  internalDrop?: string;
  externalDrop?: string;
}) {
  const rootRef = useRef<HTMLDivElement | null>(null);
  const globalScope = useFileLibraryStore((state) => state.scope);
  const [localScope, setLocalScope] = useState<LibraryScope>(() => globalScope);
  const scope =
    pane.projection === defaultFileLibraryProjection ? globalScope : localScope;
  const setScope =
    pane.projection === defaultFileLibraryProjection
      ? useFileLibraryStore.getState().setScope
      : setLocalScope;
  const seenMutation = useRef(mutationEpoch);
  const pathUpdater = useRef(props.updateLocation);
  pathUpdater.current = props.updateLocation;
  const panePreview = useRef<PreviewExperienceController | null>(null);
  const previewUpdater = useRef(props.registerPreview);
  previewUpdater.current = props.registerPreview;
  const updateLocation = useCallback(
    (path: string, targetKey?: string | null) => pathUpdater.current(path, targetKey),
    [],
  );
  const registerPreview = useCallback(
    (preview: PreviewExperienceController | null) => {
      panePreview.current = preview;
      previewUpdater.current(preview);
    },
    [],
  );
  useEffect(() => {
    if (!props.visible || seenMutation.current === mutationEpoch) return;
    seenMutation.current = mutationEpoch;
    const surface = useFileManagementStore.getState().surfaces[pane.id]?.read();
    void surface
      ?.refresh()
      .catch((cause) => useAppStore.getState().showError(String(cause)));
  }, [props.visible, mutationEpoch, pane.id]);
  useEffect(() => {
    if (!props.visible) void panePreview.current?.closeForFileOperation();
  }, [props.visible]);
  const value: PaneContextValue = {
    ...props,
    id: pane.id,
    paneIndex,
    syncViewModeToAllPanes,
    rootRef,
    projection: pane.projection,
    scope,
    setScope,
    restoreError,
    routingHint: panePath,
    pathTargetKey: panePathTargetKey,
    updateLocation,
    registerPreview,
  };
  return (
    <div
      ref={rootRef}
      className="wb-pane"
      tabIndex={-1}
      data-pane-id={pane.id}
      data-focused={props.focused}
      data-external-drop={props.externalDrop ? "active" : undefined}
      data-external-drop-label={props.externalDrop}
      data-internal-drop={props.internalDrop ? "active" : undefined}
      data-internal-drop-label={props.internalDrop}
      hidden={!props.visible}
      onPointerDownCapture={props.activate}
      onFocusCapture={props.activate}
      onPointerDown={props.onPointerDown}
      onPointerMove={props.onPointerMove}
      onPointerUp={props.onPointerUp}
      onPointerCancel={props.onPointerCancel}
      onLostPointerCapture={props.onLostPointerCapture}
      onClickCapture={props.onClickCapture}
    >
      <PaneContext.Provider value={value}>
        <FileLibraryExperienceProvider
          active={retained}
          controller={pane.controller}
          disposeOnUnmount={false}
        >
          <Pane />
        </FileLibraryExperienceProvider>
      </PaneContext.Provider>
    </div>
  );
}, (previous, next) => {
  // Per-render wrappers (`activate`, `onPointerDown`, ...) close over this
  // pane's stable tab/pane ids; every mutable input they read is compared
  // below, so their identity changes must not invalidate the whole workspace.
  return previous.pane.id === next.pane.id
    && previous.paneIndex === next.paneIndex
    && previous.panePath === next.panePath
    && previous.panePathTargetKey === next.panePathTargetKey
    && previous.pane.projection === next.pane.projection
    && previous.pane.controller === next.pane.controller
    && previous.Pane === next.Pane
    && previous.mutationEpoch === next.mutationEpoch
    && previous.restoreError === next.restoreError
    && previous.retained === next.retained
    && previous.visible === next.visible
    && previous.focused === next.focused
    && previous.wideMultiPane === next.wideMultiPane
    && previous.targetPaneId === next.targetPaneId
    && previous.internalDrop === next.internalDrop
    && previous.externalDrop === next.externalDrop
    && previous.onPointerMove === next.onPointerMove
    && previous.onPointerUp === next.onPointerUp
    && previous.onPointerCancel === next.onPointerCancel
    && previous.onLostPointerCapture === next.onLostPointerCapture
    && previous.onClickCapture === next.onClickCapture;
});
