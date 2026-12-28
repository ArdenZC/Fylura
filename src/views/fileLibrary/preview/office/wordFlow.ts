import type { OfficeNode as N } from "../../../../types/fileWorkspace";
import { child, num } from "./parts";

export const val = (n: N | undefined, k: string) => child(n, k)?.a?.val;
export const twip = (s?: string, fallback = 0) => num(s, fallback * 15, 0, 45000) / 15;

// A continuation belongs to the cell immediately above in the same grid
// columns. Keep malformed/orphaned continuations visible as normal cells.
type Cell = { node: N; colSpan: number; rowSpan: number };
export function tableRows(table: N) {
  let active = new Map<number, Cell>();
  return (table.c ?? [])
    .filter((n) => n.k === "tr")
    .map((row) => {
      const next = new Map<number, Cell>();
      const cells: Cell[] = [];
      let column = 0;
      for (const node of row.c ?? []) {
        if (node.k !== "tc") continue;
        const props = child(node, "tcPr");
        const span = Math.trunc(num(val(props, "gridSpan"), 1, 1, 128));
        const merge = child(props, "vMerge");
        const original = active.get(column);
        if (merge && (merge.a?.val ?? "continue") === "continue" && original?.colSpan === span) {
          original.rowSpan++;
          next.set(column, original);
        } else {
          const cell = { node, colSpan: span, rowSpan: 1 };
          cells.push(cell);
          if (merge?.a?.val === "restart") next.set(column, cell);
        }
        column += span;
      }
      active = next;
      const props = child(row, "trPr");
      const header = !!child(props, "tblHeader") && !["0", "off", "false"].includes(val(props, "tblHeader") ?? "");
      return { cells, header, height: twip(val(props, "trHeight")) };
    });
}

function ordinal(index: number, format?: string) {
  if (index < 1 || index > 3999) return String(index);
  if (format === "decimalZero") return String(index).padStart(2, "0");
  let text = "";
  if (format === "upperLetter" || format === "lowerLetter") {
    while (index > 0) {
      index--;
      text = String.fromCharCode(65 + (index % 26)) + text;
      index = Math.floor(index / 26);
    }
  } else if (format === "upperRoman" || format === "lowerRoman") {
    for (const [n, v] of [
      [1000, "M"],
      [900, "CM"],
      [500, "D"],
      [400, "CD"],
      [100, "C"],
      [90, "XC"],
      [50, "L"],
      [40, "XL"],
      [10, "X"],
      [9, "IX"],
      [5, "V"],
      [4, "IV"],
      [1, "I"],
    ] as const) {
      while (index >= n) {
        index -= n;
        text += v;
      }
    }
  } else return String(index);
  return format.startsWith("lower") ? text.toLowerCase() : text;
}

// A part links to the previous changes, never to a layout or a DOM tree.
// Keep at most 64 short list ids (nine levels each) per measured part.
export type ListChanges = { before?: ListChanges; counts: Map<string, number[]> };
export function listChanges(before: ListChanges | undefined, counts: Map<string, number[]>): ListChanges | undefined {
  if (!counts.size) return;
  const retained = new Map<string, number[]>();
  for (const [id, levels] of counts) {
    if (id.length <= 32) retained.set(id, levels);
    if (retained.size === 64) break;
  }
  return retained.size ? { before, counts: retained } : undefined;
}

// Resolve a list once in document order. Measuring or zooming the already
// constructed page must not increment the counters again.
export function wordNumbering(
  styles: N[], styleMap: Map<string | undefined, N>,
  before?: ListChanges, counters = new Map<string, number[]>()
) {
  const previous = new Map<string, number[]>();
  for (let part = before; part; part = part.before) {
    for (const [id, values] of part.counts) {
      if (!previous.has(id)) previous.set(id, values);
    }
  }
  const definitions = new Map(
    styles.filter((n) => n.k === "numberLevel").map((n) => [n.a?.id + ":" + n.a?.lvl, n.a])
  );
  return (props: N | undefined, id: string) => {
    let binding = child(props, "numPr");
    let list = val(binding, "numId");
    let level = val(binding, "ilvl");
    for (let i = 0; !list && i < 7; i++) {
      const style = styleMap.get(id);
      if (!style) break;
      binding = child(child(style, "pPr"), "numPr");
      list = val(binding, "numId");
      level ??= val(binding, "ilvl");
      id = val(style, "basedOn") ?? "";
    }
    if (!list || list === "0") return;
    const at = Math.trunc(num(level, 0, 0, 8));
    const def = (i: number) => definitions.get(list + ":" + i);
    const settings = def(at);
    const counter = counters.get(list) ?? previous.get(list)?.slice() ?? [];
    const start = (i: number) => Math.trunc(num(def(i)?.start, 1, 0, 1_000_000));
    counter.length = at + 1;
    counter[at] = counter[at] === undefined ? start(at) : counter[at] + 1;
    counters.set(list, counter);
    if (settings?.type === "none") return;
    const text =
      !settings || settings.type === "bullet"
        ? settings?.val === "o"
          ? "◦"
          : "•"
        : (settings.val ?? "%" + (at + 1) + ".").replace(/%([1-9])/g, (_, n: string) => {
            const i = Number(n) - 1;
            return ordinal(counter[i] ?? start(i), def(i)?.type);
          });
    const ind = child(props, "ind")?.a;
    const hanging = twip(ind?.hanging ?? settings?.hanging, 24);
    return { text, hanging, left: twip(ind?.left ?? settings?.left, Math.max(hanging, (at + 1) * 24)) };
  };
}
