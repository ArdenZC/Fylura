import { useLayoutEffect, useRef, type ReactNode } from "react";
import { builtins, createSheetCellText } from "./sheetFormats";
import { sheetStyle } from "./sheetStyle";
import { enabled } from "./officeColors";
import type { OfficeNode as N } from "../../../../types/fileWorkspace";
import { all, child, num } from "./parts";
import { SheetSurface, type Drawing } from "./SheetSurface";

// Restrict the number of actual DOM cells, including empty gaps between addresses.
const colName = (i: number) =>
  i < 26 ? String.fromCharCode(i + 65) : "A" + String.fromCharCode(i - 26 + 65);
const rowHeaderWidth = 44;
const columnHeaderHeight = 27;
function address(ref?: string) {
  const match = /^([A-Z]{1,3})([1-9]\d{0,6})$/.exec(ref ?? "");
  if (!match) return;
  return {
    x: Array.from(match[1]).reduce((n, c) => n * 26 + c.charCodeAt(0) - 64, 0) - 1,
    y: Number(match[2]) - 1,
  };
}

export function Sheet({
  page,
  styles,
  lines,
  fallback,
}: {
  page: N;
  styles: N[];
  lines: string[];
  fallback: ReactNode;
}) {
  const values = new Map<string, string>();
  let rows = 1,
    cols = 1;
  for (const line of lines) {
    const split = line.indexOf("\t"),
      ref = line.slice(0, split),
      pos = address(ref);
    if (split < 0 || !pos || values.has(ref)) return fallback;
    values.set(ref, line.slice(split + 1).replaceAll("\u2028", "\n"));
    rows = Math.max(rows, pos.y + 1);
    cols = Math.max(cols, pos.x + 1);
  }
  const defaults = child(page, "sheetFormatPr")?.a;
  const width = Array<number>(52).fill(num(defaults?.defaultColWidth, 80 / 7, 1, 100) * 7 + 5),
    height = Array<number>(1000).fill((num(defaults?.defaultRowHeight, 17.25, 1, 240) * 4) / 3);
  const view = child(page, "sheetView");
  const pane = child(view, "pane")?.a;
  const grid = !["0", "false"].includes(view?.a?.showGridLines ?? "");
  const frozen = pane?.state === "frozen" || pane?.state === "frozenSplit";
  const freezeX = frozen ? Math.trunc(num(pane?.xSplit, 0, 0, 52)) : 0;
  const freezeY = frozen ? Math.trunc(num(pane?.ySplit, 0, 0, 1000)) : 0;
  const format = sheetStyle(styles);
  const formats = new Map<string, N>();
  const custom = new Map(styles.filter((s) => s.k === "numFmt").map((s) => [s.a?.numFmtId, s.a?.formatCode]));
  const epoch1904 = ["1", "true"].includes(styles.find((s) => s.k === "workbookPr")?.a?.date1904 ?? "");
  const xfs = styles.find((s) => s.k === "cellXfs")?.c ?? [];
  for (const n of page.c ?? []) {
    if (n.k === "col") {
      const start = num(n.a?.min, 1, 1, 53) - 1,
        end = num(n.a?.max, 1, 1, 52);
      for (let i = start; i < end; i++)
        width[i] =
          enabled(n.a?.hidden) || n.a?.width === "0"
            ? 0
            : num(n.a?.width, (width[i] - 5) / 7, 1, 100) * 7 + 5;
    }
    if (n.k === "row") {
      const y = num(n.a?.r, 1) - 1;
      if (y >= 0 && y < height.length)
        height[y] =
          enabled(n.a?.hidden) || n.a?.ht === "0" ? 0 : (num(n.a?.ht, height[y] * 0.75, 1, 240) * 4) / 3;
      for (const cell of n.c ?? []) if (cell.a?.r) formats.set(cell.a.r, cell);
    }
  }
  if (rows > 1000 || cols > 52 || rows * cols > 6000) return fallback;
  type Merge = { rowSpan: number; colSpan: number; end: string };
  const merges = new Map<string, Merge | null>();
  let remaining = 6000;
  for (const m of all(page, "mergeCell")) {
    const [a, b] = (m.a?.ref ?? "").split(":").map(address);
    if (!a || !b || b.x < a.x || b.y < a.y || b.x >= 52 || b.y >= 1000 || (b.x + 1) * (b.y + 1) > 6000)
      continue;
    remaining -= (b.x - a.x + 1) * (b.y - a.y + 1);
    if (remaining < 0) return fallback;
    if (!width[a.x] || !height[a.y]) continue;
    const start = colName(a.x) + (a.y + 1);
    const end = colName(b.x) + (b.y + 1);
    const members: string[] = [];
    for (let y = a.y; y <= b.y; y++) for (let x = a.x; x <= b.x; x++) members.push(colName(x) + (y + 1));
    // Do not silently swallow populated cells in conflicting merge ranges.
    if (members.some((key) => merges.has(key) || (key !== start && values.has(key)))) continue;
    cols = Math.max(cols, b.x + 1);
    rows = Math.max(rows, b.y + 1);
    for (const key of members) merges.set(key, null);
    merges.set(start, {
      end,
      colSpan: width.slice(a.x, b.x + 1).filter(Boolean).length,
      rowSpan: height.slice(a.y, b.y + 1).filter(Boolean).length,
    });
  }
  // Anchor expansion used to re-sum every preceding row for each step.
  function edges(sizes: number[]) {
    const offsets = [0];
    for (const size of sizes) offsets.push(offsets[offsets.length - 1] + size);
    return offsets;
  }
  const left = edges(width), top = edges(height);
  const anchor = (n: N) => ({
    col: Math.trunc(num(child(n, "col")?.t)),
    row: Math.trunc(num(child(n, "row")?.t)),
    dx: num(child(n, "colOff")?.t) / 9525,
    dy: num(child(n, "rowOff")?.t) / 9525,
  });
  const drawings: Drawing[] = [];
  for (const n of all(page, "drawing").flatMap((n) => n.c ?? [])) {
    const start = child(n, "from"),
      end = child(n, "to"),
      ext = child(n, "ext")?.a;
    const chart = child(child(n, "graphicFrame"), "chart");
    const pos = n.k === "absoluteAnchor" ? child(n, "pos")?.a : undefined;
    if ((!start && !pos) || (!chart && (!child(n, "pic") || !all(n, "blip").length))) continue;
    const from = start ? anchor(start) : { col: 0, row: 0, dx: num(pos?.x) / 9525, dy: num(pos?.y) / 9525 },
      to = end ? anchor(end) : undefined;
    if (from.col >= 52 || from.row >= 1000 || (to && (to.row > 1000 || to.col > 52))) continue;
    const x = left[from.col] + from.dx,
      y = top[from.row] + from.dy;
    const w = to ? left[to.col] + to.dx - x : num(ext?.cx) / 9525;
    const h = to ? top[to.row] + to.dy - y : num(ext?.cy) / 9525;
    if (w <= 0 || h <= 0 || w > 4000 || h > 4000 || x > 6000 || y > 12000) continue;
    cols = Math.max(cols, from.col + 1, to?.col ?? 0);
    rows = Math.max(rows, from.row + 1, to?.row ?? 0);
    while (cols < 52 && left[cols] < x + w) cols++;
    while (rows < 1000 && top[rows] < y + h) rows++;
    drawings.push({ node: chart ?? n, from, to, w, h });
  }
  if (rows * cols > 6000) return fallback;
  const widths = width.slice(0, cols),
    heights = height.slice(0, rows);
  const visible = widths.map((_, i) => i).filter((i) => widths[i] > 0);
  function buildRows(doc: Document) {
    const formatCell = createSheetCellText(epoch1904);
    const rows = doc.createDocumentFragment();
    const templates = new Map<object, HTMLTableCellElement>();
    const columns = visible.map(c => ({ c, letter: colName(c) }));
    heights.forEach((h, r) => {
      if (!h) return;
      const row = doc.createElement("tr");
      row.style.height = h + "px";
      // Give the layout engine sticky cells on its first pass. Wrapped
      // rows and fractional columns are corrected after measurement.
      if (r < freezeY) {
        row.setAttribute("data-frozen", "");
        row.style.setProperty("--sheet-top", columnHeaderHeight + top[r] + "px");
      }
      const header = doc.createElement("th");
      header.scope = "row";
      header.textContent = String(r + 1);
      row.appendChild(header);
      for (const { c, letter } of columns) {
        const ref = letter + (r + 1);
        const merge = merges.get(ref);
        if (merge === null) continue;
        const cell = formats.get(ref)?.a;
        const raw = values.get(ref);
        const style = format(cell, raw, merge ? formats.get(merge.end)?.a : undefined);
        let template = templates.get(style);
        if (!template) {
          template = doc.createElement("td");
          Object.assign(template.style, style);
          templates.set(style, template);
        }
        const td = template.cloneNode(false) as HTMLTableCellElement;
        if (merge) {
          td.rowSpan = merge.rowSpan;
          td.colSpan = merge.colSpan;
        }
        if (c + (merge?.colSpan ?? 1) <= freezeX) {
          td.dataset.col = String(c);
          td.style.setProperty("--sheet-left", rowHeaderWidth + left[c] + "px");
        }
        if (raw) {
          const id = cell && xfs[num(cell.s)]?.a?.numFmtId;
          const code = id ? (custom.get(id) ?? builtins[Number(id)]) : undefined;
          td.textContent = formatCell(raw, cell?.t, code) ?? "";
        }
        row.appendChild(td);
      }
      rows.appendChild(row);
    });
    return rows;
  }
  return (
    <SheetSurface
      theme={styles}
      widths={widths}
      heights={heights}
      drawings={drawings}
      freezeX={freezeX}
      freezeY={freezeY}
      initialPane={{
        left: freezeX ? rowHeaderWidth + left[Math.min(cols, freezeX)] : 0,
        top: freezeY ? columnHeaderHeight + top[Math.min(rows, freezeY)] : 0,
      }}
    >
      <table data-grid-lines={grid} style={{ width: left[cols] + rowHeaderWidth }}>
        <colgroup>
          <col style={{ width: rowHeaderWidth }} />
          {visible.map((i) => (
            <col key={i} style={{ width: widths[i] }} />
          ))}
        </colgroup>
        <thead>
          <tr style={{ height: columnHeaderHeight }}>
            <th />
            {visible.map((i) => (
              <th scope="col" key={i} data-col={i < freezeX ? i : undefined}>
                {colName(i)}
              </th>
            ))}
          </tr>
        </thead>
        <SheetRows build={buildRows} />
      </table>
    </SheetSurface>
  );
}

// The read-only body has no per-cell state or handlers. Attach a single
// fragment before SheetSurface measures the table. All rows remain present
// for text selection, find and accessibility, including offscreen values.
function SheetRows({ build }: { build: (doc: Document) => DocumentFragment }) {
  const body = useRef<HTMLTableSectionElement>(null);
  useLayoutEffect(() => {
    const node = body.current;
    if (node) node.replaceChildren(build(node.ownerDocument));
  }, [build]);
  return <tbody ref={body} />;
}
