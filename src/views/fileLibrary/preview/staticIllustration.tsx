import type { ReactNode, SVGAttributes } from "react";
import type { PageElement } from "./pageStyles";

const limit = 32768;
function number(raw: string | undefined, min = -limit, max = limit) {
  if (!raw || raw.length > 24 || !/^[+-]?(?:\d+(?:\.\d*)?|\.\d+)$/.test(raw)) return;
  const value = Number(raw);
  return min <= value && value <= max ? value : undefined;
}

function numbers(raw: string, max: number) {
  if (raw.length > 8192) return;
  const parts = raw.trim().split(/[\s,]+/, max + 1);
  if (parts.length > max) return;
  const values: number[] = [];
  for (const part of parts) {
    const n = number(part);
    if (n === undefined) return;
    values.push(n);
  }
  return values;
}

// Rebuild paths from complete commands. Check relative offsets against their
// current point too, so a chain of small steps cannot escape the bounds.
const operands: Record<string, number> = { M: 2, L: 2, H: 1, V: 1, C: 6, S: 4, Q: 4, T: 2, A: 7 };
function pathData(raw: string | undefined) {
  if (!raw || raw.length > 8192 || !/^\s*[Mm]/.test(raw)) return;
  let x = 0, y = 0, startX = 0, startY = 0, drawn = false;
  const path: (string | number)[] = [];
  for (const segment of raw.trim().split(/(?=[a-z])/i)) {
    if (path.length >= 1024) return;
    const op = segment[0].toUpperCase();
    if (op === "Z") {
      if (segment.trim().length !== 1) return;
      x = startX;
      y = startY;
      path.push("Z");
      continue;
    }
    const size = operands[op];
    if (!size) return;
    const args = numbers(segment.slice(1).replace(/([+-])/g, " $1"), 512);
    if (!args || args.length % size || path.length + 1 + args.length > 1024) return;
    const relative = op !== segment[0];
    path.push(op);
    for (let i = 0; i < args.length; i += size) {
      if (op === "A") {
        if (args[i] < 0 || args[i + 1] < 0) return;
        if (![0, 1].includes(args[i + 3]) || ![0, 1].includes(args[i + 4])) return;
      }
      if (relative) {
        const first = op === "A" ? 5 : 0;
        for (let j = first; j < size; j++) {
          const vertical = op === "V" || (j - first) % 2 === 1;
          args[i + j] += vertical ? y : x;
          if (Math.abs(args[i + j]) > limit) return;
        }
      }
      if (op !== "V") x = args[i + (op === "H" ? 0 : size - 2)];
      if (op !== "H") y = args[i + size - 1];
      if (op === "M" && !i) {
        startX = x;
        startY = y;
      } else drawn = true;
    }
    path.push(...args);
  }
  return drawn ? path.join(" ") : undefined;
}

function color(raw: string | undefined) {
  if (!raw || raw.length > 12) return;
  if (/^#(?:[\da-f]{3,4}|[\da-f]{6}|[\da-f]{8})$/i.test(raw)) return raw;
  if (/^(none|currentColor|transparent|black|white|red|blue|green|gray)$/i.test(raw)) return raw;
}

function paint(a: PageElement["attrs"]) {
  const anchor = a["text-anchor"];
  return {
    fill: color(a.fill),
    stroke: color(a.stroke),
    strokeWidth: number(a["stroke-width"], 0, 128),
    opacity: number(a.opacity, 0, 1),
    fontSize: number(a["font-size"], 1, 256),
    fontWeight: a["font-weight"] === "bold" ? "bold" : number(a["font-weight"], 1, 1000),
    textAnchor: anchor === "start" || anchor === "middle" || anchor === "end" ? anchor : undefined
  } satisfies SVGAttributes<SVGElement>;
}

// Only the outer SVG can start a drawing. Never descend through links, defs,
// foreignObject or other unsupported elements, even for a supported child.
export function staticIllustration(node: PageElement, key: number): ReactNode {
  if (node.tag !== "svg") return null;
  const a = node.attrs;
  const width = number(a.width, 1) ?? 300, height = number(a.height, 1) ?? 150;
  const box = a.viewbox === undefined ? [0, 0, width, height] : numbers(a.viewbox, 4);
  if (!box || box.length !== 4 || box[2] < 1 || box[3] < 1) return null;
  let remaining = 512;
  function children(parent: PageElement, depth: number) {
    const result: ReactNode[] = [];
    const text = parent.tag === "text" || parent.tag === "tspan";
    for (const child of parent.children) {
      if (--remaining < 0 || depth > 12) break;
      if (typeof child === "string") {
        if (text && child) result.push(child.slice(0, 1024));
        continue;
      }
      if (text !== (child.tag === "tspan")) continue;
      const part = shape(child, result.length, depth);
      if (part) result.push(part);
    }
    return result.some(part => typeof part !== "string" || part.trim()) ? result : null;
  }
  function shape(node: PageElement, key: number, depth: number): ReactNode {
    const { tag, attrs: a } = node;
    const props = paint(a);
    const x = number(a.x), y = number(a.y), cx = number(a.cx), cy = number(a.cy);
    const rx = number(a.rx, 0), ry = number(a.ry, 0);
    if ((a.x !== undefined && x === undefined) || (a.y !== undefined && y === undefined)) return null;
    if ((a.cx !== undefined && cx === undefined) || (a.cy !== undefined && cy === undefined)) return null;
    switch (tag) {
      case "g":
      case "text":
      case "tspan": {
        const content = children(node, depth + 1);
        if (!content) return null;
        if (tag === "g") return <g key={key} {...props}>{content}</g>;
        if (tag === "text") return <text key={key} {...props} x={x} y={y}>{content}</text>;
        return <tspan key={key} {...props} x={x} y={y}>{content}</tspan>;
      }
      case "rect": {
        const w = number(a.width, 0), h = number(a.height, 0);
        return w && h ? <rect key={key} {...props} x={x} y={y} width={w} height={h} rx={rx} ry={ry} /> : null;
      }
      case "circle": {
        const r = number(a.r, 0);
        return r ? <circle key={key} {...props} cx={cx} cy={cy} r={r} /> : null;
      }
      case "ellipse":
        return rx && ry ? <ellipse key={key} {...props} cx={cx} cy={cy} rx={rx} ry={ry} /> : null;
      case "line": {
        const x1 = number(a.x1 ?? "0"), y1 = number(a.y1 ?? "0");
        const x2 = number(a.x2 ?? "0"), y2 = number(a.y2 ?? "0");
        if ([x1, y1, x2, y2].includes(undefined) || (x1 === x2 && y1 === y2)) return null;
        return <line key={key} {...props} x1={x1} x2={x2} y1={y1} y2={y2} />;
      }
      case "path": {
        const d = pathData(a.d);
        return d ? <path key={key} {...props} d={d} /> : null;
      }
      case "polygon":
      case "polyline": {
        const points = numbers(a.points ?? "", 512);
        if (!points || points.length % 2 || points.length < (tag === "polygon" ? 6 : 4)) return null;
        return tag === "polygon"
          ? <polygon key={key} {...props} points={points.join(" ")} />
          : <polyline key={key} {...props} points={points.join(" ")} />;
      }
      default:
        return null;
    }
  }
  const content = children(node, 0);
  if (!content) return null;
  const title = a["aria-label"]?.slice(0, 256).trim();
  return (
    <svg key={key} {...paint(a)} viewBox={box.join(" ")} width={Math.min(number(a.width, 1) ?? box[2], 2048)}
      style={{ maxWidth: "100%", height: "auto", maxHeight: 1536 }}>
      {title && <title>{title}</title>}
      {content}
    </svg>
  );
}
