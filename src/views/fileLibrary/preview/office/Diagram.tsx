import { useContext, type ReactNode } from "react";
import type { OfficeNode as N } from "../../../../types/fileWorkspace";
import { GraphicText } from "./graphicText";
import { members, textOf } from "./chartModel";
import { child, num, ink } from "./parts";
import { renderSmartLayout } from "./SmartLayout";
import { emu, type DrawingColor } from "./slideText";

// SmartArt caches can store a separate text rectangle (txXfrm). The
// older projection flattened off/ext into direct children of the shape.
function savedShape(n: N, index: number, shape: (n: N, i: number) => ReactNode, draw?: DrawingColor) {
  const props = child(n, "spPr");
  const preset = child(props, "prstGeom")?.a?.prst;
  const transform = child(props, "xfrm");
  const off = child(transform, "off")?.a;
  const ext = child(transform, "ext")?.a;
  const body = child(n, "txBody");
  if (!body && (preset === "leftBrace" || preset === "rightBrace") && off && ext) {
    const line = child(props, "ln");
    if (child(line, "noFill")) return null;
    const color = draw?.(child(line, "solidFill")) ?? draw?.(child(child(n, "style"), "lnRef"));
    return (
      <div
        key={index}
        className="zc-slide-item"
        aria-hidden="true"
        style={{ left: emu(off.x), top: emu(off.y), width: emu(ext.cx), height: emu(ext.cy) }}
      >
        <svg width="100%" height="100%" viewBox="0 0 100 100" preserveAspectRatio="none">
          <path
            d="M100 0 Q50 0 50 10 V40 Q50 50 0 50 Q50 50 50 60 V90 Q50 100 100 100"
            transform={preset === "rightBrace" ? "translate(100 0) scale(-1 1)" : undefined}
            fill="none"
            stroke={color ?? "currentColor"}
            strokeWidth={Math.max(1, emu(line?.a?.w, 1))}
            vectorEffect="non-scaling-stroke"
          />
        </svg>
      </div>
    );
  }
  const textTransform = child(n, "txXfrm");
  const textOff = child(textTransform ?? n, "off"),
    textExt = child(textTransform ?? n, "ext");
  // Container captions can occupy only a small header band. Centering
  // them in the whole container puts the label behind its child shapes.
  if (
    body &&
    textOff?.a?.x !== undefined &&
    textOff.a.y !== undefined &&
    textExt &&
    emu(textExt.a?.cx) > 0 &&
    emu(textExt.a?.cy) > 0 &&
    (textTransform || !transform?.a?.rot) &&
    !transform?.a?.flipH &&
    !transform?.a?.flipV
  ) {
    const font = child(child(n, "style"), "fontRef");
    // Cached positions are in diagram coordinates. The angle is relative
    // to the shape, often exactly counter-rotated for an upright label.
    const angle = (node?: N) => num(node?.a?.rot, 0, -21600000, 21600000);
    const rotation = (angle(transform) + angle(textTransform)) % 21600000;
    const captionTransform: N = { k: "xfrm", c: [textOff, textExt] };
    if (rotation) captionTransform.a = { rot: String(rotation) };
    const caption: N = {
      k: "sp",
      c: [
        { k: "spPr", c: [captionTransform, { k: "noFill" }] },
        { k: "style", c: font ? [font] : [] },
        body,
      ],
    };
    return (
      <div key={index} style={{ display: "contents" }}>
        {shape({ ...n, c: n.c?.filter((v) => v.k !== "txBody") }, index)}
        {shape(caption, -index - 1)}
      </div>
    );
  }
  return shape(n, index);
}

// A logical diagram is explicitly marked as a structure view. Use only
// supplied edges, without inferring parents from XML or presentation order.
export function Diagram({
  node,
  width,
  height,
  shape,
  draw,
}: {
  node: N;
  width: number;
  height: number;
  draw?: DrawingColor;
  shape: (n: N, index: number) => ReactNode;
}) {
  const t = useContext(GraphicText);
  const items = members(node, "item").slice(0, 64);
  const backgroundColor = ink(node.a?.fill) ?? draw?.(child(node, "solidFill"));
  const shapes = node.c?.filter((n) => n.k === "sp" || n.k === "cxnSp");
  if (shapes?.length)
    return (
      <div className="zc-office-diagram" data-diagram="saved" style={{ backgroundColor }}>
        {shapes.map((n, i) => savedShape(n, i, shape, draw))}
      </div>
    );
  if (!items.length) return <div className="zc-office-unavailable">{t("previewDiagramUnavailable")}</div>;
  const order = (i: number) => num(items[i].a?.idx, i);
  const children = items.map(() => [] as number[]);
  const roots: number[] = [];
  items.forEach((n, i) => {
    const parent = Number(n.a?.parent);
    if (!Number.isInteger(parent) || !items[parent] || i === parent) roots.push(i);
    else children[parent].push(i);
  });
  const seen = new Set<number>(),
    levels: number[][] = [],
    links: [number, number][] = [];
  const points = items.map(() => ({ x: 0, y: 0 }));
  let units = 0;
  function walk(i: number, depth: number) {
    seen.add(i);
    (levels[depth] ??= []).push(i);
    const start = units;
    for (const j of children[i].sort((a, b) => order(a) - order(b))) {
      if (seen.has(j)) continue;
      links.push([i, j]);
      walk(j, depth + 1);
    }
    if (units === start) units++;
    points[i] = { x: (start + units) / 2, y: depth };
  }
  roots.sort((a, b) => order(a) - order(b)).forEach((i) => walk(i, 0));
  for (let i = 0; i < items.length; i++) if (!seen.has(i)) walk(i, 0);
  const title = t("previewDiagramStructure");
  const layout = node.a?.type;
  if (layout && roots.length && links.length + roots.length === items.length) {
    const accent =
      draw?.({ k: "solidFill", c: [{ k: "schemeClr", a: { val: node.a?.color ?? "accent1" } }] }) ??
      "#4472C4";
    const fills = items.map((item) => {
      const val = item.a?.color;
      if (!val || !/^accent[1-6]$/.test(val)) return accent;
      return draw?.({ k: "solidFill", c: [{ k: "schemeClr", a: { val } }] }) ?? accent;
    });
    const fontPoints = Number(node.a?.sz);
    const arranged = renderSmartLayout({
      fontLimit:
        Number.isInteger(fontPoints) && fontPoints >= 300 && fontPoints <= 28000
          ? fontPoints / 75
          : undefined,
      layout,
      accent,
      fills,
      width,
      height,
      roots,
      children,
      items,
      title,
      reverse: node.a?.dir === "rev",
      arrowText: node.a?.labels,
      rootRotation: node.a?.rot === "-90" ? -90 : node.a?.rot === "90" ? 90 : 0,
      backgroundColor,
    });
    if (arranged) return arranged;
  }
  const grid = levels.length === 1;
  const columns = grid
    ? Math.min(items.length, Math.max(1, Math.ceil(Math.sqrt((width / height) * items.length * 0.45))))
    : units;
  const rows = grid ? Math.ceil(items.length / columns) : levels.length;
  const w = Math.max(width, columns * 130),
    h = Math.max(height - 26, rows * 76);
  const cell = w / columns,
    row = h / rows,
    bw = Math.min(cell * 0.87, 250),
    bh = Math.min(92, row * 0.6);
  if (grid)
    levels[0].forEach((id, j) => {
      points[id] = { x: (j % columns) + 0.5, y: Math.floor(j / columns) };
    });
  return (
    <div className="zc-office-diagram" data-diagram="structure" style={{ backgroundColor }}>
      <svg role="img" aria-label={title} viewBox={"0 0 " + w + " " + (h + 26)}>
        <title>{title}</title>
        <text x={w / 2} y={17} fontSize="14" fill="#576d83" textAnchor="middle">
          {title}
        </text>
        <g transform="translate(0 26)">
          {links.map(([a, b]) => {
            const p = points[a],
              q = points[b];
            const d =
              "M " +
              p.x * cell +
              " " +
              ((p.y + 0.5) * row + bh / 2) +
              " V " +
              row * (p.y + 1) +
              " H " +
              q.x * cell +
              " V " +
              ((q.y + 0.5) * row - bh / 2);
            return <path key={b} d={d} fill="none" stroke="#96afc7" strokeWidth="2" />;
          })}
          {items.map((item, i) => {
            const { x, y } = points[i];
            const text = textOf(item);
            const chars = Array.from(text);
            const size = Math.max(
              12,
              Math.min(23, (bw - 16) / Math.ceil(Math.max(1, chars.length) / 2), bh * 0.38)
            );
            const perLine = Math.max(1, Math.floor((bw - 12) / size));
            const lines =
              chars.length <= perLine
                ? [text]
                : [
                    chars.slice(0, perLine).join(""),
                    chars.slice(perLine, perLine * 2 - 1).join("") + (chars.length >= perLine * 2 ? "…" : ""),
                  ];
            return (
              <g key={i} transform={"translate(" + cell * x + " " + row * (y + 0.5) + ")"}>
                <title>{text}</title>
                <rect
                  x={-bw / 2}
                  y={-bh / 2}
                  width={bw}
                  height={bh}
                  rx="12"
                  fill={grid || y === 0 ? "#244e77" : y === 1 ? "#377a9c" : "#e1ecf6"}
                />
                <text
                  fontSize={size}
                  fontWeight="600"
                  textAnchor="middle"
                  fill={grid || y < 2 ? "white" : "#244567"}
                >
                  {lines.map((line, k) => (
                    <tspan key={k} x="0" y={size * (0.34 + (k - (lines.length - 1) / 2) * 1.17)}>
                      {line}
                    </tspan>
                  ))}
                </text>
              </g>
            );
          })}
        </g>
      </svg>
    </div>
  );
}
