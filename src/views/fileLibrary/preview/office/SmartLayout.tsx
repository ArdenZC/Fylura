import type { CSSProperties, ReactNode } from "react";
import type { OfficeNode } from "../../../../types/fileWorkspace";
import { textOf } from "./chartModel";
import { Picture, hasPicture } from "./parts";
import { enabled } from "./officeColors";
import { shadeColor } from "./chartProjection";
import { smartTree } from "./smartTree";

type Layout = {
  layout: string;
  accent: string;
  fills: string[];
  width: number;
  height: number;
  items: OfficeNode[];
  roots: number[];
  children: number[][];
  title: string;
  reverse: boolean;
  arrowText?: string;
  rootRotation: -90 | 0 | 90;
  backgroundColor?: string;
  fontLimit?: number;
};

const arrow = "polygon(0 26%,60% 26%,60% 0,100% 50%,60% 100%,60% 74%,0 74%)";
const chevron = "polygon(0 0,76% 0,100% 50%,76% 100%,0 100%,24% 50%)";
const triangle = "polygon(50% 0,100% 100%,0 100%)";
const down = "polygon(23% 0,77% 0,77% 60%,100% 60%,50% 100%,0 60%,23% 60%)";

// Keep the caption independent of the arrow. Upright mode turns by the
// nearest quarter turn (ties at 45 degrees favor horizontal text). Gravity
// flips only upside-down labels. An unknown layout retains horizontal text.
function arrowCaption(angle: number, mode?: string) {
  const signed = ((angle + 540) % 360) - 180;
  if (mode === "none") return signed;
  if (mode === "grav" || mode === "upr") {
    if (mode === "upr" && Math.abs(signed) > 45 && Math.abs(signed) < 135)
      return signed - Math.sign(signed) * 90;
    return Math.abs(signed) > 90 ? signed - Math.sign(signed) * 180 : signed;
  }
  return 0;
}

// Approximate only known template families without a complete saved drawing.
// Branch sizes, sibling order, direction and images come from the document.
export function renderSmartLayout({
  layout,
  accent,
  fills,
  width,
  height,
  roots,
  children,
  items,
  title,
  reverse,
  arrowText,
  rootRotation,
  backgroundColor,
  fontLimit: templateLimit,
}: Layout) {
  if (width < 2 || height < 2) return null;
  const w = width,
    h = height;
  const labels: ReactNode[] = [],
    art: ReactNode[] = [];
  const pale = shadeColor(accent, 0.76),
    light = shadeColor(accent, 0.51);
  const ink = "#162133";
  function textInk(accent: string) {
    const rgb = accent.startsWith("#")
      ? [1, 3, 5].map((k) => parseInt(accent.slice(k, k + 2), 16))
      : (accent.match(/[\d.]+/g)?.map(Number) ?? []);
    const [red, green, blue] = rgb.map((v) =>
      v / 255 <= 0.04045 ? v / 3294.6 : Math.pow((v / 255 + 0.055) / 1.055, 2.4)
    );
    return 0.2126 * red + 0.7152 * green + 0.0722 * blue > 0.22 ? ink : "#fff";
  }
  const foreground = textInk(accent);
  function frame(x: number, y: number, bw: number, bh: number, style: CSSProperties, content?: ReactNode) {
    labels.push(
      <div
        key={labels.length}
        className="zc-smart-frame"
        style={{ left: reverse ? w - (x + bw) : x, top: y, width: bw, height: bh, ...style }}
      >
        {content}
      </div>
    );
  }
  function label(id: number, prefix = "") {
    const a = items[id].a;
    const size = Number(a?.sz);
    return {
      id,
      text: prefix + textOf(items[id]),
      // A DrawingML point is 1/72 inch, stored in hundredths.
      px: Number.isInteger(size) && size >= 300 && size <= 28000 ? size / 75 : undefined,
      fontWeight: a?.b === undefined ? undefined : enabled(a.b) ? 700 : 400,
      fontStyle: a?.i === undefined ? undefined : enabled(a.i) ? "italic" : "normal",
    } as const;
  }
  // Keep line breaks and indentation in the fit calculation. A fixed
  // number of percentage reductions leaves rows clipped on long lists.
  function fit(caption: string, bw: number, bh: number, limit: number) {
    const lines = caption
      .split("\n")
      .map((s) => Array.from(s).reduce((n, c) => n + (c.charCodeAt(0) > 255 ? 1 : 0.58), 0));
    const available = Math.max(1, bw * 0.83);
    let high = Math.min(limit, bh * 0.61, available / Math.max(1, Math.min(lines.reduce((max, length) => Math.max(max, length), 0), 7)));
    let low = 0;
    for (let step = 0; step < 12; step++) {
      const size = step === 0 ? high : (low + high) / 2;
      const rows = lines.reduce((n, len) => n + Math.max(1, Math.ceil((len * size) / available)), 0);
      if (rows * size * 1.19 <= bh - 2) {
        low = size;
        if (step === 0) break;
      } else high = size;
    }
    return Math.max(1, low);
  }
  function box(
    i: number,
    x: number,
    y: number,
    bw: number,
    bh: number,
    style: CSSProperties = {},
    fontLimit = 36,
    parts = [label(i)]
  ) {
    const caption = parts.map(({ text }) => text).join("\n");
    const requested = Math.max(...parts.map(({ px }) => px ?? fontLimit));
    const size = fit(caption, bw, bh, Math.min(fontLimit, requested));
    const align = items[i].a?.algn;
    frame(
      x - bw / 2,
      y - bh / 2,
      bw,
      bh,
      {
        background: fills[i],
        color: textInk(fills[i]),
        fontSize: Math.max(1, size),
        textAlign: caption.includes("\n") ? "start" : "center",
        ...style,
        ...(align === "l" || align === "r" || align === "ctr"
          ? {
              justifyContent: align === "l" ? "flex-start" : align === "r" ? "flex-end" : "center",
              textAlign: align === "l" ? "left" : align === "r" ? "right" : "center",
            }
          : {}),
      },
      <span data-smart-label={i} title={caption}>
        {parts.map(({ id, text, px, fontWeight, fontStyle }, index) => (
          <span
            key={id}
            style={{
              fontSize: px === undefined ? undefined : Math.max(1, Math.min(size, px)),
              fontWeight,
              fontStyle,
            }}
          >
            {index > 0 && "\n"}
            {text}
          </span>
        ))}
      </span>
    );
  }
  function line(d: string) {
    art.push(
      <path
        key={art.length}
        d={d}
        fill="none"
        stroke={accent}
        strokeWidth={Math.max(1, Math.min(w, h) * 0.0035)}
      />
    );
  }
  const depth = items.map(() => 0);
  const bullets = (desc: number[]) =>
    desc.map((i) => {
      const explicit = items[i].a?.char;
      const mark = explicit && Array.from(explicit).length === 1 ? explicit : "•";
      const none = items[i].c?.some(({ k }) => k === "buNone");
      return label(i, "  ".repeat(Math.max(0, depth[i] - 1)) + (none ? "" : mark + " "));
    });
  const groups = roots.map((i) => {
    const group: number[] = [];
    function collect(j: number) {
      group.push(j);
      children[j].forEach((child) => {
        depth[child] = depth[j] + 1;
        collect(child);
      });
    }
    collect(i);
    return group;
  });
  const all = groups.flat(),
    n = all.length;
  if (n !== items.length) return null;
  const side = Math.min(w, h);
  if (["organization", "horizontalTree", "hierarchy"].includes(layout)) {
    const horizontal = layout === "horizontalTree";
    const tree = smartTree(items, roots, children, horizontal, layout === "organization");
    const cw = w / (horizontal ? tree.depth : tree.span),
      ch = h / (horizontal ? tree.span : tree.depth);
    const bw = cw * 0.79,
      bh = Math.min(ch * 0.72, bw * 0.58);
    const at = tree.points.map(({ x, y }) =>
      horizontal ? { x: y * cw, y: x * ch } : { x: x * cw, y: y * ch }
    );
    for (const { from, to, side } of tree.edges) {
      const p = at[from],
        q = at[to];
      const stem =
        items[to].a?.type === "assistant" && Math.abs(q.x - p.x) > bw * 0.55
          ? p.x
          : p.x + (q.x < p.x ? 1 : -1) * bw * 0.37;
      const branchY = q.y - ch / 2;
      line(
        horizontal
          ? "M" + p.x + " " + p.y + "H" + (q.x - cw / 2) + "V" + q.y + "H" + q.x
          : side
            ? "M" + stem + " " + p.y + "V" + q.y + "H" + q.x
            : "M" + p.x + " " + p.y + "V" + branchY + "H" + q.x + "V" + q.y
      );
    }
    at.forEach((p, i) => {
      if (horizontal && rootRotation && depth[i] === 0) {
        // Turn around the same midpoint used by the elbow connectors.
        // The unrotated text width follows the span of this branch only.
        box(i, p.x, p.y, ch * tree.spans[i] * 0.88, Math.min(cw * 0.76, ch * 0.76), {
          transform: "rotate(" + rootRotation + "deg)",
        });
      } else {
        box(i, p.x, p.y, bw, bh, { borderRadius: layout === "hierarchy" ? bh * 0.08 : 0 });
      }
    });
  } else if (["cycle", "multi", "arrows", "radial"].includes(layout)) {
    const center = layout === "radial";
    const ring = all.slice(center ? 1 : 0);
    if (!ring.length) return null;
    const arrows = layout === "arrows",
      multi = layout === "multi";
    const step = (2 * Math.PI) / ring.length;
    // The arrowhead points inward. Bound the outside corners of its shaft
    // as well as the chord between adjacent arrows, including a pair.
    const chord = 0.74 * Math.sin(Math.PI / Math.max(2, ring.length));
    const arrowSize = side * Math.min(0.375, (0.94 * chord) / (1 + chord));
    const radius = arrows ? side * 0.478 - arrowSize / 2 : side * (center ? 0.335 : 0.36);
    const d = arrows ? arrowSize : Math.min(side * 0.25, radius * step * 0.71);
    const start = arrows && ring.length === 2 ? -90 : 0;
    const nodes = ring.map((_, i) => {
      const degrees = start + (360 * i) / ring.length;
      const angle = (degrees * Math.PI) / 180;
      return {
        x: w / 2 + radius * Math.sin(angle),
        y: h / 2 - radius * Math.cos(angle),
        degrees: reverse ? -degrees : degrees,
      };
    });
    if (center) {
      const diam = radius * 1.59;
      box(all[0], w / 2, h / 2, diam, diam, {
        background: light,
        color: ink,
        borderRadius: "50%",
        padding: "0 5%",
      });
    }
    ring.forEach((i, j) => {
      const { x, y, degrees } = nodes[j];
      if (!arrows && !center && nodes.length > 1) {
        const q = nodes[(j + 1) % nodes.length];
        const angle = Math.atan2(q.y - y, q.x - x);
        const len = Math.max(1, Math.hypot(x - q.x, y - q.y) - d * (multi ? 1.42 : 1.15));
        const t = Math.min(len * 0.33, d * 0.33);
        frame((x + q.x - len) / 2, (y + q.y - t) / 2, len, t, {
          background: light,
          clipPath: multi
            ? "polygon(0 50%,22% 0,22% 25%,78% 25%,78% 0,100% 50%,78% 100%,78% 75%,22% 75%,22% 100%)"
            : arrow,
          transform: "rotate(" + (reverse ? Math.PI - angle : angle) + "rad)",
        });
      }
      if (arrows) {
        const caption = arrowCaption(degrees, arrowText);
        frame(x - d / 2, y - d / 2, d, d, {
          clipPath: down,
          background: accent,
          transform: "rotate(" + degrees + "deg)",
        });
        box(i, x, y, d * 0.51, d * 0.44, {
          background: "transparent",
          transform: caption ? "rotate(" + caption + "deg)" : undefined,
        });
      } else {
        box(
          i,
          x,
          y,
          multi ? d * 1.28 : d,
          multi ? d * 0.7 : d,
          {
            background: center ? light : accent,
            color: center ? ink : foreground,
            border: "1px solid white",
            borderRadius: multi ? d * 0.08 : "50%",
          },
          d * 0.4
        );
      }
    });
  } else if (layout === "curvedChain") {
    // A one-dimensional connector runs from the right midpoint to the
    // upper-left point of the next ellipse. Mirror only the geometry.
    const diameter = Math.min(h, w / (3 * groups.length - 2));
    const step = (w - diameter) / Math.max(1, groups.length - 1);
    groups.forEach(([parent, ...desc], j) => {
      const x = groups.length === 1 ? w / 2 : diameter / 2 + step * j;
      const y = h / 2;
      if (j + 1 < groups.length) {
        const start = x + diameter / 2;
        const end = x + step - (diameter * Math.SQRT1_2) / 2;
        const top = y - (diameter * Math.SQRT1_2) / 2;
        const mid = (start + end) / 2;
        line(`M${start} ${y} C${mid} ${y} ${mid} ${top} ${end} ${top}`);
      }
      frame(x - diameter / 2, y - diameter / 2, diameter, diameter, {
        background: accent,
        borderRadius: "50%",
      });
      box(parent, x, y, diameter * 0.77, diameter * 0.67, { background: "transparent" }, diameter * 0.32, [
        label(parent),
        ...bullets(desc),
      ]);
    });
  } else if (layout === "increasingArrows" && groups.length <= 5) {
    // Increasing Arrows Process uses one shared arrow tip axis. Every
    // successive shaft starts a column later and one third of a row lower.
    const count = groups.length;
    const withNotes = groups.some((g) => g.length > 1);
    const head = w * 0.076;
    const step = (w - head) / count;
    const row = withNotes ? h * [0, 0.2893, 0.2995, 0.3015, 0.2821, 0.2594][count] : (3 * h) / (count + 2);
    groups.forEach(([parent, ...desc], j) => {
      const left = j * step;
      const top = (j * row) / 3;
      const shaft = w - head;
      const base = top + row * 0.773;
      const x = left + step / 2;
      art.push(
        <polygon
          key={j}
          points={[
            [left, top + row * 0.227],
            [shaft, top + row * 0.227],
            [shaft, top],
            [w, top + row / 2],
            [shaft, top + row],
            [shaft, base],
            [left, base],
          ].join(" ")}
          fill={fills[parent]}
          stroke="#fff"
          strokeWidth={Math.min(1.5, row / 50)}
        />
      );
      box(parent, x, top + row / 2, step, row * 0.52, { background: "transparent" });
      if (desc.length) {
        const height = Math.min(h - base, row * 1.84);
        box(
          desc[0],
          x,
          base + height / 2,
          step * 0.99,
          height,
          {
            background: shadeColor(fills[parent], 0.76),
            padding: Math.min(10, height * 0.02, step * 0.035),
            color: ink,
            alignItems: "flex-start",
            justifyContent: "flex-start",
            textAlign: "start",
          },
          26,
          bullets(desc)
        );
      }
    });
  } else if (layout === "arrowList") {
    const step = w / groups.length,
      unit = Math.min(step, h / 0.7);
    groups.forEach(([parent, ...desc], j) => {
      const x = (j + 0.5) * step - unit / 2;
      frame(x + unit * 0.2, h / 2 - unit * 0.35, unit * 0.79, unit * 0.7, {
        background: pale,
        clipPath: "polygon(0 14%,63% 14%,63% 0,100% 50%,63% 100%,63% 86%,0 86%)",
        transform: reverse ? "scaleX(-1)" : undefined,
      });
      box(parent, x + unit * 0.21, h / 2, unit * 0.4, unit * 0.4, {
        borderRadius: "50%",
        paddingInline: unit * 0.025,
      });
      if (desc.length)
        box(
          desc[0],
          x + unit * 0.615,
          h / 2,
          unit * 0.41,
          unit * 0.47,
          { background: "transparent", color: ink },
          29,
          bullets(desc)
        );
    });
  } else if (layout === "pictureColumns") {
    // The title and its description occupy a single column. Synchronize
    // body type across siblings, without shrinking the headings to match.
    const column = w / groups.length;
    const bw = column * 0.94;
    const photoHeight = groups.some(([i]) => hasPicture(items[i])) ? h * 0.32 : 0;
    const titleHeight = Math.min(h * 0.26, bw * 0.65);
    const bodyHeight = h - photoHeight - titleHeight;
    const notes = groups.map(([, ...desc]) => bullets(desc));
    const sharedSize = Math.min(
      ...notes.map((parts) => fit(parts.map(({ text }) => text).join("\n"), bw, bodyHeight, 26))
    );
    groups.forEach(([parent, ...desc], j) => {
      const x = (j + 0.5) * column;
      const corner = Math.min(bw, h) * 0.06;
      if (photoHeight && hasPicture(items[parent])) {
        frame(x - bw / 2, 0, bw, photoHeight, { borderRadius: corner }, <Picture node={items[parent]} />);
      }
      box(parent, x, photoHeight + titleHeight / 2, bw, titleHeight, {
        borderRadius: corner + "px " + corner + "px 0 0",
      });
      if (desc.length) {
        box(
          desc[0],
          x,
          h - bodyHeight / 2,
          bw,
          bodyHeight,
          {
            background: pale,
            color: ink,
            justifyContent: "flex-start",
            alignItems: "flex-start",
            textAlign: "start",
            padding: Math.min(12, bodyHeight * 0.02, bw * 0.035),
            borderRadius: "0 0 " + corner + "px " + corner + "px",
          },
          sharedSize,
          notes[j]
        );
      }
    });
  } else if (layout === "pictureRows" || layout === "boxList" || layout === "groupedProcess") {
    const row = h / groups.length;
    const bh = row * 0.9;
    const grouped = layout === "groupedProcess";
    groups.forEach(([parent, ...desc], j) => {
      const y = (j + 0.5) * row;
      const area = Math.min(w * 0.32, bh);
      const photo = layout === "pictureRows" && hasPicture(items[parent]);
      const offset = photo ? area + w * 0.02 : 0;
      const bw = w - offset;
      if (photo) {
        frame(0, y - area / 2, area, area, { borderRadius: area * 0.08 }, <Picture node={items[parent]} />);
      }
      if (layout === "pictureRows") {
        box(
          parent,
          offset + bw / 2,
          y,
          bw,
          bh,
          {
            justifyContent: "flex-start",
            textAlign: "start",
            borderRadius: bh * 0.1,
          },
          36,
          [label(parent), ...bullets(desc)]
        );
      } else {
        const labelWidth = desc.length ? bw * 0.35 : bw;
        box(parent, labelWidth / 2, y, labelWidth, bh, {
          justifyContent: "flex-start",
          borderRadius: Math.min(bh, labelWidth) * 0.12,
          background: grouped ? pale : accent,
          color: grouped ? ink : foreground,
        });
        if (desc.length) {
          if (grouped) {
            const unit = (bw * 0.64) / desc.length;
            desc.forEach((i, k) =>
              box(i, bw * 0.36 + (k + 0.5) * unit, y, unit * 0.94, bh * 0.88, {
                borderRadius: Math.min(unit, bh) * 0.08,
              })
            );
          } else {
            box(
              desc[0],
              bw * 0.68,
              y,
              bw * 0.64,
              bh,
              {
                color: ink,
                background: pale,
                justifyContent: "flex-start",
                textAlign: "start",
              },
              28,
              bullets(desc)
            );
          }
        }
      }
    });
  } else if (layout === "pictures") {
    const step = h / n;
    const img = Math.min(step * 0.92, w * 0.28);
    all.forEach((i, j) => {
      const cy = (j + 0.5) * step;
      if (hasPicture(items[i])) frame(0, cy - img / 2, img, img, {}, <Picture node={items[i]} />);
      box(i, (img + w) / 2, cy, w - img, step * 0.83, {
        background: "white",
        border: "1px solid " + accent,
        color: ink,
        justifyContent: "flex-start",
      });
    });
  } else if (["process", "verticalProcess", "chevron", "longArrow", "pyramid"].includes(layout)) {
    const vertical = layout === "verticalProcess" || layout === "pyramid";
    const bw = w / (vertical ? 1 : n),
      bh = h / (vertical ? n : 1);
    const cy = layout === "longArrow" ? h / 2 : Math.min(bh * 0.48, bw * 0.53);
    if (layout === "longArrow" || layout === "process") {
      const ah = Math.min(h, w * 0.53);
      frame(0, (h - ah) / 2, w, ah, {
        background: layout === "process" ? pale : accent,
        clipPath: "polygon(0 20%,72% 20%,72% 0,100% 50%,72% 100%,72% 80%,0 80%)",
        transform: reverse ? "scaleX(-1)" : undefined,
      });
    }
    all.forEach((i, j) => {
      if (layout === "verticalProcess") {
        const dx = w * 0.22;
        box(i, (w - dx) / 2 + (dx * j) / Math.max(1, n - 1), (j + 0.5) * bh, w - dx, bh * 0.82, {
          borderRadius: bh * 0.06,
          justifyContent: "flex-start",
        });
        if (j)
          frame(w * 0.72, j * bh - bh * 0.26, bh * 0.4, bh * 0.52, {
            background: light,
            clipPath: down,
            zIndex: 1,
          });
      } else if (layout === "pyramid") {
        const a = 50 / (j + 1);
        box(i, w / 2, (j + 0.5) * bh, (w * (j + 1)) / n, bh * 0.98, {
          clipPath: j ? "polygon(" + a + "% 0," + (100 - a) + "% 0,100% 100%,0 100%)" : triangle,
          paddingTop: j ? 0 : bh * 0.27,
        });
      } else if (layout === "chevron") {
        const step = w / (n + 0.22),
          height = Math.min(h, step * 0.64);
        frame(j * step, (h - height) / 2, step * 1.22, height, {
          background: accent,
          clipPath: chevron,
          transform: reverse ? "scaleX(-1)" : undefined,
        });
        box(i, (j + 0.61) * step, h / 2, step * 0.58, height * 0.8, { background: "transparent" });
      } else {
        const long = layout === "longArrow";
        box(
          i,
          bw * (j + 0.5) * (long ? 0.87 : 1),
          h / 2,
          bw * (long ? 0.78 : 0.91),
          cy * (long ? 0.55 : 1.17),
          {
            background: long ? "transparent" : accent,
            border: long ? "none" : "1px solid white",
            borderRadius: cy * 0.16,
          }
        );
      }
    });
  } else if (layout === "matrix" && groups.length === 4) {
    // Cycle matrix runs clockwise from the top left. Keep child captions
    // outside the disc even when a quadrant has several lines of text.
    const radius = Math.min(h * 0.43, w * 0.335);
    const gap = radius * 0.025;
    const quadrant = radius - gap;
    const room = w / 2 - radius;
    groups.forEach(([, ...desc], j) => {
      if (!desc.length) return;
      const left = j === 0 || j === 3,
        top = j < 2;
      const cy = h * (top ? 0.17 : 0.83);
      const inset = radius * 0.36;
      frame(left ? 1 : w / 2 + inset, cy - h * 0.16, w / 2 - inset - 1, h * 0.32, {
        border: "1px solid " + accent,
        borderRadius: h * 0.035,
        background: "#fff",
      });
      box(
        desc[0],
        left ? room / 2 : w - room / 2,
        cy,
        room * 0.94,
        h * 0.3,
        { color: ink, background: "transparent", textAlign: "start", alignItems: "flex-start" },
        23,
        bullets(desc)
      );
    });
    groups.forEach(([i], j) => {
      const dx = j === 0 || j === 3 ? -1 : 1,
        dy = j < 2 ? -1 : 1;
      const corner = (reverse ? [1, 0, 3, 2] : [0, 1, 2, 3])[j];
      frame(w / 2 + (dx < 0 ? -radius : gap), h / 2 + (dy < 0 ? -radius : gap), quadrant, quadrant, {
        background: accent,
        borderRadius: [0, 1, 2, 3].map((k) => (k === corner ? "100%" : "0")).join(" "),
      });
      box(
        i,
        w / 2 + dx * radius * 0.39,
        h / 2 + dy * radius * 0.39,
        radius * 0.59,
        radius * 0.5,
        { background: "transparent" },
        45
      );
    });
    const diameter = radius * 0.4;
    frame(
      w / 2 - diameter / 2,
      h / 2 - diameter / 2,
      diameter,
      diameter,
      {
        transform: reverse ? "scaleX(-1)" : undefined,
      },
      <svg viewBox="0 0 100 100" width="100%" height="100%" aria-hidden="true">
        {[0, 180].map((angle) => (
          <g key={angle} transform={`rotate(${angle} 50 50)`}>
            <path d="M10 41 A41 41 0 0 1 87 32" fill="none" stroke="white" strokeWidth="8" />
            <path d="M76 32 L95 44 L96 21 Z" fill="white" />
          </g>
        ))}
      </svg>
    );
  } else if (["list", "columns", "matrix", "blocks", "accentProcess", "captionList"].includes(layout)) {
    const rows =
      layout === "list"
        ? groups.length
        : layout === "columns" || layout === "accentProcess"
          ? 1
          : layout === "blocks" && groups.length > 2
            ? Math.ceil(groups.length / Math.round(Math.sqrt(groups.length)))
            : Math.max(1, Math.round(Math.sqrt(groups.length)));
    const cols = Math.ceil(groups.length / rows);
    const cw = w / cols,
      ch = h / rows;
    groups.forEach(([parent, ...desc], j) => {
      const count = Math.min(cols, groups.length - Math.floor(j / cols) * cols);
      const x = ((j % cols) + 0.5 + (cols - count) / 2) * cw,
        y = (Math.floor(j / cols) + 0.5) * ch;
      const bw = cw * 0.95,
        bh = ch * 0.9;
      if (layout === "captionList") {
        frame(x - bw / 2, y - bh / 2, bw, bh, {
          border: "1px solid " + light,
          borderRadius: bh * 0.05,
          background: "#fff",
        });
        if (desc.length)
          box(
            desc[0],
            x,
            y - bh * 0.15,
            bw * 0.95,
            bh * 0.66,
            { background: "transparent", color: ink, justifyContent: "flex-start", alignItems: "flex-start" },
            25,
            bullets(desc)
          );
        box(
          parent,
          x,
          y + bh * 0.35,
          bw,
          bh * 0.3,
          { justifyContent: "flex-start", borderRadius: bh * 0.035 },
          25
        );
        const circle = Math.min(bw * 0.24, bh * 0.33);
        frame(x + bw * 0.5 - circle, y + bh * 0.35 - circle / 2, circle, circle, {
          borderRadius: "50%",
          background: light,
        });
      } else if (layout === "list") {
        box(parent, desc.length ? x - bw * 0.31 : x, y, desc.length ? bw * 0.38 : bw, bh, {
          borderRadius: bh * 0.12,
        });
        if (desc.length)
          box(
            desc[0],
            x + bw * 0.19,
            y,
            bw * 0.61,
            bh,
            { background: pale, color: ink, justifyContent: "flex-start" },
            28,
            bullets(desc)
          );
      } else if (layout === "columns" || layout === "accentProcess") {
        const stagger = layout === "accentProcess";
        const cardWidth = bw * (stagger ? 0.72 : 1);
        const cardX = x + (stagger ? bw * 0.1 : 0);
        const cardY = y + bh * (stagger ? 0.12 : 0.19);
        if (stagger && j + 1 < groups.length)
          frame(x + bw * 0.28, y - bh * 0.36, bw * 0.21, bh * 0.12, {
            background: light,
            clipPath: arrow,
            transform: reverse ? "scaleX(-1)" : undefined,
          });
        box(parent, x - (stagger ? bw * 0.1 : 0), y - bh * 0.31, bw * (stagger ? 0.72 : 1), bh * 0.38, {
          borderRadius: bh * 0.045,
        });
        if (desc.length) {
          frame(cardX - cardWidth / 2, cardY - bh * 0.305, cardWidth, bh * 0.61, {
            background: stagger ? "rgba(255, 255, 255, 0.9)" : pale,
            border: stagger ? "1px solid " + fills[parent] : undefined,
            borderRadius: stagger ? bh * 0.045 : undefined,
          });
          // The backing cards overlap, but the captions must not.
          const overlap = stagger ? bh * 0.065 : 0;
          box(
            desc[0], cardX, cardY + overlap / 2, cardWidth * 0.92, bh * 0.55 - overlap,
            { background: "transparent", color: ink, justifyContent: "flex-start", alignItems: "flex-start" },
            26,
            bullets(desc)
          );
        }
      } else {
        box(
          parent,
          x,
          y,
          bw,
          bh,
          { border: "1px solid white", justifyContent: desc.length ? "flex-start" : "center" },
          templateLimit ?? 40,
          [label(parent), ...bullets(desc)]
        );
      }
    });
  } else return null;
  return (
    <div
      className="zc-office-diagram"
      data-diagram="template"
      data-layout={layout}
      style={{ backgroundColor }}
      role="img"
      aria-label={title + " · " + all.map((i) => textOf(items[i])).join(" · ")}
    >
      {art.length > 0 && (
        <svg
          viewBox={"0 0 " + w + " " + h}
          aria-hidden="true"
          style={{ transform: reverse ? "scaleX(-1)" : undefined }}
        >
          {art}
        </svg>
      )}
      {labels}
    </div>
  );
}
