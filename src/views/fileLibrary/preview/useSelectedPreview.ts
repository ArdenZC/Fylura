import { usePreviewShortcut } from "./usePreviewShortcut";
import type { PreviewSiblingNavigationProjection } from "./previewSiblingNavigation";
import { useEffect, useRef } from "react";
import { isPreviewWorkspaceSpaceEligible, type PreviewSpaceEvent, type PreviewExperienceController } from "./previewExperienceController";
import type { PreviewSourceProjection } from "./previewSource";

export const SELECTED_PREVIEW_LIMIT = 200;

/** A bounded selection must still include the focused item. */
export function selectedWindow<T>(items: readonly T[], isFocused: (item: T) => boolean) {
  if (items.length <= SELECTED_PREVIEW_LIMIT) return items;
  const start = Math.min(items.length - SELECTED_PREVIEW_LIMIT,
    Math.max(0, items.findIndex(isFocused) - Math.floor(SELECTED_PREVIEW_LIMIT / 2)));
  return items.slice(start, start + SELECTED_PREVIEW_LIMIT);
}

/** Bounded Inspector navigation. No selection, sorting or pane focus mutations. */
export function useSelectedPreview(controller: Pick<PreviewExperienceController, "open" | "setSiblingNavigation" | "observeSource">, sources: readonly PreviewSourceProjection[], partial = false) {
  const currentSources = useRef(sources);
  currentSources.current = sources;
  const signature = JSON.stringify(sources.map(({ key, size, modifiedAt }) => [key, size, modifiedAt]));
  const installed = useRef(false);
  useEffect(() => () => {
    if (installed.current) controller.setSiblingNavigation(null);
    installed.current = false;
  }, [controller, signature, partial]);
  return (index: number, trigger: HTMLElement) => {
    const snapshot = currentSources.current;
    const source = snapshot[index];
    if (!source) return false;
    const valid = () => currentSources.current.length === snapshot.length && currentSources.current.every((item, i) => item.key === snapshot[i].key
      && item.size === snapshot[i].size && item.modifiedAt === snapshot[i].modifiedAt);
    const install = (position: number) => {
      const item = snapshot[position];
      controller.setSiblingNavigation({ source: item.source, generation: item.generation, currentKey: item.key, currentIndex: position, loadedCount: snapshot.length, hasMore: false, partial,
        neighbor: (direction) => valid() ? snapshot[position + (direction === "next" ? 1 : -1)] ?? null : null,
        move: (direction) => {
          const next = position + (direction === "next" ? 1 : -1);
          if (!valid() || !snapshot[next]) return false;
          controller.observeSource(snapshot[next]);
          install(next);
          return true;
        }
      });
    };
    const opened = controller.open(source, trigger);
    if (opened) { installed.current = true; install(index); }
    return opened;
  };
}

// Space on a focused row and the configurable shortcut share the same scope.
// Keep the explicit selection independent from the keyboard cursor.
export function useWorkspacePreview(
  controller: PreviewExperienceController,
  focused: PreviewSourceProjection | null,
  siblings: PreviewSiblingNavigationProjection | null,
  selected: readonly PreviewSourceProjection[],
  partial: boolean
) {
  const previewSelected = useSelectedPreview(controller, selected, partial);
  const handleSpace = (source: PreviewSourceProjection | null, trigger: HTMLElement, event?: PreviewSpaceEvent) => {
    if (event && (!isPreviewWorkspaceSpaceEligible(event)
      || ("nativeEvent" in event && (event.nativeEvent as KeyboardEvent).isComposing))) return false;
    if (controller.getState().visible || !source) return controller.handleSpace(source, trigger, event);
    if (selected.length > 1 || partial) {
      const index = selected.findIndex(item => item.key === source.key);
      if (index >= 0) return previewSelected(index, trigger);
    }
    // close() releases the transient projection even if focus did not move.
    controller.setSiblingNavigation(siblings);
    return controller.handleSpace(source, trigger, event);
  };
  usePreviewShortcut((_, trigger) => {
    if (controller.getState().visible) return false;
    return handleSpace(focused ?? selected[0] ?? null, trigger);
  });
  return { previewSelected, handleSpace };
}
