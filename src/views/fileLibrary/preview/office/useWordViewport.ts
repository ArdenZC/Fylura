import { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";

type Point = { part: number; local: number };

function atTop(nodes: HTMLCollection, y: number) {
  let low = 0, high = nodes.length;
  while (low < high) {
    const mid = (low + high) >> 1;
    if (nodes[mid].getBoundingClientRect().top <= y) low = mid + 1;
    else high = mid;
  }
  return Math.max(0, low - 1);
}

// Keep a lightweight position for each backend selector. Only nearby flows
// mount their document trees. Scrolling, keyboard paging and scrollbar drags
// use the same scroll owner, including while the next layout is in flight.
export function useWordViewport(count: number, zoom: number, plain: boolean, target?: number) {
  const box = useRef<HTMLDivElement>(null);
  const body = useRef<HTMLDivElement>(null);
  const heights = useRef(new Map<number, number>());
  const anchor = useRef<{ part: number; top: number; scroll: number; height: number; width: number } | null>(null);
  const chosen = useRef<(Point & { scroll: number }) | null>(null);
  const landing = useRef<number | null>(null);
  const [view, setView] = useState({ part: 0, local: 0, first: 0, last: 0 });
  const { part, first, last } = view;
  const wanted = useMemo(() => {
    const indices = new Set<number>();
    if (target !== undefined) indices.add(target);
    indices.add(part);
    for (let i = first; i <= last; i++) indices.add(i);
    return [...indices];
  }, [first, last, part, target]);
  const inspect = useCallback(() => {
    const area = box.current;
    const slots = body.current?.children;
    if (!area || !area.clientHeight || !slots?.length) return;
    const bounds = area.getBoundingClientRect();
    if (!bounds.height) return;
    // A resize changes the height of every unmeasured page. Preserve the
    // reader's position within the same flow even if scrollTop was clamped.
    // The same correction covers expanding a placeholder above the viewport.
    const old = anchor.current;
    if (old && slots[old.part] && old.height &&
        (old.width !== bounds.width || Math.abs(area.scrollTop - old.scroll) < 1)) {
      const now = slots[old.part].getBoundingClientRect();
      const delta = now.top - bounds.top - old.top * (old.top < 0 ? now.height / old.height : 1);
      if (Math.abs(delta) >= 1) {
        area.scrollTop += delta;
        if (chosen.current) chosen.current.scroll = area.scrollTop;
      }
    }
    const y = bounds.top + Math.min(100, area.clientHeight / 4);
    const bottom = area.scrollTop > 0 && area.scrollTop + area.clientHeight >= area.scrollHeight - 1;
    const selection = chosen.current;
    if (selection) {
      const selected = slots[selection.part]?.getBoundingClientRect();
      if (Math.abs(selection.scroll - area.scrollTop) > 1 || !selected ||
          selected.bottom <= bounds.top || selected.top >= bounds.bottom) chosen.current = null;
    }
    const mark = body.current?.querySelector("mark");
    const rect = mark?.getBoundingClientRect();
    const match = rect && rect.bottom > bounds.top && rect.top < bounds.bottom ? mark : undefined;
    const hit = match?.closest<HTMLElement>("[data-word-slot]");
    const current = chosen.current?.part ?? (hit ? Number(hit.dataset.wordSlot)
      : bottom ? slots.length - 1 : atTop(slots, y));
    const slot = slots[current];
    const pages = slot.getElementsByClassName("zc-word-page");
    const paper = match?.closest(".zc-word-page");
    const found = paper ? Array.from(pages).indexOf(paper) : -1;
    const local = chosen.current?.local ?? (found >= 0 ? found
      : bottom ? Math.max(0, pages.length - 1) : atTop(pages, y));
    const boundsOfSlot = slot.getBoundingClientRect();
    anchor.current = { part: current, top: boundsOfSlot.top - bounds.top,
      scroll: area.scrollTop, height: boundsOfSlot.height, width: bounds.width };
    // Begin reading before the seam, with a hard bound even at extreme zoom.
    const margin = Math.max(480, area.clientHeight);
    const start = Math.max(current - 1, Math.min(current, atTop(slots, bounds.top - margin)));
    const end = Math.min(current + 2, Math.max(current, atTop(slots, bounds.bottom + margin)));
    setView(old => old.part === current && old.local === local && old.first === start && old.last === end
      ? old : { part: current, local, first: start, last: end });
  }, []);

  useLayoutEffect(() => {
    const area = box.current!;
    const root = body.current!;
    let frame = 0;
    const schedule = () => {
      if (!frame) frame = requestAnimationFrame(() => { frame = 0; inspect(); });
    };
    const resize = typeof ResizeObserver !== "undefined" ? new ResizeObserver(schedule) : null;
    resize?.observe(area);
    resize?.observe(root);
    area.addEventListener("scroll", schedule, { passive: true });
    return () => {
      resize?.disconnect();
      area.removeEventListener("scroll", schedule);
      if (frame) cancelAnimationFrame(frame);
    };
  }, [inspect]);

  useLayoutEffect(() => { heights.current.clear(); }, [plain]);
  useLayoutEffect(() => {
    // WebKit may temporarily clamp the scroll range while React replaces
    // earlier mounted flows with spacers. Commit the jump on the final tree.
    if (landing.current !== null) {
      box.current!.scrollTop = landing.current;
      if (chosen.current) chosen.current.scroll = box.current!.scrollTop;
      landing.current = null;
    }
    const slots = body.current!.children;
    for (const i of wanted) {
      const slot = slots[i];
      if (!slot?.hasAttribute("data-word-part-index")) continue;
      const height = slot.getBoundingClientRect().height;
      if (height) heights.current.set(i, height * 100 / zoom);
    }
    inspect();
  });

  function select(point: Point, page?: Element) {
    const area = box.current!;
    if (page) area.scrollTop += page.getBoundingClientRect().top - area.getBoundingClientRect().top - 6;
    anchor.current = null;
    landing.current = area.scrollTop;
    chosen.current = { ...point, scroll: area.scrollTop };
    setView(old => ({ ...point, first: point.part >= old.first && point.part <= old.last ? old.first : point.part,
      last: point.part >= old.first && point.part <= old.last ? old.last : point.part }));
  }

  function reserve(i: number, pages = 1) {
    // Bound the total scroll range even for 512 selectors at 200% zoom.
    const measured = heights.current.get(i);
    return measured ? Math.min(measured, 14000) : "min(14000px, " + (Math.max(1, pages) * 1123) +
      "px, " + (Math.max(1, pages) * 141) + "cqi)";
  }
  return { box, body, view, wanted, select, reserve };
}
