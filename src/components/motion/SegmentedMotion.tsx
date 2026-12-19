import { useEffect } from "react";
import { prefersReducedMotion } from "../../utils/motion";

const SEGMENT_GROUP_SELECTOR = [
  ".zc-seg",
  "[data-segmented-control='true']",
  ".settings-v340-segment:not(button)",
  ".file-library-view-switch"
].join(",");

const ACTIVE_SEGMENT_SELECTOR = [
  "button[aria-pressed='true']",
  "button[aria-selected='true']",
  "button[aria-checked='true']",
  "[role='radio'][aria-checked='true']",
  "[role='tab'][aria-selected='true']"
].join(",");

export function syncSegmentGroupPosition(group: HTMLElement, allowAnimate: boolean) {
  const active = Array.from(group.children).find(
    (child): child is HTMLElement => child instanceof HTMLElement && child.matches(ACTIVE_SEGMENT_SELECTOR)
  );
  if (!active) {
    group.removeAttribute("data-zc-seg-ready");
    group.removeAttribute("data-zc-seg-animate");
    return;
  }
  const width = active.offsetWidth;
  const height = active.offsetHeight;
  if (width < 2 || height < 2) return;
  const x = active.offsetLeft;
  const y = active.offsetTop;
  const prevKey = group.getAttribute("data-zc-seg-pos");
  const nextKey = `${x}:${y}:${width}:${height}`;
  const wasReady = group.getAttribute("data-zc-seg-ready") === "true";

  if (wasReady && prevKey === nextKey) return;
  if (wasReady && allowAnimate && prevKey && prevKey !== nextKey && !prefersReducedMotion()) {
    group.setAttribute("data-zc-seg-animate", "true");
  } else {
    group.removeAttribute("data-zc-seg-animate");
  }

  group.style.setProperty("--zc-seg-x", `${x}px`);
  group.style.setProperty("--zc-seg-y", `${y}px`);
  group.style.setProperty("--zc-seg-w", `${width}px`);
  group.style.setProperty("--zc-seg-h", `${height}px`);
  group.setAttribute("data-zc-seg-pos", nextKey);
  group.setAttribute("data-zc-seg-ready", "true");
}

/**
 * Delegated sliding-pill indicator for segmented controls across the app.
 *
 * Updates CSS custom properties consumed by a pure `::before` thumb so zero
 * extra DOM elements are injected into segmented button groups.
 */
export function SegmentedMotion() {
  useEffect(() => {
    if (typeof document === "undefined") return undefined;

    const observed = new WeakSet<HTMLElement>();
    const resizeObserver = typeof ResizeObserver !== "undefined"
      ? new ResizeObserver((entries) => {
          for (const entry of entries) {
            if (entry.target instanceof HTMLElement) {
              const group = entry.target.matches(SEGMENT_GROUP_SELECTOR)
                ? entry.target
                : entry.target.closest<HTMLElement>(SEGMENT_GROUP_SELECTOR);
              if (group) syncSegmentGroupPosition(group, false);
            }
          }
        })
      : null;

    function register(group: HTMLElement) {
      if (!observed.has(group)) {
        observed.add(group);
        // Its first observer delivery already runs before paint. Avoid a
        // synchronous layout in the mutation callback while the pane mounts.
        if (resizeObserver) {
          resizeObserver.observe(group);
          return;
        }
      }
      syncSegmentGroupPosition(group, false);
    }

    document.querySelectorAll<HTMLElement>(SEGMENT_GROUP_SELECTOR).forEach(register);

    // Virtualized file rows change constantly. Inspect only new subtrees and
    // coalesce the old and new selection mutations into one geometry read.
    const mutationObserver = new MutationObserver(records => {
      const changed = new Set<HTMLElement>();
      const added = new Set<HTMLElement>();
      for (const record of records) {
        if (record.target instanceof HTMLElement) {
          const group = record.target.closest<HTMLElement>(SEGMENT_GROUP_SELECTOR);
          if (group) changed.add(group);
        }
        for (const node of record.addedNodes) {
          if (!(node instanceof HTMLElement)) continue;
          if (node.matches(SEGMENT_GROUP_SELECTOR)) added.add(node);
          if (node.childElementCount) {
            node.querySelectorAll<HTMLElement>(SEGMENT_GROUP_SELECTOR).forEach(group => added.add(group));
          }
        }
      }
      added.forEach(group => { if (group.isConnected) register(group); });
      changed.forEach(group => {
        if (group.isConnected && !added.has(group)) syncSegmentGroupPosition(group, true);
      });
    });

    mutationObserver.observe(document.body, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ["aria-pressed", "aria-selected", "aria-checked"]
    });

    let rafId = 0;
    const onWindowResize = () => {
      if (rafId) return;
      rafId = requestAnimationFrame(() => {
        rafId = 0;
        document.querySelectorAll<HTMLElement>(SEGMENT_GROUP_SELECTOR).forEach(register);
      });
    };
    window.addEventListener("resize", onWindowResize);

    return () => {
      if (rafId) cancelAnimationFrame(rafId);
      mutationObserver.disconnect();
      resizeObserver?.disconnect();
      window.removeEventListener("resize", onWindowResize);
    };
  }, []);

  return null;
}
