import type { OfficeNode as N } from "../../../../types/fileWorkspace";
import { child, ink, num } from "./parts";

// Spreadsheet theme indices and DrawingML scheme names share the same slots.
const slots = [
  "lt1",
  "dk1",
  "lt2",
  "dk2",
  "accent1",
  "accent2",
  "accent3",
  "accent4",
  "accent5",
  "accent6",
  "hlink",
  "folHlink",
];
const defaults = [
  "FFFFFF",
  "000000",
  "E7E6E6",
  "44546A",
  "4472C4",
  "ED7D31",
  "A5A5A5",
  "FFC000",
  "5B9BD5",
  "70AD47",
  "0563C1",
  "954F72",
];
const aliases: Record<string, string> = { bg1: "lt1", bg2: "lt2", tx1: "dk1", tx2: "dk2" };
const indexed = (
  "000000 FFFFFF FF0000 00FF00 0000FF FFFF00 FF00FF 00FFFF ".repeat(2) +
  "800000 008000 000080 808000 800080 008080 C0C0C0 808080 9999FF 993366 FFFFCC CCFFFF 660066 FF8080 0066CC CCCCFF " +
  "000080 FF00FF FFFF00 00FFFF 800080 800000 008080 0000FF 00CCFF CCFFFF CCFFCC FFFF99 99CCFF FF99CC CC99FF FFCC99 " +
  "3366FF 33CCCC 99CC00 FFCC00 FF9900 FF6600 666699 969696 003366 339966 003300 333300 993300 993366 333399 333333"
).split(" ");

const clamp = (v: number) => Math.min(1, Math.max(0, v));
function adjust(hex: string, mod: number, off: number, opacity = 1) {
  if (mod === 1 && off === 0 && opacity === 1) return hex;
  const rgb = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
  const l = (Math.min(...rgb) + Math.max(...rgb)) / 2;
  const next = clamp(l * mod + off);
  const scale = l === 0 || l === 1 ? 0 : Math.min(next, 1 - next) / Math.min(l, 1 - l);
  return (
    "rgba(" + rgb.map((x) => Math.round(255 * clamp(next + (x - l) * scale))).join(", ") + ", " + opacity + ")"
  );
}

export function officeColors(nodes: N[]) {
  const palette = new Map(slots.map((slot, i) => [slot, "#" + defaults[i]]));
  for (const { k, a } of nodes) {
    if (k === "themeColor" && a && palette.has(a.type) && ink(a.val)) palette.set(a.type, ink(a.val)!);
  }
  const mapping = new Map(Object.entries(aliases));
  for (const { k, a } of nodes) {
    if (k === "mapColor" && a && palette.has(a.val)) mapping.set(a.type, a.val);
  }
  function sheet(n?: N) {
    const a = n?.a;
    if (!a) return;
    const base =
      ink(a.rgb) ?? (a.theme !== undefined ? palette.get(slots[Number(a.theme)]) : ink(indexed[Number(a.indexed)]));
    if (!base) return;
    const tint = num(a.tint, 0, -1, 1);
    return adjust(base, 1 - Math.abs(tint), Math.max(0, tint));
  }
  function drawing(fill?: N) {
    const node = child(fill, "srgbClr") ?? child(fill, "schemeClr");
    const val = node?.a?.val;
    if (!node || !val) return;
    const base = node.k === "srgbClr" ? ink(val) : palette.get(mapping.get(val) ?? val);
    if (!base) return;
    const prop = (name: string, fallback: number) => num(child(node, name)?.a?.val, fallback, 0, 100000) / 100000;
    const tint = prop("tint", 100000),
      shade = prop("shade", 100000);
    return adjust(base, prop("lumMod", 100000) * tint * shade, prop("lumOff", 0) + 1 - tint, prop("alpha", 100000));
  }
  return { sheet, drawing };
}

export const enabled = (v?: string) => v === "1" || v === "true" || v === "on";
export const fontName = (v?: string) => (v && /^[\p{L}\p{N} ._-]{1,62}$/u.test(v) ? '"' + v + '"' : undefined);

export function gradient(node: N | undefined, draw: (node?: N) => string | undefined) {
  const source = child(node, "gradFill");
  const stops = source?.c
    ?.filter((n) => n.k === "gs")
    .slice(0, 32)
    .map((n) => ({ color: draw(n), pos: num(n.a?.pos, 0, 0, 100000) / 1000 }))
    .filter((s) => s.color);
  if (!stops || stops.length < 2) return;
  const angle = num(child(source, "lin")?.a?.ang, 0, 0, 21600000) / 60000;
  return (
    "linear-gradient(" +
    (angle + 90) +
    "deg, " +
    stops
      .sort((a, b) => a.pos - b.pos)
      .map((s) => s.color + " " + s.pos + "%")
      .join(", ") +
    ")"
  );
}
