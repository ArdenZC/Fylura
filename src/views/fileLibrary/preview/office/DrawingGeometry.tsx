import { useId, type CSSProperties } from "react";
import type { OfficeNode as N } from "../../../../types/fileWorkspace";
import { child, num } from "./parts";
import { emu } from "./slideText";

export { gradient } from "./officeColors";

// Use only literal numeric DrawingML coordinates. Never inject an arbitrary
// path or formula into the page. A non-numeric geometry uses the shape fallback.
const commands = new Map([
  ["moveTo", "M"],
  ["lnTo", "L"],
  ["cubicBezTo", "C"],
  ["quadBezTo", "Q"],
  ["close", "Z"],
]);
const pointCount = new Map([
  ["M", 1],
  ["L", 1],
  ["Q", 2],
  ["C", 3],
  ["Z", 0],
]);

// The compact form carries the same commands and points as the old tree.
// Consume every operand and reconstruct CSS from checked numbers only.
function pathTokens(path: N, remaining: number): string[] | undefined {
  if (path.t !== undefined) {
    if (path.c !== undefined || path.t.length > 32768 || !path.t.startsWith("M ")) return;
    const tokens = path.t.split(" ", remaining + 1);
    return tokens.length <= remaining ? tokens : undefined;
  }
  if (!path.c?.length || path.c.length > remaining || path.c[0].k !== "moveTo") return;
  const tokens: string[] = [];
  for (const segment of path.c) {
    const op = commands.get(segment.k);
    const points = segment.c ?? [];
    if (!op || points.length !== pointCount.get(op) || tokens.length + 1 + points.length * 2 > remaining)
      return;
    tokens.push(op);
    for (const point of points) {
      if (point.k !== "pt" || point.c?.length || !point.a?.x || !point.a.y) return;
      tokens.push(point.a.x, point.a.y);
    }
  }
  return tokens;
}

export function shapePath(
  props: N | undefined,
  width: number,
  height: number,
  output: "clip" | "stroke" = "clip"
) {
  const paths = child(props, "custGeom")?.c?.filter((n) => n.k === "path");
  if (!paths?.length || paths.length > 24 || ![width, height].every((v) => Number.isFinite(v) && v > 0 && v <= 1e9))
    return;
  const tokens: string[] = [];
  for (const path of paths) {
    for (const dimension of [path.a?.w, path.a?.h]) {
      if (dimension !== undefined && (!/^\d+$/.test(dimension) || !Number.isFinite(+dimension) || +dimension < 1))
        return;
    }
    const w = num(path.a?.w, width * 9525, 1),
      h = num(path.a?.h, height * 9525, 1);
    const source = pathTokens(path, 3000 - tokens.length);
    if (!source) return;
    const literal = path.t === undefined ? /^-?\d+(?:\.\d+)?$/ : /^(?:0|-?[1-9]\d{0,10})$/;
    let cursor = 0;
    while (cursor < source.length) {
      const cmd = source[cursor++];
      const count = pointCount.get(cmd);
      if (count === undefined || cursor + 2 * count > source.length) return;
      tokens.push(cmd);
      for (let i = 0; i < count; i++) {
        const sx = source[cursor++],
          sy = source[cursor++];
        if (!literal.test(sx) || !literal.test(sy) || Math.abs(+sx) > 1e10 || Math.abs(+sy) > 1e10)
          return;
        const x = Number(sx) / w,
          y = Number(sy) / h;
        if (!Number.isFinite(x) || !Number.isFinite(y) || Math.abs(x) > 10 || Math.abs(y) > 10) return;
        tokens.push((x * width).toFixed(2), (y * height).toFixed(2));
      }
    }
  }
  const data = tokens.join(" ");
  return output === "stroke" ? data : 'path("' + data + '")';
}

export function Connector({
  style,
  width,
  height,
  preset,
  line,
  color,
}: {
  style: CSSProperties;
  width: number;
  height: number;
  preset?: string;
  line?: N;
  color: string;
}) {
  const id = useId().replace(/[^a-zA-Z0-9_-]/g, "");
  const head = child(line, "headEnd")?.a?.type,
    tail = child(line, "tailEnd")?.a?.type;
  const dash = child(line, "prstDash")?.a?.val;
  const sw = Math.max(1, emu(line?.a?.w, 1.6));
  const x = width <= 1 ? 0 : width,
    y = height <= 1 ? 0 : height;
  const d = preset?.startsWith("bentConnector")
    ? preset === "bentConnector2"
      ? "M0 0 H" + x + " V" + y
      : "M0 0 H" + x / 2 + " V" + y + " H" + x
    : preset?.startsWith("curvedConnector")
      ? "M0 0 C" + x / 2 + " 0 " + x / 2 + " " + y + " " + x + " " + y
      : "M0 0 L" + x + " " + y;
  return (
    <svg className="zc-slide-item zc-slide-connector" style={{ ...style, overflow: "visible" }} aria-hidden="true">
      <defs>
        <marker id={id} markerWidth="6" markerHeight="6" refX="5" refY="3" orient="auto-start-reverse">
          <path d="M0 0 L6 3 L0 6 Z" fill={color} />
        </marker>
      </defs>
      <path
        d={d}
        stroke={color}
        strokeWidth={sw}
        strokeLinejoin="round"
        fill="none"
        strokeDasharray={
          dash && dash !== "solid" ? (dash.toLowerCase().includes("dot") ? "2 4" : "7 5") : undefined
        }
        markerStart={head && head !== "none" ? "url(#" + id + ")" : undefined}
        markerEnd={tail && tail !== "none" ? "url(#" + id + ")" : undefined}
      />
    </svg>
  );
}
