import { useLayoutEffect, useRef, type RefObject } from "react";

// WebKit sends a cumulative gesture scale. Chromium sends incremental Ctrl+wheel
// deltas. Keep ordinary two-finger scrolling entirely native.
export function bindPinch(node: HTMLElement, change: (factor: number) => void) {
  let previous = 0;
  const gesture = (event: Event) => {
    const scale = (event as Event & { scale: number }).scale;
    if (event.type === "gestureend") {
      previous = 0;
      return;
    }
    if (!Number.isFinite(scale) || scale <= 0) return;
    event.preventDefault();
    if (event.type === "gesturechange" && previous) change(scale / previous);
    previous = scale;
  };
  const wheel = (event: WheelEvent) => {
    if (!event.ctrlKey || event.altKey || event.metaKey || event.shiftKey || !event.deltaY ||
        event.defaultPrevented || !event.cancelable) return;
    event.preventDefault();
    if (!previous) change(Math.exp(-Math.max(-50, Math.min(50, event.deltaY * (event.deltaMode ? 16 : 1))) / 100));
  };
  const events = ["gesturestart", "gesturechange", "gestureend"];
  events.forEach(type => node.addEventListener(type, gesture, { passive: false }));
  node.addEventListener("wheel", wheel, { passive: false });
  return () => {
    events.forEach(type => node.removeEventListener(type, gesture));
    node.removeEventListener("wheel", wheel);
  };
}

export function usePreviewPinch(ref: RefObject<HTMLDivElement | null>, key: string | null,
  scale: number, min: number, max: number, commit: (value: number) => void, defer = false) {
  const latest = useRef({ scale, commit });
  const center = useRef<{ x: number; y: number } | null>(null);
  useLayoutEffect(() => {
    const node = ref.current;
    const point = center.current;
    center.current = null;
    if (!node || !point) return;
    node.scrollLeft = point.x * node.scrollWidth - node.clientWidth / 2;
    node.scrollTop = point.y * node.scrollHeight - node.clientHeight / 2;
  }, [scale, key, ref]);
  useLayoutEffect(() => { latest.current = { scale, commit }; });
  useLayoutEffect(() => {
    const node = ref.current;
    if (!node || key === null) return;
    let pending = 0, timer = 0, frame = 0;
    const apply = () => {
      frame = 0;
      node.style.removeProperty("--pinch-preview");
      if (pending !== latest.current.scale && node.scrollWidth && node.scrollHeight) {
        center.current = {
          x: (node.scrollLeft + node.clientWidth / 2) / node.scrollWidth,
          y: (node.scrollTop + node.clientHeight / 2) / node.scrollHeight
        };
        latest.current.commit(pending);
      }
      pending = 0;
    };
    const unbind = bindPinch(node, factor => {
      pending = Math.min(max, Math.max(min, (pending || latest.current.scale) * factor));
      if (defer) {
        // Avoid restarting every nearby PDF.js page on each gesture sample.
        node.style.setProperty("--pinch-preview", String(pending / latest.current.scale));
        clearTimeout(timer);
        timer = window.setTimeout(apply, 120);
      } else if (!frame) frame = requestAnimationFrame(apply);
    });
    return () => {
      unbind();
      clearTimeout(timer);
      if (frame) cancelAnimationFrame(frame);
      node.style.removeProperty("--pinch-preview");
    };
  }, [ref, key, min, max, defer]);
}
