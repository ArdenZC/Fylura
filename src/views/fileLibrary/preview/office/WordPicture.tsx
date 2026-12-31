import { createContext, useContext, type CSSProperties } from "react";
import type { OfficeNode as N } from "../../../../types/fileWorkspace";
import { all, child, num, Picture } from "./parts";
import { enabled } from "./officeColors";
import { wordDrawing } from "./wordDrawing";

export const WordFrame = createContext({
  width: 794,
  height: 1123,
  left: 90,
  right: 90,
  top: 90,
  bottom: 90,
  pageNumber: 1,
});

const emu = (s?: string) => num(s, 0, -1e9, 1e9) / 9525;
const clamp = (n: number, limit: number) => Math.max(0, Math.min(n, limit));

const clampSigned = (n: number, limit: number) => Math.max(-limit, Math.min(n, limit));

// Word stores the contour in a 21600 x 21600 coordinate space.
// Bound the number and range of CSS points, falling back to a box for malformed contours.
function contour(wrap: N, aspect: number, transform?: N) {
  const angle = num(transform?.a?.rot, 0, -21600000, 21600000) * Math.PI / 10800000;
  const sx = enabled(transform?.a?.flipH) ? -1 : 1;
  const sy = enabled(transform?.a?.flipV) ? -1 : 1;
  let left = 0, right = 0;
  const points = child(wrap, "wrapPolygon")?.c;
  if (!points || points.length < 3 || points.length > 256) return;
  const pairs: string[] = [];
  for (const [index, point] of points.entries()) {
    if (point.k !== (index ? "lineTo" : "start")) return;
    const x = num(point.a?.x, NaN, -21600, 43200);
    const y = num(point.a?.y, NaN, -21600, 43200);
    if (!Number.isFinite(x) || !Number.isFinite(y)) return;
    const dx = (x / 21600 - 0.5) * sx;
    const dy = (y / 21600 - 0.5) * sy;
    const u = 0.5 + dx * Math.cos(angle) - dy * Math.sin(angle) / aspect;
    const v = 0.5 + dx * Math.sin(angle) * aspect + dy * Math.cos(angle);
    if (Math.abs(u) > 3 || Math.abs(v) > 3) return;
    left = Math.max(left, -u);
    right = Math.max(right, u - 1);
    pairs.push((u * 100).toFixed(3) + "% " + (v * 100).toFixed(3) + "%");
  }
  return { path: "polygon(" + pairs.join(", ") + ") border-box", left, right };
}

// Positions are relative to the physical paper, even for header pictures.
// Keep text-relative axes at the run's static position instead of pinning
// them to the first line of every page.
function origin(
  axis: N | undefined,
  extent: number,
  paper: number,
  before: number,
  after: number,
  odd: boolean
) {
  const from = axis?.a?.relativeFrom;
  const offset = emu(child(axis, "posOffset")?.t);
  if (!from || ["paragraph", "line", "character"].includes(from))
    return { shift: clampSigned(offset, paper) };
  let start = before,
    end = paper - after;
  if (from === "page") {
    start = 0;
    end = paper;
  } else if (
    from === "leftMargin" ||
    from === "topMargin" ||
    from === (odd ? "insideMargin" : "outsideMargin")
  ) {
    start = 0;
    end = before;
  } else if (
    from === "rightMargin" ||
    from === "bottomMargin" ||
    from === (odd ? "outsideMargin" : "insideMargin")
  ) {
    start = paper - after;
    end = paper;
  }
  const align = child(axis, "align")?.t;
  const position =
    align === "center"
      ? (start + end - extent) / 2
      : align === "right" || align === "bottom" || align === (odd ? "outside" : "inside")
        ? end - extent
        : start + offset;
  return { position: clamp(position, paper - extent), shift: 0 };
}

export function WordPicture({ node }: { node: N }) {
  const frame = useContext(WordFrame);
  const { width, height, left, right, top, bottom, pageNumber } = frame;
  const content = width - left - right;
  const size = child(node, "extent")?.a;
  const w = num(size?.cx, 1905000, 1) / 9525,
    h = num(size?.cy, 1428750, 1) / 9525;
  const image = all(node, "blip")[0];
  const contentNode = image ? <Picture node={node} /> : wordDrawing(node, w, h);
  if (!contentNode) return null;
  const wrap = node.c?.find((item) => item.k.startsWith("wrap"));
  const horizontal = child(node, "positionH"),
    vertical = child(node, "positionV");
  const anchored = node.k === "anchor" && (horizontal || vertical || wrap);
  const overlay = anchored && (!wrap || wrap.k === "wrapNone");
  const scale = Math.min(1, (overlay ? width : content) / w, (overlay ? height : height - top - bottom) / h);
  const style: CSSProperties = {
    display: "inline-block",
    verticalAlign: "bottom",
    width: w * scale,
    maxWidth: "100%",
    aspectRatio: w + "/" + h,
    textIndent: 0,
  };
  if (anchored) {
    const odd = pageNumber % 2 !== 0;
    const x = origin(horizontal, w * scale, width, left, right, odd);
    const y = origin(vertical, h * scale, height, top, bottom, odd);
    if (overlay) {
      style.position = "absolute";
      style.left = x.position;
      style.top = y.position;
      style.transform = x.shift || y.shift ? "translate(" + x.shift + "px, " + y.shift + "px)" : undefined;
      style.zIndex = ["1", "true", "on"].includes(node.a?.behindDoc ?? "") ? -1 : 1;
      style.pointerEvents = "none";
    } else {
      // Keep the text on the requested side and reserve the distances.
      const space = content - w * scale;
      const offset = clamp(x.position ?? left + x.shift, width - w * scale) - left;
      const side = wrap?.a?.wrapText;
      const atRight = side === "left" || (side !== "right" && offset > space / 2);
      const distance = (v?: string) => clamp(emu(v), Math.min(width, height) / 4);
      style.float = atRight ? "right" : "left";
      style.marginTop = Math.max(
        -Math.min(top, h * scale),
        Math.min(y.shift + distance(node.a?.distT), height - top - bottom - h * scale)
      );
      style.marginBottom = distance(node.a?.distB);
      style.marginLeft = atRight ? Math.min(offset, distance(node.a?.distL)) : offset;
      style.marginRight = atRight ? space - offset : Math.min(space - offset, distance(node.a?.distR));
      // A manually edited contour can lie entirely inside an opaque bitmap.
      // Without a pixel mask, keep all of the bitmap clear of paragraph text.
      if (!image?.a?.token && (wrap?.k === "wrapTight" || wrap?.k === "wrapThrough")) {
        const transform = !image && !child(node, "grpSpPr") ? child(child(node, "spPr"), "xfrm") : undefined;
        const outline = contour(wrap, w / h, transform);
        if (outline) {
          // CSS clips a float's shape to the margin box. Leave space for
          // tips that protrude after applying the drawing's transformation.
          const gap = Math.max(2, distance(atRight ? node.a?.distL : node.a?.distR));
          style.shapeOutside = outline.path;
          style.shapeMargin = gap;
          if (atRight) style.marginLeft = Math.min(offset, gap + outline.left * w * scale);
          else style.marginRight = Math.min(space - offset, gap + outline.right * w * scale);
        }
      }
      if (wrap?.k === "wrapTopAndBottom") {
        style.clear = "both";
        style.marginLeft = offset;
        style.marginRight = space - offset;
      }
    }
  }
  return (
    <span className="zc-word-picture" style={style}>
      {contentNode}
    </span>
  );
}
