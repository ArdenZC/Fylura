import { createElement, useCallback, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent, type RefObject } from "react";
import { createPortal } from "react-dom";
import type { PresentationInteractionProjection } from "./interactionContracts";
import {
  idsIntersectingSelection,
  intersectSelectionRects,
  selectionEntryRectToContent,
  selectionRectFromPoints,
  selectionRectToContent,
  type SelectionRect
} from "./browseMarquee";

const EDGE_ZONE = 28;
const MAX_SCROLL_STEP = 22;
const MIN_DRAG_DISTANCE = 4;

interface ActiveMarquee {
  pointerId: number;
  startX: number;
  startY: number;
  x: number;
  y: number;
  additive: boolean;
  moved: boolean;
  anchorLeft: number;
  anchorTop: number;
  listeners: AbortController;
  entryRects: Map<string, SelectionRect>;
  frame: number | null;
}

function measureDrag(root: HTMLElement, active: ActiveMarquee, viewport: DOMRect) {
  const { scrollLeft, scrollTop } = root;
  // Keep the starting point fixed in content coordinates, even after its row
  // is virtualized away. Only the visible overlay is clipped to this pane.
  const rect = selectionRectFromPoints(
    viewport.left + active.anchorLeft - scrollLeft,
    viewport.top + active.anchorTop - scrollTop,
    active.x, active.y
  );
  for (const element of root.querySelectorAll<HTMLElement>("[data-browse-entry-id], [data-browse-grid-entry-id]")) {
    const id = element.dataset.browseEntryId ?? element.dataset.browseGridEntryId;
    if (id) active.entryRects.set(id, selectionEntryRectToContent(
      element.getBoundingClientRect(), viewport, scrollLeft, scrollTop
    ));
  }
  return rect;
}

/** Marquee selection is only an input method; BrowseSourceOwner remains the selection authority. */
export function useBrowseMarqueeSelection(
  rootRef: RefObject<HTMLElement | null>,
  interaction: PresentationInteractionProjection
) {
  const interactionRef = useRef(interaction);
  interactionRef.current = interaction;
  const activeRef = useRef<ActiveMarquee | null>(null);
  const [rectangle, setRectangle] = useState<SelectionRect | null>(null);

  const stop = useCallback((commit: boolean, pointerId?: number, finalX?: number, finalY?: number) => {
    const active = activeRef.current;
    if (!active || (pointerId !== undefined && active.pointerId !== pointerId)) return;
    if (commit && finalX !== undefined && finalY !== undefined) {
      active.x = finalX;
      active.y = finalY;
      active.moved ||= Math.hypot(active.x - active.startX, active.y - active.startY) >= MIN_DRAG_DISTANCE;
    }
    activeRef.current = null;
    active.listeners.abort();
    if (active.frame !== null) cancelAnimationFrame(active.frame);
    const root = rootRef.current;
    if (root) {
      try {
        if (root.hasPointerCapture(active.pointerId)) root.releasePointerCapture(active.pointerId);
      } catch {
        // A browser may release pointer capture before pointerup is delivered.
      }
      if (commit && !active.moved && !active.additive) {
        interactionRef.current.actions.clearSelection();
      } else if (commit && active.moved) {
        const bounds = root.getBoundingClientRect();
        const rect = measureDrag(root, active, bounds);
        const content = selectionRectToContent(rect, bounds, root.scrollLeft, root.scrollTop);
        interactionRef.current.actions.selectIds?.(idsIntersectingSelection(active.entryRects, content), active.additive);
      }
    }
    setRectangle(null);
  }, [rootRef]);

  const tick = useCallback(() => {
    const active = activeRef.current;
    const root = rootRef.current;
    if (!active || !root) return;
    const bounds = root.getBoundingClientRect();
    const distance = Math.hypot(active.x - active.startX, active.y - active.startY);
    active.moved ||= distance >= MIN_DRAG_DISTANCE;
    if (active.moved) {
      const scroll = (position: number, min: number, max: number) => {
        if (position < min + EDGE_ZONE) return -Math.min(MAX_SCROLL_STEP, Math.max(1, min + EDGE_ZONE - position));
        if (position > max - EDGE_ZONE) return Math.min(MAX_SCROLL_STEP, Math.max(1, position - (max - EDGE_ZONE)));
        return 0;
      };
      const dy = scroll(active.y, bounds.top, bounds.bottom);
      const dx = scroll(active.x, bounds.left, bounds.right);
      if (dy) root.scrollTop += dy;
      if (dx) root.scrollLeft += dx;
      const visible = intersectSelectionRects(measureDrag(root, active, bounds), bounds);
      setRectangle(previous => previous?.left === visible?.left && previous?.top === visible?.top &&
        previous?.right === visible?.right && previous?.bottom === visible?.bottom ? previous : visible);
    }
    active.frame = requestAnimationFrame(tick);
  }, [rootRef]);

  const onPointerDown = useCallback((event: ReactPointerEvent<HTMLElement>) => {
    const current = interactionRef.current;
    if (current.source !== "browse" || !current.actions.selectIds || event.button !== 0 || event.altKey || event.defaultPrevented || !event.isPrimary) return;
    const target = event.target;
    if (!(target instanceof Element) || target.closest("[data-file-entry-kind],button,input,select,textarea,a,[role=button],[role=menuitem]")) return;
    if (!event.currentTarget.contains(target)) return;
    const root = rootRef.current;
    if (!root || activeRef.current) return;
    const viewport = root.getBoundingClientRect();
    if (event.clientX >= viewport.left + root.clientLeft + root.clientWidth ||
        event.clientY >= viewport.top + root.clientTop + root.clientHeight) return;
    const active: ActiveMarquee = {
      pointerId: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      x: event.clientX,
      y: event.clientY,
      additive: event.ctrlKey || event.metaKey || event.shiftKey,
      moved: false,
      anchorLeft: event.clientX - viewport.left + root.scrollLeft,
      anchorTop: event.clientY - viewport.top + root.scrollTop,
      listeners: new AbortController(),
      entryRects: new Map(),
      frame: null
    };
    activeRef.current = active;
    try {
      root.setPointerCapture(event.pointerId);
    } catch {
      activeRef.current = null;
      return;
    }
    // Native text selection can start a browser drag on the next gesture,
    // cancelling pointer capture midway through marquee selection.
    event.preventDefault();
    root.focus({ preventScroll: true });
    const { signal } = active.listeners;
    window.addEventListener("keydown", key => {
      if (key.key !== "Escape" || key.isComposing || key.keyCode === 229) return;
      key.preventDefault();
      key.stopPropagation();
      stop(false);
    }, { capture: true, signal });
    window.addEventListener("blur", () => stop(false), { signal });
    active.frame = requestAnimationFrame(tick);
  }, [rootRef, stop, tick]);

  const onPointerMove = useCallback((event: ReactPointerEvent<HTMLElement>) => {
    const active = activeRef.current;
    if (!active || active.pointerId !== event.pointerId) return;
    active.x = event.clientX;
    active.y = event.clientY;
    active.moved ||= Math.hypot(active.x - active.startX, active.y - active.startY) >= MIN_DRAG_DISTANCE;
    if (active.moved) event.preventDefault();
  }, []);

  const onPointerUp = useCallback((event: ReactPointerEvent<HTMLElement>) => stop(true, event.pointerId, event.clientX, event.clientY), [stop]);
  const onPointerCancel = useCallback((event: ReactPointerEvent<HTMLElement>) => stop(false, event.pointerId), [stop]);

  const source = interaction.source === "browse" ? interaction.collection?.provenance : null;
  useEffect(() => () => stop(false), [stop, source?.sessionId, source?.enumerationId]);

  return {
    // Glass containers establish fixed-position containing blocks. Render the
    // viewport coordinates outside them so the box tracks the pointer.
    overlay: rectangle ? createPortal(createElement("div", {
      className: "file-selection-marquee", "aria-hidden": true,
      style: {
        left: rectangle.left, top: rectangle.top,
        width: rectangle.right - rectangle.left, height: rectangle.bottom - rectangle.top
      }
    }), document.body) : null,
    // Managed Library does not use Browse's pointer capture or marquee.
    onBackgroundClick: interaction.source === "library" ? (event: import("react").MouseEvent<HTMLElement>) => {
      if (event.button || event.ctrlKey || event.shiftKey || event.metaKey || event.altKey || event.defaultPrevented) return;
      const target = event.target;
      if (target instanceof Element && event.currentTarget.contains(target)
        && !target.closest("[data-file-entry-kind],button,input,select,textarea,a,[role=button],[role=menuitem]")) {
        interaction.actions.clearSelection();
      }
    } : undefined,
    onPointerDown,
    onPointerMove,
    onPointerUp,
    onPointerCancel
  };
}
