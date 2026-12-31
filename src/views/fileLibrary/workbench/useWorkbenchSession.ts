import { useCallback, useEffect, useRef, useState } from "react";
import { useChromeContext } from "../../../contexts/AppContexts";
import { useAppStore } from "../../../store/useAppStore";
import type { WorkspacePlatform } from "../../../types/fileWorkspace";
import type { FileWorkbenchModel, WorkbenchPane, WorkbenchTab } from "./workbenchModel";
import { navigationTargetFromLibraryRestoreLocator } from "../../../fileWorkspace/workspaceSession";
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

// Only this admission may apply its presentation, report failure or suspend a pane.
// A null result has been superseded, false is a retryable failure.
export async function restorePane(
  controller: WorkbenchPane["controller"], saved: PersistedWorkbenchPane,
  keepActive: boolean, cancelled: () => boolean,
): Promise<string | null | false> {
  const session = controller.workspace.session;
  let epoch = session.requestEpoch;
  const current = () => !cancelled() && session.isEpochCurrent(epoch);
  if (!current()) return null;
  try {
    await controller.resume();
    if (!current()) return null;
    const locator = saved.restore?.locator;
    if (locator?.kind === "browse") {
      const admission = controller.restoreBrowse(locator);
      epoch = session.requestEpoch;
      const admitted = await admission;
      if (!admitted) return current() ? false : null;
      if (cancelled() || controller.getState().workspace.browse?.sessionId !== admitted.sessionId) return null;
      epoch = session.requestEpoch;
      const presentation = saved.restore?.presentation;
      if (presentation?.browseQuery) controller.setBrowseQuery(presentation.browseQuery);
      if (presentation?.viewMode) controller.setViewMode(presentation.viewMode);
      if (presentation?.contextOpen !== undefined) controller.setContextOpen(presentation.contextOpen);
      return admitted.sessionId;
    }
    if (locator?.kind === "library") {
      const target = navigationTargetFromLibraryRestoreLocator(locator);
      if (!target || !controller.navigate(target)) return false;
      epoch = session.requestEpoch;
    }
    return null;
  } catch {
    return current() ? false : null;
  } finally {
    if (!keepActive && current()) await controller.suspend();
  }
}

export function useWorkbenchSession(
  model: FileWorkbenchModel, rootController: WorkbenchPane["controller"],
  initial: PersistedWorkbench | undefined, workspaceActive: boolean,
) {
  const { platform } = useChromeContext();
  const visible = useRef(workspaceActive);
  visible.current = workspaceActive;
  const [restoreErrors, setRestoreErrors] = useState<Record<string, PersistedWorkbenchPane>>({});
  // A fresh pane can mount visibly and measure its real width on the first
  // commit. Hidden panes report zero and otherwise need a second layout.
  const [workspaceReady, setWorkspaceReady] = useState(() => !initial && !hasWorkbenchToRestore());
  const restoreStarted = useRef(workspaceReady);
  const workspaceReadyRef = useRef(false);
  workspaceReadyRef.current = workspaceReady;
  const pendingDispose = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => {
    if (restoreStarted.current) return;
    let cancelled = false;
    const originalSession = rootController.getState().workspace.browse?.initialPage?.sessionId;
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

      // Restore the root first. Never let an older restore or its suspension
      // displace a newer search handoff while another pane is being admitted.
      let restoredRoot: string | undefined;
      for (const [tabIndex, tab] of runtimeTabs.entries()) {
        const savedTab = saved.tabs[tabIndex];
        for (const [paneIndex, pane] of tab.panes.entries()) {
          if (cancelled) return;
          const source = savedTab?.panes[paneIndex];
          if (!source) continue;
          const keepActive = visible.current && tabIndex === saved.activeTabIndex
            && paneIndex === savedTab.activePaneIndex;
          const result = await restorePane(pane.controller, source, keepActive, () => cancelled);
          if (cancelled) return;
          if (result === false) setRestoreErrors(current => ({ ...current, [pane.id]: source }));
          if (tabIndex === 0 && paneIndex === 0 && result) restoredRoot = result;
        }
      }
      const handoff = rootController.getState().workspace.browse?.initialPage?.sessionId;
      if (handoff && handoff !== restoredRoot && handoff !== originalSession) {
        model.revealRoot();
        setWorkspaceReady(true);
        return;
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
      void restoreWorkspace().catch(error => {
        if (cancelled) return;
        useAppStore.getState().showError(String(error));
        setWorkspaceReady(true);
      });
    }, 0);
    return () => {
      cancelled = true;
      clearTimeout(startTimer);
      if (!started) restoreStarted.current = false;
    };
  }, [model, rootController, initial]);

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
      timer = null;
      const snapshot = capture();
      if (snapshot) writePersistedWorkbench(snapshot);
    };
    const persist = () => {
      if (timer) clearTimeout(timer);
      timer = setTimeout(persistNow, 180);
    };
    const flush = () => {
      if (!timer) return;
      clearTimeout(timer);
      persistNow();
    };
    const onVisibilityChange = () => {
      if (document.visibilityState === "hidden") flush();
    };
    // A path update also publishes a tabs snapshot. Keep one debounce timer
    // across those updates instead of flushing localStorage on each snapshot.
    const listeners = new Map<WorkbenchPane["controller"], () => void>();
    const syncPanes = () => {
      const active = new Set(model.getSnapshot().tabs.flatMap(tab => tab.panes.map(pane => pane.controller)));
      for (const [controller, stop] of listeners) {
        if (active.has(controller)) continue;
        stop();
        listeners.delete(controller);
      }
      for (const controller of active) {
        if (!listeners.has(controller)) listeners.set(controller, controller.subscribe(persist));
      }
      persist();
    };
    const unsubscribe = model.subscribe(syncPanes);
    window.addEventListener("pagehide", flush);
    document.addEventListener("visibilitychange", onVisibilityChange);
    syncPanes();
    return () => {
      flush();
      window.removeEventListener("pagehide", flush);
      document.removeEventListener("visibilitychange", onVisibilityChange);
      unsubscribe();
      listeners.forEach((stop) => stop());
    };
  }, [model, capture, workspaceReady]);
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

  const updateLocation = (id: string, path: string, targetKey?: string | null) => {
    model.updatePath(id, path, targetKey ?? null);
    if (!path) return;
    setRestoreErrors(current => {
      if (!current[id]) return current;
      const next = { ...current };
      delete next[id];
      return next;
    });
  };
  return { workspaceReady, restoreErrors, capture, updateLocation };
}
