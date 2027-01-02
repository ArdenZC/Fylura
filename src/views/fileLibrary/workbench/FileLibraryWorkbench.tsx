import { useAppearance } from "../../../appearance/preferences";
import { displayPathWithoutNamespace } from "../../../utils/viewHelpers";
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
import { playOverlayEnter, playOverlayExit, prefersReducedMotion } from "../../../utils/motion";
import { useAppStore } from "../../../store/useAppStore";
import { useWindowsFolderTarget } from "../../../hooks/useWindowsFolderHandoff";
import { useFileManagementStore } from "../management/fileManagementStore";
import type { PreviewExperienceController } from "../preview/previewExperienceController";
import { PaneContext, type PaneContextValue } from "./PaneContext";
import {
  FileWorkbenchModel,
  workbenchTargetKey,
  type WorkbenchPane,
  type WorkbenchTab,
} from "./workbenchModel";
import type { WorkspacePlatform } from "../../../types/fileWorkspace";
import { clearExpandedTreePaths, type PersistedWorkbench } from "./workbenchPersistence";
import { useWorkbenchSession } from "./useWorkbenchSession";
import { useWorkbenchMutations } from "./useWorkbenchMutations";
import type { Translator } from "../../../types/ui";
import { useWorkbenchDrag } from "./useWorkbenchDrag";
import { DragNavigatorView } from "./DragNavigator";
import { NamedWorkspaces } from "./NamedWorkspaces";
import { useNativeFileDrop } from "./useNativeFileDrop";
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
  const [model] = useState(() => new FileWorkbenchModel(rootController));
  const state = useSyncExternalStore(model.subscribe, model.getSnapshot);
  const root = useRef<HTMLDivElement | null>(null);
  const [capacity, setCapacity] = useState({ columns: 0, twoRows: false });
  const [targets, setTargets] = useState<Record<string, string>>({});
  const [showWorkspaces, setShowWorkspaces] = useState(false);
  const { workspaceReady, restoreErrors, capture, updateLocation } =
    useWorkbenchSession(model, rootController, initial, workspaceActive);
  const { previews, beforeMutation, afterMutation, mutationEpochs } = useWorkbenchMutations(model);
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

  useLayoutEffect(() => {
    if (useFileManagementStore.getState().activePaneId !== active.activePaneId)
      useFileManagementStore.getState().activatePane(active.activePaneId);
  }, [active.activePaneId]);
  const locked = useFileManagementStore((s) => s.transferOpen);
  const transferActive = useFileManagementStore((s) => s.transferActive);
  const transferLocked = locked || transferActive;
  // Basket reads and background pane refreshes do not affect the layout.
  const presetLocked = useFileManagementStore(s => s.transferRunning || !!s.pendingAction || !!s.pendingTransfer);
  useWindowsFolderTarget(titleOwner, workspaceActive && workspaceReady && !transferLocked && !presetLocked, t("wbNavigationFailed"));
  const hasTransferSelection = useFileManagementStore(store => {
    if (!destinationPane?.path) return false;
    const surface = store.surfaces[active.activePaneId]?.read();
    return !!surface && surface.count !== 0;
  });
  const canTransfer = hasTransferSelection && !transferLocked;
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
                  displayPathWithoutNamespace(tab.panes.find((pane) => pane.id === tab.activePaneId)?.path ?? "") || t("fileLibraryModeLibrary")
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
                        <option key={pane.id} value={pane.id}>{t("wbPane")} {visiblePanes.indexOf(pane) + 1}: {displayPathWithoutNamespace(pane.path) || t("wbNewFolderTab")}</option>)}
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
                  title={`${letter}: ${displayPathWithoutNamespace(pane.path) || shortName} (F6)`}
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
                updateLocation={(path, targetKey) => updateLocation(pane.id, path, targetKey)}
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
  const navPlatform = platform === "darwin" || platform === "win32" ? platform : "browser";
  return (
    <div ref={rootRef} className="wb-shared-multi-tree-inner">
      <PaneContext.Provider
        value={{
          id: pane.id,
          paneIndex,
          rootRef,
          projection: pane.projection,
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
