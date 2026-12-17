import { useEffect } from "react";
import { prefersReducedMotion } from "../../utils/motion";

const SEGMENT_GROUP_SELECTOR = [
  ".zc-seg",
  "[data-segmented-control='true']",
  ".settings-v340-segment",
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

  if (wasReady && allowAnimate && prevKey && prevKey !== nextKey && !prefersReducedMotion()) {
    group.setAttribute("data-zc-seg-animate", "true");
  } else if (!wasReady) {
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

    const scanAll = (allowAnimate: boolean) => {
      document.querySelectorAll<HTMLElement>(SEGMENT_GROUP_SELECTOR).forEach((group) => {
        if (!observed.has(group)) {
          observed.add(group);
          resizeObserver?.observe(group);
        }
        syncSegmentGroupPosition(group, allowAnimate);
      });
    };

    scanAll(false);

    let rafId = 0;
    const scheduleScan = (allowAnimate: boolean) => {
      if (rafId) cancelAnimationFrame(rafId);
      rafId = requestAnimationFrame(() => {
        rafId = 0;
        scanAll(allowAnimate);
      });
    };

    const mutationObserver = new MutationObserver((records) => {
      let hasStateChange = false;
      let hasSubtreeChange = false;
      for (const record of records) {
        if (record.type === "attributes") {
          const target = record.target;
          if (target instanceof HTMLElement) {
            const group = target.closest<HTMLElement>(SEGMENT_GROUP_SELECTOR);
            if (group) {
              syncSegmentGroupPosition(group, true);
              hasStateChange = true;
            }
          }
        } else if (record.type === "childList") {
          hasSubtreeChange = true;
        }
      }
      if (hasSubtreeChange && !hasStateChange) {
        scheduleScan(false);
      }
    });

    mutationObserver.observe(document.body, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ["aria-pressed", "aria-selected", "aria-checked"]
    });

    const onWindowResize = () => scheduleScan(false);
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
