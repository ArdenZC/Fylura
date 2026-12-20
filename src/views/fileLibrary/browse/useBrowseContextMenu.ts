import { useCallback, useEffect, useRef, useState, type MouseEvent } from "react";
import { prefersReducedMotion } from "../../../utils/motion";
import { usePane } from "../workbench/PaneContext";
import type { BrowsePresentationEntry } from "../presentation/contracts";
import { resolveBrowseContextMenuTarget } from "../list/contextMenuTarget";
import type { BrowseSourceOwner } from "./browseSourceOwner";

export interface BrowseContextMenuState {
  entry: BrowsePresentationEntry;
  x: number;
  y: number;
  restoreFocusElement: HTMLElement | null;
}

type BrowseContextSource = Pick<
  BrowseSourceOwner,
  "entries" | "focusedId" | "selectedIds" | "selectEntry"
>;

type CloseReason = "escape" | "outside-pointer" | "action" | "source-change" | "dialog-handoff";

export function useBrowseContextMenu({
  source,
  restoreFocus
}: {
  source: BrowseContextSource;
  restoreFocus: (target: HTMLElement | null) => void;
}) {
  const [contextMenu, setContextMenu] = useState<BrowseContextMenuState | null>(null);
  const [contextClosing, setContextClosing] = useState(false);
  const paneRoot = usePane()?.rootRef;
  const closeTimerRef = useRef<number | null>(null);

  const cancelPendingClose = useCallback(() => {
    if (closeTimerRef.current !== null) {
      window.clearTimeout(closeTimerRef.current);
      closeTimerRef.current = null;
    }
    setContextClosing(false);
  }, []);

  useEffect(() => () => {
    if (closeTimerRef.current !== null) window.clearTimeout(closeTimerRef.current);
  }, []);

  const openContextMenu = useCallback((
    entry: BrowsePresentationEntry,
    anchorX?: number,
    anchorY?: number,
    selectTarget = true
  ) => {
    const entryId = entry.entryRef.entryId;
    if (selectTarget && !source.selectedIds.has(entryId)) source.selectEntry(entryId, "replace");
    // Multiple panes may show the same folder and entry IDs.
    const root = paneRoot?.current ?? document;
    const row = Array.from(root.querySelectorAll<HTMLElement>("[data-browse-entry-id], [data-browse-grid-entry-id]"))
      .find((candidate) => candidate.dataset.browseEntryId === entryId || candidate.dataset.browseGridEntryId === entryId);
    const listOrGrid = root.querySelector<HTMLElement>(
      "[data-shared-file-list-source=\"browse\"], [data-shared-file-grid-source=\"browse\"]"
    );
    const active = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const activeInBrowse = Boolean(active && listOrGrid?.contains(active) && isValidFocusTarget(active));
    const restoreFocusElement = activeInBrowse
      ? active
      : listOrGrid?.isConnected
        ? listOrGrid
        : row?.isConnected
          ? row
          : null;
    const rect = row?.getBoundingClientRect();
    const width = 260;
    cancelPendingClose();
    const height = Math.min(
      window.innerHeight - 16,
      entry.entryKind === "directory" ? 520 : 560,
    );
    setContextMenu({
      entry,
      restoreFocusElement,
      x: clamp(anchorX ?? rect?.left ?? 8, width, window.innerWidth),
      y: clamp(anchorY ?? rect?.bottom ?? 8, height, window.innerHeight)
    });
  }, [cancelPendingClose, paneRoot, source.selectEntry, source.selectedIds]);

  const closeContextMenu = useCallback((
    reason: CloseReason = "action",
    pointerTarget: EventTarget | null = null
  ) => {
    if (!contextMenu) return;
    const restoreTarget = contextMenu.restoreFocusElement;
    const finish = () => {
      setContextMenu(null);
      setContextClosing(false);
      if (reason === "source-change" || reason === "dialog-handoff" || reason === "escape") return;
      requestAnimationFrame(() => {
        if (reason === "outside-pointer") {
          const active = document.activeElement instanceof HTMLElement ? document.activeElement : null;
          if (isValidFocusTarget(active)) return;
          const pointerElement = focusablePointerTarget(pointerTarget);
          if (pointerElement) {
            pointerElement.focus();
            if (document.activeElement === pointerElement) return;
          }
        }
        restoreFocus(restoreTarget);
      });
    };
    if (reason === "escape") restoreFocus(restoreTarget);
    if (reason === "action" || reason === "source-change" || reason === "dialog-handoff" || prefersReducedMotion()) {
      cancelPendingClose();
      finish();
      return;
    }
    if (contextClosing) return;
    // Escape returns focus before the menu goes inert; outside clicks leave
    // focus to the pointer target and are reconciled after the exit.
    setContextClosing(true);
    closeTimerRef.current = window.setTimeout(() => {
      closeTimerRef.current = null;
      finish();
    }, 130);
  }, [cancelPendingClose, contextClosing, contextMenu, restoreFocus]);

  useEffect(() => {
    if (!contextMenu) return;
    const closeOnPointer = (event: globalThis.PointerEvent) => closeContextMenu("outside-pointer", event.target);
    document.addEventListener("pointerdown", closeOnPointer);
    return () => {
      document.removeEventListener("pointerdown", closeOnPointer);
    };
  }, [closeContextMenu, contextMenu]);

  const openFocusedContextMenu = useCallback((entryOrEvent?: BrowsePresentationEntry) => {
    // A column can name the row it wants the menu for; the list/grid path
    // resolves it from the source's focus instead. A React onClick handler can
    // also be wired directly, so anything that is not an entry falls back to
    // the focused row rather than being treated as one.
    const entry = entryOrEvent !== null
      && typeof entryOrEvent === "object"
      && "entryRef" in entryOrEvent
      ? entryOrEvent
      : undefined;
    if (entry !== undefined) {
      openContextMenu(entry, undefined, undefined, false);
      return;
    }
    const target = resolveBrowseContextMenuTarget({
      entries: source.entries,
      focusedId: source.focusedId,
      selectedIds: source.selectedIds
    });
    if (target) openContextMenu(target.entry, undefined, undefined, false);
  }, [openContextMenu, source.entries, source.focusedId, source.selectedIds]);

  const handleRowContextMenu = useCallback((event: MouseEvent<HTMLElement>, entry: BrowsePresentationEntry) => {
    event.preventDefault();
    openContextMenu(entry, event.clientX, event.clientY);
  }, [openContextMenu]);

  return { contextMenu, contextClosing, openContextMenu, closeContextMenu, openFocusedContextMenu, handleRowContextMenu };
}

function clamp(value: number, size: number, extent: number) {
  return Math.max(8, Math.min(value, extent - size - 8));
}

function isValidFocusTarget(target: HTMLElement | null) {
  return Boolean(target?.isConnected
    && target !== document.body
    && target !== document.documentElement
    && (target.tabIndex >= 0 || target.matches("button, input, select, textarea, a[href], [contenteditable='true']")));
}

function focusablePointerTarget(target: EventTarget | null) {
  const element = target instanceof HTMLElement ? target : null;
  if (isValidFocusTarget(element)) return element;
  const closest = element?.closest<HTMLElement>("button, input, select, textarea, a[href], [contenteditable='true']") ?? null;
  return isValidFocusTarget(closest) ? closest : null;
}
