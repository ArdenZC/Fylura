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
      return root?.closest("[data-workbench]")
        ?.querySelector(`[data-wb-multi-bar-slot] [data-toolbar-pane="${CSS.escape(pane.id)}"]`)
        ?.querySelector<HTMLElement>(selector) ?? null;
    },
    [pane?.rootRef, pane?.focused, pane?.id],
  );
}
