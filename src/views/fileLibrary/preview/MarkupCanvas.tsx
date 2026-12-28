import { useLayoutEffect, useRef, type CanvasHTMLAttributes, type RefObject } from "react";
import { paintEdits, type Extent, type ImageEdit, type ImageMark, type Pixel } from "./imageEdits";
import { isMark } from "./imageSelection";
import type { Tool } from "./MarkupTools";

type Box = Pixel & Extent;
type Props = CanvasHTMLAttributes<HTMLCanvasElement> & {
  canvas: RefObject<HTMLCanvasElement | null>;
  image: HTMLImageElement;
  tool: Tool;
  edits: ImageEdit[];
  frame: Extent;
  compare: boolean;
  preview: ImageEdit | null;
  movingIndex: number;
  dragged: ImageMark | null;
  bounds: Box | null;
  outline?: Box | null;
  cursor: Pixel | null;
};

export function MarkupCanvas({
  canvas,
  image,
  tool,
  edits,
  frame,
  compare,
  preview,
  movingIndex,
  dragged,
  bounds,
  outline,
  cursor,
  ...events
}: Props) {
  const overlay = useRef<HTMLCanvasElement>(null);
  // Repaint the base only on a committed edit, compare, or starting/ending
  // a move. Pointer motion paints just the active mark on a transparent layer.
  useLayoutEffect(() => {
    if (canvas.current)
      paintEdits(
        canvas.current,
        image,
        compare ? [] : movingIndex < 0 ? edits : edits.filter((_, i) => i !== movingIndex),
        1800
      );
  }, [canvas, image, compare, edits, movingIndex]);
  useLayoutEffect(() => {
    const layer = overlay.current,
      base = canvas.current;
    if (!layer || !base) return;
    if (!dragged && !isMark(preview ?? undefined)) {
      if (layer.width) {
        layer.width = 0;
        layer.height = 0;
      }
      return;
    }
    const commands = dragged
      ? edits.map((e, i) => (i === movingIndex ? dragged : e)).filter((e, i) => i === movingIndex || !isMark(e))
      : [...edits.filter((e) => !isMark(e)), preview!];
    paintEdits(layer, image, commands, 1800, { width: base.width, height: base.height });
  }, [canvas, edits, image, dragged, preview, movingIndex]);

  return (
    <div className="zc-image-drawing" data-mark-tool={tool}>
      <div
        style={{
          aspectRatio: frame.width + " / " + frame.height,
          width: "min(100%, " + (100 * frame.width) / frame.height + "cqh)",
        }}
      >
        <canvas ref={canvas} {...events} />
        <canvas aria-hidden="true" ref={overlay} className="zc-image-live" />
        {outline && (
          <span
            className="zc-mark-outline"
            style={{
              left: (outline.x / frame.width) * 100 + "%",
              top: (outline.y / frame.height) * 100 + "%",
              width: (outline.width / frame.width) * 100 + "%",
              height: (outline.height / frame.height) * 100 + "%",
            }}
          />
        )}
        {bounds && (
          <div
            className="zc-image-crop-box"
            data-west={bounds.x === 0 || undefined}
            data-north={bounds.y === 0 || undefined}
            data-east={bounds.x + bounds.width === frame.width || undefined}
            data-south={bounds.y + bounds.height === frame.height || undefined}
            style={{
              left: (bounds.x / frame.width) * 100 + "%",
              top: (bounds.y / frame.height) * 100 + "%",
              width: (bounds.width / frame.width) * 100 + "%",
              height: (bounds.height / frame.height) * 100 + "%",
            }}
          >
            <i />
            <i />
            <i />
            <i />
          </div>
        )}
        {cursor && (
          <span
            className="zc-image-cursor"
            style={{ left: (cursor.x / frame.width) * 100 + "%", top: (cursor.y / frame.height) * 100 + "%" }}
          />
        )}
      </div>
    </div>
  );
}
