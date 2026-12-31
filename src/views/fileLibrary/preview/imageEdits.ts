// Geometry is in the authorized preview bitmap's pixels, never window coordinates.
// Keep only commands in history. No byte cache, paths, or writes to the source.
export interface Pixel {
  x: number;
  y: number;
}
export interface Extent {
  width: number;
  height: number;
}
export type MarkTool = "arrow" | "box" | "pen" | "text";
export type ImageEdit =
  | { kind: "rotate" }
  | ({ kind: "crop" } & Pixel & Extent)
  | { kind: MarkTool; points: Pixel[]; color: string; label: string; weight?: number };

export const editLimit = 96;
export const pointLimit = 2048;

export function cropBounds(start: Pixel, end: Pixel): Extract<ImageEdit, { kind: "crop" }> {
  return {
    kind: "crop",
    x: Math.min(start.x, end.x),
    y: Math.min(start.y, end.y),
    width: Math.abs(end.x - start.x),
    height: Math.abs(end.y - start.y),
  };
}

type Crop = ReturnType<typeof cropBounds>;
export function moveCrop(box: Crop, delta: Pixel, frame: Extent): Crop {
  return {
    ...box,
    x: Math.max(0, Math.min(frame.width - box.width, box.x + delta.x)),
    y: Math.max(0, Math.min(frame.height - box.height, box.y + delta.y)),
  };
}

export function cropHandle(box: Crop, point: Pixel, radius: number) {
  const x = box.x + box.width,
    y = box.y + box.height;
  const vertices = [
    { x: box.x, y: box.y },
    { x, y: box.y },
    { x: box.x, y },
    { x, y },
  ];
  const index = vertices.findIndex((p) => Math.hypot(point.x - p.x, point.y - p.y) <= radius);
  return index >= 0 ? vertices[3 - index] : null;
}

export function editedSize(original: Extent, edits: readonly ImageEdit[]): Extent {
  return edits.reduce(({ width, height }, edit) => {
    if (edit.kind === "crop") return { width: edit.width, height: edit.height };
    return edit.kind === "rotate" ? { width: height, height: width } : { width, height };
  }, original);
}

export function imagePoint(rect: DOMRectReadOnly, size: Extent, x: number, y: number): Pixel {
  const pixel = (p: number, edge: number) => Math.min(edge, Math.max(0, Math.round(p * edge)));
  return {
    x: pixel((x - rect.left) / rect.width, size.width),
    y: pixel((y - rect.top) / rect.height, size.height),
  };
}

export type ImageMark = Extract<ImageEdit, { kind: MarkTool }>;
export function strokeWidth(edit: ImageMark, size: Extent) {
  return Math.max(1, (Math.min(size.width, size.height) / 240) * (edit.weight ?? 1));
}
export function textBounds(ctx: CanvasRenderingContext2D, edit: ImageMark, frame: Extent) {
  const a = edit.points[0];
  const unit = strokeWidth(edit, frame);
  const height = Math.min(frame.height, unit * 9);
  const font = "600 " + height + "px system-ui, sans-serif";
  ctx.save();
  ctx.font = font;
  const max = Math.max(1, frame.width - 2 * unit);
  const width = Math.min(ctx.measureText(edit.label).width, max);
  ctx.restore();
  return {
    font,
    max,
    width,
    height,
    x: Math.max(0, Math.min(a.x, frame.width - width - unit)),
    y: Math.max(0, Math.min(a.y - height / 2, frame.height - height)),
  };
}

function drawMark(ctx: CanvasRenderingContext2D, edit: Extract<ImageEdit, { kind: MarkTool }>, original: Extent) {
  const a = edit.points[0],
    b = edit.points[edit.points.length - 1];
  const unit = strokeWidth(edit, original);
  ctx.strokeStyle = ctx.fillStyle = edit.color;
  ctx.lineCap = ctx.lineJoin = "round";
  ctx.lineWidth = unit;
  ctx.beginPath();
  if (edit.kind === "box") ctx.strokeRect(a.x, a.y, b.x - a.x, b.y - a.y);
  if (edit.kind === "pen") {
    ctx.moveTo(a.x, a.y);
    for (const p of edit.points) ctx.lineTo(p.x, p.y);
    ctx.stroke();
  }
  if (edit.kind === "arrow") {
    const angle = Math.atan2(b.y - a.y, b.x - a.x);
    const length = Math.min(unit * 6, Math.hypot(b.x - a.x, b.y - a.y) * 0.48);
    ctx.moveTo(a.x, a.y);
    ctx.lineTo(b.x, b.y);
    for (const arm of [angle + 0.49, angle - 0.49]) {
      ctx.moveTo(b.x, b.y);
      ctx.lineTo(b.x - Math.cos(arm) * length, b.y - Math.sin(arm) * length);
    }
    ctx.stroke();
  }
  if (edit.kind === "text") {
    const { font, max, x, y: top, height } = textBounds(ctx, edit, original);
    const y = top + height / 2;
    ctx.font = font;
    ctx.textBaseline = "middle";
    ctx.lineWidth = Math.max(0.75, unit * 0.48);
    ctx.strokeStyle =
      edit.color === "#17263a" || edit.color === "#1482ea" || edit.color === "#00a487" ? "white" : "#17263a";
    ctx.strokeText(edit.label, x, y, max);
    ctx.fillText(edit.label, x, y, max);
  }
}

export function paintEdits(
  canvas: HTMLCanvasElement,
  image: HTMLImageElement,
  edits: readonly ImageEdit[],
  maxEdge = Infinity,
  overlay?: Extent
) {
  const original = { width: image.naturalWidth, height: image.naturalHeight };
  const size = editedSize(original, edits);
  const scale = Math.min(1, maxEdge / Math.max(size.width, size.height));
  const width = overlay?.width ?? Math.max(1, Math.round(size.width * scale));
  const height = overlay?.height ?? Math.max(1, Math.round(size.height * scale));
  if (canvas.width !== width) canvas.width = width;
  if (canvas.height !== height) canvas.height = height;
  const context = canvas.getContext("2d");
  if (!context) throw new Error("canvas unavailable");
  const ctx = context;
  ctx.resetTransform();
  ctx.clearRect(0, 0, width, height);
  ctx.scale(width / size.width, height / size.height);
  // Map each earlier drawing through later crops and rotations. Only one
  // canvas is needed, even after many edits to a large photograph.
  function draw(count: number, frame: Extent) {
    if (!count) {
      if (!overlay) ctx.drawImage(image, 0, 0);
      return;
    }
    const edit = edits[count - 1];
    ctx.save();
    if (edit.kind === "rotate") {
      ctx.translate(frame.width, 0);
      ctx.rotate(Math.PI / 2);
      draw(count - 1, { width: frame.height, height: frame.width });
    } else if (edit.kind === "crop") {
      ctx.translate(-edit.x, -edit.y);
      draw(count - 1, editedSize(original, edits.slice(0, count - 1)));
    } else {
      draw(count - 1, frame);
      drawMark(ctx, edit, frame);
    }
    ctx.restore();
  }
  draw(edits.length, size);
}

// Compose in preview coordinates, then map both edges to original pixels
// exactly once. Rounding each crop independently accumulates off-by-one errors.
export function exportGeometry(preview: Extent, original: [number, number], edits: readonly ImageEdit[]) {
  let { width: w, height: h } = preview;
  let [ow, oh] = original,
    x = 0,
    y = 0,
    turns = 0;
  let width = w,
    height = h;
  for (const edit of edits) {
    if (edit.kind === "rotate") {
      [x, y] = [h - y - height, x];
      [width, height] = [height, width];
      [w, h] = [h, w];
      [ow, oh] = [oh, ow];
      turns = (turns + 1) % 4;
    } else if (edit.kind === "crop") {
      x += edit.x;
      y += edit.y;
      width = edit.width;
      height = edit.height;
    }
  }
  const left = Math.round((x * ow) / w),
    top = Math.round((y * oh) / h);
  const right = Math.round(((x + width) * ow) / w),
    bottom = Math.round(((y + height) * oh) / h);
  const crop: [number, number, number, number] = [left, top, right - left, bottom - top];
  return { turns, crop };
}

export function exportRasterEdit(image: HTMLImageElement, original: [number, number], edits: readonly ImageEdit[]) {
  const edit = exportGeometry({ width: image.naturalWidth, height: image.naturalHeight }, original, edits);
  if (!edits.some((e) => e.kind !== "crop" && e.kind !== "rotate")) return { ...edit, marks: null };
  const layer = document.createElement("canvas");
  try {
    const [, , width, height] = edit.crop;
    if (width * height > 24_000_000 || width > 8192 || height > 8192) throw Error("image_copy_invalid");
    paintEdits(layer, image, edits, Infinity, { width, height });
    const png = layer.toDataURL("image/png");
    const marks = png.split(",")[1];
    if (!png.startsWith("data:image/png;base64,") || !marks || marks.length > 4 * 1024 * 1024)
      throw Error("image_copy_invalid");
    return { ...edit, marks };
  } finally {
    layer.width = layer.height = 0;
  }
}
