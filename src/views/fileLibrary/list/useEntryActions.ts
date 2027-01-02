import { useLayoutEffect, useMemo, useRef, type MouseEvent, type RefObject } from "react";
import type { PresentationEntry } from "../presentation/contracts";
import { entryClickIntent } from "./interactionAdapters";
import type { PresentationInteractionProjection, PresentationSelectionIntent } from "./interactionContracts";

export function selectInteractionEntry(
  interaction: PresentationInteractionProjection,
  entry: PresentationEntry,
  index: number,
  intent: PresentationSelectionIntent
) {
  if (interaction.source === "library" && entry.source === "library") interaction.actions.select(entry, index, intent);
  if (interaction.source === "browse" && entry.source === "browse") interaction.actions.select(entry, index, intent);
}

export function focusInteractionEntry(interaction: PresentationInteractionProjection, entry: PresentationEntry, index: number) {
  if (interaction.source === "library" && entry.source === "library") interaction.actions.focus(entry, index);
  if (interaction.source === "browse" && entry.source === "browse") interaction.actions.focus(entry, index);
}

export function isInteractionEntrySelected(interaction: PresentationInteractionProjection, entry: PresentationEntry) {
  if (interaction.source === "library" && entry.source === "library") return interaction.isSelected(entry);
  if (interaction.source === "browse" && entry.source === "browse") return interaction.isSelected(entry);
  return false;
}

export function isInteractionEntryFocused(interaction: PresentationInteractionProjection, entry: PresentationEntry) {
  if (interaction.source === "library" && entry.source === "library") return interaction.isFocused(entry);
  if (interaction.source === "browse" && entry.source === "browse") return interaction.isFocused(entry);
  return false;
}

// Virtual rows keep stable callbacks while selection, pane and bound actions
// change. Publish only committed handlers and reject events for displaced rows.
export function useEntryActions(
  container: RefObject<HTMLDivElement | null>,
  interaction: PresentationInteractionProjection,
  onActivate?: (entry: PresentationEntry, trigger: HTMLElement) => void | Promise<void>,
  onContextMenu?: (event: MouseEvent<HTMLDivElement>, entry: PresentationEntry, index: number) => void,
) {
  const live = useRef({ interaction, onActivate, onContextMenu });
  useLayoutEffect(() => {
    live.current = { interaction, onActivate, onContextMenu };
  });
  return useMemo(() => ({
    click(event: MouseEvent<HTMLDivElement>, entry: PresentationEntry, index: number) {
      const current = live.current;
      if (current.interaction.entryAt(index)?.renderKey !== entry.renderKey) return;
      const intent = entryClickIntent(entry, event);
      if (!intent) return;
      container.current?.focus({ preventScroll: true });
      if (intent === "activate") void current.onActivate?.(entry, event.currentTarget);
      else selectInteractionEntry(current.interaction, entry, index, intent);
    },
    menu(event: MouseEvent<HTMLDivElement>, entry: PresentationEntry, index: number) {
      if (live.current.interaction.entryAt(index)?.renderKey !== entry.renderKey) return;
      live.current.onContextMenu?.(event, entry, index);
    },
    activate(entry: PresentationEntry, index: number) {
      if (container.current && live.current.interaction.entryAt(index)?.renderKey === entry.renderKey)
        void live.current.onActivate?.(entry, container.current);
    },
  }), [container]);
}
