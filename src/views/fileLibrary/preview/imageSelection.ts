import {
  cropBounds,
  editedSize,
  strokeWidth,
  textBounds,
  type Extent,
  type ImageEdit,
  type ImageMark,
  type Pixel,
} from "./imageEdits";

type Box = Pixel & Extent;
export const isMark = (e?: ImageEdit): e is ImageMark => !!e && "points" in e;

export function ratioCrop(start: Pixel, end: Pixel, frame: Extent, ratio: number) {
  if (!ratio) return cropBounds(start, end);
  const dx = end.x - start.x,
    dy = end.y - start.y;
  const width = dx < 0 ? start.x : frame.width - start.x;
  const height = dy < 0 ? start.y : frame.height - start.y;
  const h = Math.min(width / ratio, height, Math.max(Math.abs(dx) / ratio, Math.abs(dy)));
  return cropBounds(start, {
    x: start.x + (dx < 0 ? -1 : 1) * Math.round(h * ratio),
    y: start.y + (dy < 0 ? -1 : 1) * Math.round(h),
  });
}
export function centeredCrop(box: Box, ratio: number) {
  const height = Math.min(box.height, box.width / ratio);
  const w = Math.max(1, Math.round(height * ratio)),
    h = Math.max(1, Math.round(height));
  const x = box.x + Math.floor((box.width - w) / 2),
    y = box.y + Math.floor((box.height - h) / 2);
  return cropBounds({ x, y }, { x: x + w, y: y + h });
}

function rotate(p: Pixel, turns: number): Pixel {
  switch (turns % 4) {
    case 1:
      return { x: -p.y, y: p.x };
    case 2:
      return { x: -p.x, y: -p.y };
    case 3:
      return { x: p.y, y: -p.x };
    default:
      return p;
  }
}

// A mark lives in the frame that existed at the time it was drawn. Later
// crops and turns change its display coordinates, not the stored points.
export function projectMark(
  edits: ImageEdit[],
  index: number,
  original: Extent,
  ctx: CanvasRenderingContext2D | null
) {
  const mark = edits[index];
  if (!isMark(mark)) return;
  let size = editedSize(original, edits.slice(0, index));
  const weight = strokeWidth(mark, size);
  const text = mark.kind === "text" && ctx ? textBounds(ctx, mark, size) : null;
  let offset = { x: 0, y: 0 },
    turns = 0;
  for (const edit of edits.slice(index + 1)) {
    if (edit.kind === "rotate") {
      offset = { x: size.height - offset.y, y: offset.x };
      size = { width: size.height, height: size.width };
      turns = (turns + 1) % 4;
    } else if (edit.kind === "crop") {
      offset = { x: offset.x - edit.x, y: offset.y - edit.y };
      size = edit;
    }
  }
  const points = (text ? [text, { x: text.x + text.width, y: text.y + text.height }] : mark.points).map((point) => {
    const p = rotate(point, turns);
    return { x: p.x + offset.x, y: p.y + offset.y };
  });
  const xs = points.map((p) => p.x),
    ys = points.map((p) => p.y);
  const box = cropBounds({ x: Math.min(...xs), y: Math.min(...ys) }, { x: Math.max(...xs), y: Math.max(...ys) });
  return { index, mark, box, points, weight, turns, size, text };
}

type Selection = NonNullable<ReturnType<typeof projectMark>>;
function distance(p: Pixel, a: Pixel, b: Pixel) {
  const x = b.x - a.x,
    y = b.y - a.y;
  const t = Math.min(1, Math.max(0, ((p.x - a.x) * x + (p.y - a.y) * y) / (x * x + y * y || 1)));
  return Math.hypot(p.x - a.x - t * x, p.y - a.y - t * y);
}
export function selectMark(
  edits: ImageEdit[],
  original: Extent,
  ctx: CanvasRenderingContext2D | null,
  at: Pixel,
  radius: number
) {
  for (let i = edits.length - 1; i >= 0; i--) {
    const selection = projectMark(edits, i, original, ctx);
    if (!selection) continue;
    const { mark, box, weight, points } = selection;
    const r = radius + weight / 2;
    if (at.x < box.x - r || at.y < box.y - r || at.x > box.x + box.width + r || at.y > box.y + box.height + r)
      continue;
    if (
      mark.kind === "text" ||
      mark.kind === "box" ||
      points.some((p, j) => distance(at, points[Math.max(0, j - 1)], p) <= r)
    )
      return selection;
  }
}
export function moveMark(selection: Selection, delta: Pixel): ImageMark {
  const { mark, box, size, turns } = selection;
  const clamp = (d: number, start: number, len: number, limit: number) =>
    Math.round(Math.max(Math.min(0, -start), Math.min(Math.max(0, limit - start - len), d)));
  const diff = rotate(
    { x: clamp(delta.x, box.x, box.width, size.width), y: clamp(delta.y, box.y, box.height, size.height) },
    4 - turns
  );
  if (!diff.x && !diff.y) return mark;
  // Text is clamped during painting at the right and bottom edges. Start
  // at its painted position so the first nudge moves the visible label.
  const text = selection.text;
  const points = text ? [{ x: text.x, y: text.y + text.height / 2 }] : mark.points;
  return { ...mark, points: points.map((p) => ({ x: Math.round(p.x + diff.x), y: Math.round(p.y + diff.y) })) };
}
