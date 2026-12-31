import type { OfficeNode as N } from "../../../../types/fileWorkspace";
import { shapePath } from "./DrawingGeometry";
import { enabled, officeColors } from "./officeColors";
import { child, num } from "./parts";

const { drawing } = officeColors([]);
const coordinate = (v?: string) => num(v, 0, -1e8, 1e8) / 9525;

// Word drawing wrappers are flattened by the projection. Use only direct
// shape properties and an adjacent style. Never infer a missing outline
// from the wrap polygon, which only describes the space left for text.
export function wordDrawing(node: N, width: number, height: number) {
  const parts = node.c ?? [];
  const groups = parts.filter((p) => p.k === "grpSpPr");
  const shapes = parts.filter((p) => p.k === "spPr");
  if (!shapes.length || shapes.length > 64 || groups.length > 1 || (!groups.length && shapes.length > 1))
    return;
  const group = child(groups[0], "xfrm");
  const origin = child(group, "chOff")?.a;
  const range = child(group, "chExt")?.a;
  const w = group ? coordinate(range?.cx) : width;
  const h = group ? coordinate(range?.cy) : height;
  if (w < 0.01 || h < 0.01) return;

  const artwork = parts.map((props, i) => {
    if (props.k !== "spPr") return null;
    const style = parts[i + 1]?.k === "style" ? parts[i + 1] : undefined;
    const transform = child(props, "xfrm");
    const pos = child(transform, "off")?.a;
    const ext = child(transform, "ext")?.a;
    const x = group ? coordinate(pos?.x) - coordinate(origin?.x) : 0;
    const y = group ? coordinate(pos?.y) - coordinate(origin?.y) : 0;
    const cx = group ? coordinate(ext?.cx) : w;
    const cy = group ? coordinate(ext?.cy) : h;
    if (cx <= 0 || cy <= 0 || cx > w * 10 || cy > h * 10) return null;
    const line = child(props, "ln");
    const paint = (owner: N | undefined, role: string) =>
      child(owner, "noFill") ? "none" : drawing(child(owner, "solidFill")) ?? drawing(child(style, role)) ?? "none";
    const fill = paint(props, "fillRef");
    const stroke = paint(line, "lnRef");
    if (fill === "none" && stroke === "none") return null;
    const kind = child(props, "prstGeom")?.a?.prst;
    const custom = shapePath(props, cx, cy, "stroke");
    const rotation = num(transform?.a?.rot, 0, -21600000, 21600000) / 60000;
    const sx = enabled(transform?.a?.flipH) ? -1 : 1;
    const sy = enabled(transform?.a?.flipV) ? -1 : 1;
    if (!custom && !["ellipse", "rect", "roundRect"].includes(kind ?? "")) return null;
    return (
      <g
        key={i}
        transform={`translate(${x + cx / 2} ${y + cy / 2}) rotate(${rotation}) scale(${sx} ${sy}) translate(${-cx / 2} ${-cy / 2})`}
        fill={fill}
        stroke={stroke}
        strokeWidth={num(line?.a?.w, 12700, 0, 952500) / 9525}
      >
        {custom ? (
          <path d={custom} />
        ) : kind === "ellipse" ? (
          <ellipse cx={cx / 2} cy={cy / 2} rx={cx / 2} ry={cy / 2} />
        ) : (
          <rect width={cx} height={cy} rx={kind === "roundRect" ? Math.min(cx, cy) / 6 : 0} />
        )}
      </g>
    );
  });
  if (!artwork.some(Boolean)) return;
  return (
    <svg
      aria-hidden="true"
      viewBox={`0 0 ${w} ${h}`}
      preserveAspectRatio="none"
      style={{ display: "block", width: "100%", height: "100%", overflow: "visible" }}
    >
      {artwork}
    </svg>
  );
}
