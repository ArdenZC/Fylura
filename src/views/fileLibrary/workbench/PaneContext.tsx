import { createContext, useContext, useCallback, type RefObject } from "react";
import type { LibraryScope } from "../../../types/domain";
import type { WorkspaceViewMode } from "../../../fileWorkspace";
import { defaultFileLibraryProjection } from "../../../store/useFileLibraryV2Store";
import type { PreviewExperienceController } from "../preview/previewExperienceController";

export interface PaneContextValue {
  id: string;
  paneIndex?: number;
  visible: boolean;
  focused: boolean;
  /** True when this visible pane is part of the wide multi-pane layout. */
  wideMultiPane?: boolean;
  syncViewModeToAllPanes?: (viewMode: WorkspaceViewMode) => void;
  rootRef: RefObject<HTMLDivElement | null>;
  projection: typeof defaultFileLibraryProjection;
  scope: LibraryScope;
  setScope: (scope: LibraryScope) => void;
  routingHint: string;
  restoreError?: string;
  pathTargetKey?: string | null;
  updateLocation: (path: string, targetKey?: string | null) => void;
  activate: () => void;
  targetPaneId?: string;
  activateTarget: () => void;
  registerPreview: (controller: PreviewExperienceController | null) => void;
  beforeMutation: () => Promise<void>;
  afterMutation: (directories: string[]) => Promise<void>;
}
export const PaneContext = createContext<PaneContextValue | null>(null);
export function usePane() {
  return useContext(PaneContext);
}
export function usePaneProjection() {
  return usePane()?.projection ?? defaultFileLibraryProjection;
}
export function usePaneQuerySelector() {
  const pane = usePane();
  return useCallback(
    (selector: string) => {
      if (!pane) return document.querySelector<HTMLElement>(selector);
      const root = pane.rootRef.current;
      const local = root?.querySelector<HTMLElement>(selector);
      if (local || !pane.focused) return local ?? null;
      const workbench = root?.closest("[data-workbench]");
      const owner = `[data-toolbar-pane="${CSS.escape(pane.id)}"]`;
      const toolbars = workbench?.querySelectorAll(`:is([data-wb-multi-bar-slot], [data-wb-tab-navigation], [data-wb-tab-actions]) ${owner}`);
      for (const toolbar of toolbars ?? []) {
        const control = toolbar.querySelector<HTMLElement>(selector);
        if (control) return control;
      }
      return null;
    },
    [pane?.rootRef, pane?.focused, pane?.id],
  );
}
