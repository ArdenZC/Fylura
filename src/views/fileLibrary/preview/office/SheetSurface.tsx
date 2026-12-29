import { OfficeChart } from "./OfficeChart";
import { useLayoutEffect, useRef, type ReactNode } from "react";
import type { OfficeNode as N } from "../../../../types/fileWorkspace";
import { Picture } from "./parts";

type Anchor = { col: number; row: number; dx: number; dy: number };
export type Drawing = { node: N; from: Anchor; to?: Anchor; w: number; h: number };

// Setting scroll padding for the first time after measurement can cause
// WebKit to lay out every cell again. Seed it alongside the sticky offsets.
function panePadding({ left, top }: { left: number; top: number }) {
  return {
    scrollPaddingLeft: left ? left + 4 + "px" : "",
    scrollPaddingTop: top ? top + 4 + "px" : "",
  };
}

// A wrapped cell can be taller than its saved row. Use the actual grid edges
// in unscaled CSS pixels for both frozen panes and picture anchor offsets.
export function SheetSurface({
  widths,
  theme,
  heights,
  drawings,
  freezeX,
  freezeY,
  initialPane,
  children,
}: {
  widths: number[];
  theme: N[];
  heights: number[];
  drawings: Drawing[];
  freezeX: number;
  freezeY: number;
  initialPane: { left: number; top: number };
  children: ReactNode;
}) {
  const host = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const box = host.current,
      table = box?.querySelector("table");
    if (!box || !table || (!drawings.length && !freezeX && !freezeY)) return;
    const images = box.querySelectorAll<HTMLElement>(".zc-sheet-picture");
    const rows = Array.from(table.querySelectorAll<HTMLTableRowElement>("tbody > tr"));
    const cols = Array.from(table.querySelectorAll<HTMLTableCellElement>("thead th"));
    const frozen = table.querySelectorAll<HTMLElement>("[data-col]");
    function offsets(sizes: number[], positions: number[], end: number) {
      let i = 0;
      const edges = sizes.map((size) => {
        const v = positions[i] ?? end;
        if (size) i++;
        return v;
      });
      return [...edges, end];
    }
    const pin = drawings.map(() => ({ x: false, y: false }));
    const moveDrawings = (left: number, top: number) => {
      pin.forEach((p, i) => {
        images[i].style.transform = "translate(" + (p.x ? left : 0) + "px," + (p.y ? top : 0) + "px)";
      });
    };
    const sync = () => moveDrawings(box.scrollLeft, box.scrollTop);
    const measure = () => {
      const leftEdges: number[] = [];
      let edge = cols[0].offsetWidth;
      for (const c of cols.slice(1)) {
        leftEdges.push(edge);
        edge += c.offsetWidth;
      }
      const x = offsets(widths, leftEdges, table.offsetWidth);
      const y = offsets(
        heights,
        rows.map((r) => r.offsetTop),
        table.offsetHeight
      );
      const top = y[freezeY] ?? table.offsetHeight,
        left = x[freezeX] ?? table.offsetWidth;
      const pinTop = freezeY > 0 && top < box.clientHeight * 0.65;
      const pinLeft = freezeX > 0 && left < box.clientWidth * 0.65;
      const scrollX = box.scrollLeft, scrollY = box.scrollTop;
      box.toggleAttribute("data-pin-rows", pinTop);
      box.toggleAttribute("data-pin-cols", pinLeft);
      Object.assign(box.style, panePadding({ left: pinLeft ? left : 0, top: pinTop ? top : 0 }));
      let r = 0;
      for (let i = 0; i < Math.min(heights.length, freezeY); i++) {
        if (heights[i]) rows[r++].style.setProperty("--sheet-top", y[i] + "px");
      }
      for (const cell of frozen) {
        cell.style.setProperty("--sheet-left", x[Number(cell.dataset.col)] + "px");
      }
      drawings.forEach(({ from, to, w, h }, i) => {
        const px = x[from.col] + from.dx,
          py = y[from.row] + from.dy;
        const width = to ? x[to.col] + to.dx - px : w,
          height = to ? y[to.row] + to.dy - py : h;
        const pinnedX = pinLeft && from.col < freezeX,
          pinnedY = pinTop && from.row < freezeY;
        pin[i] = { x: pinnedX, y: pinnedY };
        Object.assign(images[i].style, {
          zIndex: pinnedX && pinnedY ? 4 : pinnedY ? 3 : pinnedX ? 2 : 1,
          left: px + "px",
          top: py + "px",
          width: Math.max(0, width) + "px",
          height: Math.max(0, height) + "px",
        });
      });
      moveDrawings(scrollX, scrollY);
    };
    measure();
    if (drawings.length && (freezeX || freezeY)) box.addEventListener("scroll", sync, { passive: true });
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    observer?.observe(box);
    observer?.observe(table);
    return () => {
      observer?.disconnect();
      box.removeEventListener("scroll", sync);
    };
  }, [drawings, freezeX, freezeY, widths, heights]);
  return (
    <div ref={host} className="zc-preview-sheet zc-layout-sheet" tabIndex={0}
      style={panePadding(initialPane)}
      data-pin-rows={freezeY ? "" : undefined} data-pin-cols={freezeX ? "" : undefined}>
      <div style={{ position: "relative", width: "fit-content" }}>
        {children}
        {drawings.map(({ node, w, h }, i) => (
          <div key={i} className="zc-sheet-picture">
            {node.k === "chart" ? (
              <OfficeChart node={node} theme={theme} width={w} height={h} />
            ) : (
              <Picture node={node} />
            )}
          </div>
        ))}
      </div>
    </div>
  );
}
