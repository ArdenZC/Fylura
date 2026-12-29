import { Diagram } from "./Diagram";
import { Connector, gradient, shapePath } from "./DrawingGeometry";
import { OfficeChart } from "./OfficeChart";
import { useLayoutEffect, useRef, type ReactNode, type CSSProperties } from "react";
import { fitSlideText } from "./fitSlideText";
import type { OfficeNode as N } from "../../../../types/fileWorkspace";
import { child, first, num, Picture, Paper, hasPicture } from "./parts";
import { officeColors, enabled } from "./officeColors";
import { emu, slideText } from "./slideText";

const isShape = (n: N) => ["pic", "sp", "graphicFrame", "grpSp", "cxnSp"].includes(n.k);
const shapeProps = (n?: N) => child(n, "spPr") ?? child(n, "grpSpPr");
const transform = (n?: N) => child(shapeProps(n), "xfrm") ?? child(n, "xfrm");
const list = (n?: N) => child(child(n, "txBody"), "lstStyle");
const anchor = (n?: N) => child(child(n, "txBody"), "bodyPr")?.a;
function projectOffset(value: string | undefined, origin: number, scale: number) {
  return Math.max(-24000, Math.min(24000, (num(value, 0, -3e9, 3e9) - origin) * scale));
}
function clip(shape?: string) {
  switch (shape) {
    case "parallelogram":
      return "polygon(16% 0,100% 0,84% 100%,0 100%)";
    case "trapezoid":
      return "polygon(0 0,100% 0,84% 100%,16% 100%)";
    case "pentagon":
      return "polygon(0 0,74% 0,100% 50%,74% 100%,0 100%)";
    case "leftArrow":
      return "polygon(0 50%,35% 0,35% 25%,100% 25%,100% 75%,35% 75%,35% 100%)";
    case "upArrow":
      return "polygon(50% 0,100% 35%,75% 35%,75% 100%,25% 100%,25% 35%,0 35%)";
    case "downArrow":
      return "polygon(25% 0,75% 0,75% 65%,100% 65%,50% 100%,0 65%,25% 65%)";
    case "plus":
      return "polygon(0 37.5%,37.5% 37.5%,37.5% 0,62.5% 0,62.5% 37.5%,100% 37.5%,100% 62.5%,62.5% 62.5%,62.5% 100%,37.5% 100%,37.5% 62.5%,0 62.5%)";
    case "triangle":
      return "polygon(50% 0,100% 100%,0 100%)";
    case "rtTriangle":
      return "polygon(0 0,100% 100%,0 100%)";
    case "diamond":
      return "polygon(50% 0,100% 50%,50% 100%,0 50%)";
    case "hexagon":
      return "polygon(25% 0,75% 0,100% 50%,75% 100%,25% 100%,0 50%)";
    case "chevron":
      return "polygon(0 0,72% 0,100% 50%,72% 100%,0 100%,28% 50%)";
    case "rightArrow":
      return "polygon(0 25%,65% 25%,65% 0,100% 50%,65% 100%,65% 75%,0 75%)";
  }
}
const items = (n: N | undefined, k: string) => n?.c?.filter((e) => e.k === k) ?? [];
function SlideCanvas({ page, styles, style, children }: {
  page: N; styles: N[]; style: CSSProperties; children: ReactNode;
}) {
  const slide = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    if (slide.current) return fitSlideText(slide.current);
  }, [page, styles]);
  return <section ref={slide} className="zc-layout-slide" style={style}>{children}</section>;
}

export function Slide({ page, styles, fallback }: { page: N; styles: N[]; fallback: ReactNode }) {
  const size = styles.find((n) => n.k === "sldSz")?.a;
  const w = Math.max(80, emu(size?.cx, 960)),
    h = Math.max(80, emu(size?.cy, 540));
  const resolve = (ref?: N) =>
    ref?.a?.id ? styles.find((v) => v.k === ref.k && v.a?.id === ref.a?.id) : ref;
  const layout = resolve(child(page, "layout")),
    master = resolve(child(layout, "master"));
  const theme = [...(master?.c ?? []), ...items(layout, "mapColor"), ...items(page, "mapColor")];
  const { drawing: draw } = officeColors(theme);
  const paragraphs = slideText(draw);
  const solid = (n?: N) => draw(child(n, "solidFill"));
  const shapes = (page.c ?? [])
    .filter(isShape)
    .filter(
      (n) => n.k !== "graphicFrame" || !!child(n, "tbl") || !!child(n, "diagram") || !!child(n, "chart")
    );
  const art = (owner?: N) =>
    owner?.c?.filter((n) => isShape(n) && !child(n, "ph") && (n.k !== "pic" || hasPicture(n))) ??
    [];
  const fromMaster = child(page, "hideMaster") || child(layout, "hideMaster") ? [] : art(master);
  const fromLayout = art(layout);
  // A solid page background also replaces an inherited gradient or image.
  const background = child(page, "bg") ?? child(layout, "bg") ?? child(master, "bg");
  const bgProps = child(background, "bgPr") ?? background;
  const hasImage = hasPicture(bgProps);
  if (!shapes.length && !fromLayout.length && !fromMaster.length && !bgProps) return fallback;
  function table(n: N) {
    const grid = items(child(n, "tblGrid"), "gridCol").map((col) => Math.max(0, emu(col.a?.w)));
    const total = grid.reduce((x, y) => x + y, 0);
    return (
      <table>
        {total > 0 && (
          <colgroup>
            {grid.map((width, i) => (
              <col key={i} style={{ width: (width * 100) / total + "%" }} />
            ))}
          </colgroup>
        )}
        <tbody>
          {items(n, "tr").map((row, j) => (
            <tr key={j} style={{ height: emu(row.a?.h) || undefined }}>
              {items(row, "tc").map((cell, k) => {
                if (enabled(cell.a?.hMerge) || enabled(cell.a?.vMerge)) return null;
                const props = child(cell, "tcPr"),
                  a = props?.a;
                const inset = [a?.marT, a?.marR, a?.marB, a?.marL]
                  .map((v, i) => Math.max(0, emu(v, i % 2 ? 9.6 : 4.8)) + "px")
                  .join(" ");
                return (
                  <td
                    key={k}
                    colSpan={Math.trunc(num(cell.a?.gridSpan, 1, 1, 128))}
                    rowSpan={Math.trunc(num(cell.a?.rowSpan, 1, 1, 1000))}
                    style={{
                      backgroundColor: solid(props),
                      padding: inset,
                      verticalAlign: a?.anchor === "ctr" ? "middle" : a?.anchor === "b" ? "bottom" : "top",
                    }}
                  >
                    {paragraphs(child(cell, "txBody"))}
                  </td>
                );
              })}
            </tr>
          ))}
        </tbody>
      </table>
    );
  }
  // Placeholder indices and types can be shared by hundreds of shapes.
  // Preserve first-match semantics, including a missing index meaning zero.
  const layouts = new Map<string, N>(), masters = new Map<string, N>();
  for (const node of items(layout, "sp")) {
    const ph = child(node, "ph");
    const index = ph?.a?.idx ?? "0";
    if (ph && !layouts.has(index)) layouts.set(index, node);
  }
  for (const node of items(master, "sp")) {
    const role = child(node, "ph")?.a?.type;
    if (role && !masters.has(role)) masters.set(role, node);
  }
  function shape(n: N, i: number, group?: { x: number; y: number; sx: number; sy: number }): ReactNode {
    const props = shapeProps(n),
      placeholder = child(n, "ph"),
      ph = placeholder && (placeholder.a ?? {});
    const match = ph && layouts.get(ph.idx ?? "0");
    const role = ph?.type ?? child(match, "ph")?.a?.type ?? "obj";
    const title = ["title", "ctrTitle"].includes(role);
    const baseType = title
      ? "title"
      : ["obj", "subTitle", "body", "pic", "tbl"].includes(role)
        ? "body"
        : role;
    const base = ph && masters.get(baseType);
    const local = transform(n), inherited = transform(match), root = transform(base);
    const attr = (key: string) => ph
      ? { ...child(root, key)?.a, ...child(inherited, key)?.a, ...child(local, key)?.a }
      : child(local, key)?.a ?? {};
    const off = attr("off"),
      ext = attr("ext");
    const tr = local ?? inherited ?? root;
    // Layout tools may write a zero on the unchanged placeholder axis.
    const extent = (axis: "cx" | "cy", fallback: number) => {
      if (group && ext[axis] !== undefined) {
        const scale = axis === "cx" ? group.sx : group.sy;
        return Math.max(1, Math.min(12000, num(ext[axis], 0, 0, 3e9) * scale));
      }
      if (!ph) return Math.max(1, emu(ext[axis], fallback));
      for (const t of [local, inherited, root]) {
        const v = emu(child(t, "ext")?.a?.[axis]);
        if (v > 0) return v;
      }
      return fallback;
    };
    const width = extent("cx", w * 0.88),
      height = extent("cy", title ? h * 0.16 : h * 0.68);
    const angle = num(tr?.a?.rot, 0, -21600000, 21600000) / 60000;
    const flipX = enabled(tr?.a?.flipH),
      flipY = enabled(tr?.a?.flipV);
    const style: CSSProperties = {
      left: group ? projectOffset(off.x, group.x, group.sx) : emu(off.x, w * 0.06),
      top: group ? projectOffset(off.y, group.y, group.sy) : emu(off.y, h * (title ? 0.05 : 0.24)),
      width,
      height,
      transform:
        angle || flipX || flipY
          ? "rotate(" + angle + "deg) scale(" + (flipX ? -1 : 1) + "," + (flipY ? -1 : 1) + ")"
          : undefined,
    };
    if (n.k === "grpSp") {
      const origin = child(tr, "chOff")?.a,
        extent = child(tr, "chExt")?.a;
      // Child space can use legacy integer units (a whole group may be
      // smaller than one EMU-converted CSS pixel). Project before rounding.
      // Line widths and text insets are physical lengths, independent of it.
      const cx = num(extent?.cx, 0, 0, 3e9),
        cy = num(extent?.cy, 0, 0, 3e9);
      const space = {
        x: num(origin?.x, 0, -3e9, 3e9),
        y: num(origin?.y, 0, -3e9, 3e9),
        sx: cx ? width / cx : 1 / 9525,
        sy: cy ? height / cy : 1 / 9525,
      };
      return (
        <div key={i} className="zc-slide-item" style={style}>
          {n.c?.filter(isShape).map((c, j) => shape(c, j, space))}
        </div>
      );
    }
    if (n.k === "graphicFrame") {
      const diagram = child(n, "diagram"),
        chart = child(n, "chart");
      if (diagram || chart)
        return (
          <div className="zc-slide-item" key={i} style={style}>
            {diagram ? (
              <Diagram node={diagram} draw={draw} width={width} height={height} shape={(n, i) => shape(n, i)} />
            ) : (
              <OfficeChart node={chart!} theme={theme} width={width} height={height} />
            )}
          </div>
        );
      const grid = child(n, "tbl");
      return grid ? (
        <div key={i} className="zc-slide-item" style={style}>
          {table(grid)}
        </div>
      ) : null;
    }
    const refs = child(n, "style"),
      line = child(props, "ln"),
      preset = child(props, "prstGeom")?.a?.prst;
    const ref = (role: string) => {
      const r = child(refs, role);
      return r?.a?.idx === "0" ? undefined : draw(r);
    };
    const border = child(line, "noFill") ? undefined : (solid(line) ?? ref("lnRef"));
    if (n.k === "cxnSp" || preset === "line" || preset?.includes("Connector")) {
      return child(line, "noFill") ? null : (
        <Connector
          key={i}
          style={style}
          width={width}
          height={height}
          preset={preset}
          line={line}
          color={border ?? "#496582"}
        />
      );
    }
    style.borderRadius =
      preset === "ellipse" ? "50%" : preset === "roundRect" ? Math.min(width, height) / 6 : undefined;
    // Clipping a rectangular CSS border leaves only the parts of an open
    // outline that touch the bounding box. Stroke the validated curve itself.
    const body = child(n, "txBody");
    const hasText = first(body, "t");
    const outline = n.k === "sp" && border && child(props, "noFill") && !hasText;
    const geometry = shapePath(props, width, height, outline ? "stroke" : "clip");
    if (outline && geometry) {
      const dash = child(line, "prstDash")?.a?.val;
      return (
        <svg key={i} className="zc-slide-item" style={{ ...style, overflow: "visible" }} aria-hidden="true">
          <path
            d={geometry}
            fill="none"
            stroke={border}
            strokeWidth={Math.max(0.5, emu(line?.a?.w, 1))}
            strokeLinejoin="round"
            strokeDasharray={dash && dash !== "solid" ? (dash.toLowerCase().includes("dot") ? "2 4" : "7 5") : undefined}
          />
        </svg>
      );
    }
    style.clipPath = geometry ?? clip(preset);
    if (border) style.border = Math.max(1, emu(line?.a?.w, 1)) + "px solid " + border;
    if (n.k === "pic")
      return (
        <div className="zc-slide-item" key={i} style={{ ...style, overflow: "hidden" }}>
          <Picture node={n} />
        </div>
      );
    if (!enabled(n.a?.useBgFill)) {
      style.backgroundImage = gradient(props, draw);
      if (!child(props, "noFill") && !style.backgroundImage && !child(props, "blip"))
        style.backgroundColor = solid(props) ?? ref("fillRef");
    }
    style.color = ref("fontRef");
    const bitmap = hasPicture(props);
    if (!hasText) {
      return (
        <div key={i} className="zc-slide-item" style={style}>
          {bitmap && (
            <div className="zc-slide-bitmap">
              <Picture node={props!} />
            </div>
          )}
        </div>
      );
    }
    const a = { ...anchor(base), ...anchor(match), ...anchor(n) };
    style.padding = [a.tIns, a.rIns, a.bIns, a.lIns]
      .map((v, j) => Math.max(0, emu(v, j % 2 ? 9.6 : 4.8)) + "px")
      .join(" ");
    // Compact line spacing on bottom-aligned titles still needs room
    // for descenders above the adjacent subtitle.
    if (title && a.anchor === "b") style.paddingBottom = Math.max(emu(a.bIns, 4.8), Math.min(14, height * 0.14));
    style.fontSize = title ? 46 : 24;
    style.justifyContent = a.anchor === "ctr" ? "center" : a.anchor === "b" ? "end" : "start";
    const columns = Math.trunc(num(a.numCol, 1, 1, 12));
    const vertical =
      a.vert === "eaVert" || a.vert === "vert" || a.vert === "vert270" || a.vert === "mongolianVert";
    if (vertical) {
      style.writingMode = a.vert === "mongolianVert" ? "vertical-lr" : "vertical-rl";
      style.textOrientation = a.vert === "eaVert" ? "upright" : "mixed";
    }
    const rotation = num(a.rot, 0, -21600000, 21600000) / 60000 + (a.vert === "vert270" ? 180 : 0);
    const auto = title || [n, match, base].some(shape =>
      child(child(child(shape, "txBody"), "bodyPr"), "normAutofit")
    );
    const defaults = ph ? child(master, title ? "titleStyle" : "bodyStyle") : undefined;
    return (
      <div
        key={i}
        className="zc-slide-item zc-slide-text"
        data-slide-fit={vertical || rotation || columns > 1 ? undefined : auto ? "auto" : "label"}
        style={style}
      >
        {bitmap && (
          <div className="zc-slide-bitmap">
            <Picture node={props!} />
          </div>
        )}
        {columns > 1 || rotation ? (
          <div
            style={{
              columnCount: columns,
              columnGap: emu(a.spcCol, 16),
              maxHeight: "100%",
              transform: rotation ? "rotate(" + rotation + "deg)" : undefined,
            }}
          >
            {paragraphs(body, [defaults, list(base), list(match)])}
          </div>
        ) : (
          paragraphs(body, [defaults, list(base), list(match)])
        )}
      </div>
    );
  }
  const fg = draw({ k: "solidFill", c: [{ k: "schemeClr", a: { val: "tx1" } }] });
  return (
    <Paper width={w} height={h}>
      <SlideCanvas
        page={page}
        styles={styles}
        style={{
          width: w,
          height: h,
          color: fg,
          backgroundColor: solid(bgProps) ?? draw(bgProps),
          backgroundImage: gradient(bgProps, draw),
        }}
      >
        {hasImage && (
          <div className="zc-slide-bitmap">
            <Picture node={bgProps!} />
          </div>
        )}
        {fromMaster.map((n, i) => shape(n, i))}
        {fromLayout.map((n, i) => shape(n, i))}
        {shapes.map((n, i) => shape(n, i))}
      </SlideCanvas>
    </Paper>
  );
}
