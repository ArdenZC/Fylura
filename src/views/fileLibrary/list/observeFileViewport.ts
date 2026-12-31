import { observeElementRect } from "@tanstack/react-virtual";

// Retained tabs and panes become display:none. Reporting that 0 × 0 box to
// the virtualizer unmounts every row until after the next visible paint.
export const observeFileViewport: typeof observeElementRect = (instance, publish) =>
  observeElementRect(instance, (rect) => {
    if (!rect.width && !rect.height) return;
    const viewport = instance.scrollElement;
    const oldHeight = instance.scrollRect?.height ?? 0;
    if (viewport && rect.height > 0 && rect.height < oldHeight) {
      // Preserve a visible keyboard target across a shrink, without snapping
      // back to a selection the user already scrolled out of view.
      const id = viewport.getAttribute("aria-activedescendant");
      const row = id && viewport.ownerDocument.getElementById(id);
      if (row && viewport.contains(row)) {
        const bounds = row.getBoundingClientRect();
        const top = bounds.top - viewport.getBoundingClientRect().top;
        const bottom = top + bounds.height;
        if (top >= 0 && top < oldHeight && bottom > rect.height) {
          viewport.scrollTop += Math.min(top, bottom - rect.height);
        }
      }
    }
    publish(rect);
  });
