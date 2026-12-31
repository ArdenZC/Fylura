import { MarkupCanvas } from "./MarkupCanvas";
import { SaveImageCopy, type OriginalImage } from "./SaveImageCopy";
import { Save, Columns2, Copy, Redo2, Undo2, X } from "lucide-react";
import { MarkupTools, keys, type Tool } from "./MarkupTools";
import { useImageHistory } from "./useImageHistory";
import { centeredCrop, ratioCrop, selectMark, moveMark, projectMark, isMark } from "./imageSelection";
import { useId, useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { ModalPortal } from "../../../components/modal/ModalPortal";
import type { Translator } from "../../../types/ui";
import {
  cropBounds,
  cropHandle,
  moveCrop,
  exportGeometry,
  editedSize,
  editLimit,
  imagePoint,
  paintEdits,
  pointLimit,
  type ImageEdit,
  type ImageMark,
  type Pixel,
} from "./imageEdits";

interface Props {
  image: HTMLImageElement;
  source?: OriginalImage;
  initialTool: "rotate" | "crop" | "arrow";
  close: () => void;
  t: Translator;
}

export function ImageMarkup({ source, image, initialTool, close, t }: Props) {
  const dialog = useRef<HTMLElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const title = useId();
  const hint = useId();
  const [tool, setTool] = useState<Tool>(initialTool === "rotate" ? "arrow" : initialTool);
  const [color, setColor] = useState("#f65032");
  const [label, setLabel] = useState("");
  const { edits, record, go, canUndo, canRedo, endGroup } = useImageHistory(initialTool === "rotate");
  const [copied, setCopied] = useState<ImageEdit[]>();
  const [weight, setWeight] = useState(1);
  const [ratio, setRatio] = useState(0);
  const [index, setIndex] = useState(-1);
  type Selection = NonNullable<ReturnType<typeof projectMark>>;
  // Selecting text can add a toolbar row on narrow screens. Keep the drag
  // in the original canvas coordinates even if that reflows the editor.
  const dragMark = useRef<{ from: Pixel; rect: DOMRect; selection: Selection } | null>(null);
  const [dragged, setDragged] = useState<ImageMark | null>(null);
  const [status, setStatus] = useState<"working" | "failed" | "ok" | null>(null);
  const [compare, setCompare] = useState(false);
  const [save, setSave] = useState(false);
  const [saved, setSaved] = useState("");
  const [confirm, setConfirm] = useState(false);
  const [points, setPoints] = useState<Pixel[]>([]);
  const [cursor, setCursor] = useState<Pixel | null>(null);
  const moving = useRef<{ from: Pixel; box: ReturnType<typeof cropBounds> } | null>(null);
  const [crop, setCrop] = useState<Extract<ImageEdit, { kind: "crop" }> | null>(null);
  const original = { width: image.naturalWidth, height: image.naturalHeight };
  const frame = editedSize(original, compare ? [] : edits);
  const atLimit = edits.length >= editLimit;
  const writing = status === "working";
  const locked = compare || writing || confirm || save;
  const canCopy = !!navigator.clipboard?.write && typeof ClipboardItem !== "undefined";
  const selection =
    tool === "select" && index >= 0
      ? projectMark(edits, index, original, canvas.current?.getContext("2d") ?? null)
      : undefined;
  const selected = selection?.mark;
  const mark = (coords: Pixel[]): ImageEdit =>
    tool === "crop"
      ? ratioCrop(coords[0], coords[coords.length - 1], frame, ratio)
      : { kind: tool === "select" ? "arrow" : tool, color, weight, label: label.trim(), points: coords };
  const preview = points.length && !locked ? mark(points) : null;
  const dragTo = (x: number, y: number) => {
    const drag = dragMark.current!;
    const end = imagePoint(drag.rect, frame, x, y);
    return moveMark(drag.selection, { x: end.x - drag.from.x, y: end.y - drag.from.y });
  };
  const bounds = preview?.kind === "crop" ? preview : crop;
  const movingIndex = dragged ? index : -1;
  const busy = !!crop || !!points.length || !!dragged;

  // Removing the focused style control must not strand keyboard input outside the editor.
  useLayoutEffect(() => {
    if (!locked && document.activeElement === document.body) canvas.current?.focus({ preventScroll: true });
  }, [index, edits, locked, tool, crop]);
  const clearGesture = () => {
    moving.current = null;
    dragMark.current = null;
    setDragged(null);
    setCursor(null);
    setPoints([]);
    setCrop(null);
    setIndex(-1);
  };
  const requestClose = () => {
    if (writing || save) return;
    if (confirm) setConfirm(false);
    else if (compare) setCompare(false);
    else if (busy) clearGesture();
    else if (edits.length && edits !== copied) setConfirm(true);
    else close();
  };
  const changed = () => {
    setStatus(null);
    setSaved("");
  };
  const commit = (edit: ImageEdit) => {
    if (atLimit || locked || dragMark.current) return;
    record([...edits, edit]);
    changed();
    clearGesture();
  };
  const history = (forward: boolean) => {
    if (locked) return;
    clearGesture();
    if (busy) return;
    changed();
    go(forward);
  };
  const choose = (id: Tool) => {
    if (locked || busy || dragMark.current || (atLimit && id !== "select")) return;
    clearGesture();
    endGroup();
    setTool(id);
    setStatus(null);
    if (id === "select") setIndex(edits.map(isMark).lastIndexOf(true));
    if (id !== "text") canvas.current?.focus({ preventScroll: true });
  };
  const update = (value: ImageMark | null, group?: string) => {
    if (locked || !selected || value === selected) return;
    record(value ? edits.map((m, i) => (i === index ? value : m)) : edits.filter((_, i) => i !== index), group);
    if (!value) {
      setIndex(-1);
      canvas.current?.focus({ preventScroll: true });
    }
    changed();
  };
  const constrain = (r: number) => {
    setRatio(r);
    if (r) setCrop(centeredCrop({ x: 0, y: 0, ...frame }, r));
    canvas.current?.focus({ preventScroll: true });
  };
  const append = (point: Pixel) => {
    if (tool !== "pen") return [points[0], point];
    return points.length < pointLimit ? [...points, point] : [...points.slice(0, -1), point];
  };
  const finish = (point: Pixel) => {
    if (locked || atLimit || tool === "select") return;
    if (tool === "text") {
      if (label.trim()) commit(mark([point]));
      return;
    }
    if (!points.length) return;
    const edit = mark(append(point));
    setPoints([]);
    if (edit.kind === "crop") {
      if (edit.width && edit.height) setCrop(edit);
    } else if (points.length > 2 || point.x !== points[0].x || point.y !== points[0].y) commit(edit);
  };
  function onKey(event: KeyboardEvent<HTMLElement>) {
    // ModalPortal owns focus trapping and the topmost Escape action.
    if (event.key === "Tab" || (event.key === "Escape" && !event.nativeEvent.isComposing && !event.repeat)) return;
    event.stopPropagation();
    if (event.nativeEvent.isComposing || locked || event.altKey) return;
    if (
      event.target instanceof HTMLInputElement &&
      !((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s")
    )
      return;
    if (event.ctrlKey || event.metaKey) {
      const key = event.key.toLowerCase();
      if (key === "z" || key === "y") {
        event.preventDefault();
        history(key === "y" || event.shiftKey);
      }
      if (key === "s" || key === "c") {
        event.preventDefault();
        if (!busy && edits.length) {
          if (key === "s" && source) setSave(true);
          if (key === "c") void copy();
        }
      }
      return;
    }
    if (dragMark.current) return;
    const shortcut = keys.get(event.key.toLowerCase());
    if (shortcut && !event.repeat) {
      event.preventDefault();
      choose(shortcut);
      return;
    }
    if (event.key === "Enter" && crop && event.target === canvas.current) {
      event.preventDefault();
      commit(crop);
      return;
    }
    if (tool === "select") {
      if (event.key === "Delete" || event.key === "Backspace") {
        event.preventDefault();
        update(null);
        return;
      }
      if (event.target !== canvas.current) return;
      if (event.key === " ") {
        event.preventDefault();
        if (event.repeat) return;
        endGroup();
        const next = edits.findIndex((edit, i) => i > index && isMark(edit));
        setIndex(next < 0 ? edits.findIndex(isMark) : next);
      }
      if (selection && event.key.startsWith("Arrow")) {
        event.preventDefault();
        const step = event.shiftKey ? 10 : 1;
        update(
          moveMark(selection, {
            x: event.key === "ArrowLeft" ? -step : event.key === "ArrowRight" ? step : 0,
            y: event.key === "ArrowUp" ? -step : event.key === "ArrowDown" ? step : 0,
          }),
          "nudge-" + index
        );
      }
      return;
    }
    if (event.target !== canvas.current || atLimit) return;
    const pos = cursor ?? { x: Math.floor(frame.width / 2), y: Math.floor(frame.height / 2) };

    if (event.key === " ") {
      event.preventDefault();
      if (event.repeat) return;
      setStatus(null);
      if (points.length || tool === "text") finish(pos);
      else {
        setCrop(null);
        setPoints([pos]);
        setCursor(pos);
      }
      return;
    }
    if (!event.key.startsWith("Arrow")) return;
    event.preventDefault();
    const step = event.shiftKey ? 1 : Math.max(1, Math.round(Math.min(frame.width, frame.height) / 60));
    const x = pos.x + (event.key === "ArrowLeft" ? -step : event.key === "ArrowRight" ? step : 0);
    const y = pos.y + (event.key === "ArrowUp" ? -step : event.key === "ArrowDown" ? step : 0);
    const point = { x: Math.min(frame.width, Math.max(0, x)), y: Math.min(frame.height, Math.max(0, y)) };
    if (crop) {
      setCrop(moveCrop(crop, { x: x - pos.x, y: y - pos.y }, frame));
      return;
    }
    setCursor(point);
    if (points.length) setPoints(append(point));
  }

  async function copy() {
    if (!canCopy || locked || !edits.length || busy) return;
    setStatus("working");
    const output = document.createElement("canvas");
    try {
      paintEdits(output, image, edits);
      const png = new Promise<Blob>((resolve, reject) =>
        output.toBlob((blob) => (blob ? resolve(blob) : reject(new Error("PNG unavailable"))), "image/png")
      );
      await navigator.clipboard.write([new ClipboardItem({ "image/png": png })]);
      setCopied(edits);
      setStatus("ok");
    } catch {
      setStatus("failed");
    } finally {
      output.width = output.height = 0;
    }
  }

  function statusMessage() {
    if (status === "working") return t("previewImageWait");
    if (status === "failed") return t("previewImageCopyFailed");
    if (status === "ok") return t("previewImageCopied");
    if (saved) return t("previewImageSaved") + " " + saved;
    if (!canCopy && !source) return t("previewImageCopyUnavailable");
    if (atLimit) return t("previewImageMax");
    if (tool === "select") return t("previewMarkMove");
    if (tool === "crop") return t("previewImageDragCrop");
    if (tool === "text") return t("previewImageLabel");
    return t("previewImageDraw");
  }
  const size = bounds ?? frame;
  const [, , outputWidth, outputHeight] = source
    ? exportGeometry(original, source.size, compare ? [] : bounds ? [...edits, bounds] : edits).crop
    : [0, 0, size.width, size.height];
  const outline =
    selection && !compare
      ? dragged
        ? projectMark(
            edits.map((e, i) => (i === index ? dragged : e)),
            index,
            original,
            canvas.current?.getContext("2d") ?? null
          )?.box
        : selection.box
      : null;
  return (
    <ModalPortal modalId="quick-preview-markup" onEscape={requestClose} initialFocusRef={dialog}>
      <div
        className="zc-image-overlay"
        onKeyDown={onKey}
        onKeyUp={(e) => {
          if (e.key.startsWith("Arrow")) endGroup();
        }}
        data-preview-editing="true"
      >
        <section
          role="dialog"
          aria-modal="true"
          ref={dialog}
          tabIndex={-1}
          className="zc-image-editor"
          aria-labelledby={title}
        >
          <header className="zc-image-tools">
            <strong id={title}>{t("previewImageEdit")}</strong>
            <span>
              {outputWidth} × {outputHeight}
            </span>
            <button
              disabled={locked || (!canUndo && !busy)}
              onClick={() => history(false)}
              title={t("previewImageUndo")}
              aria-label={t("previewImageUndo")}
            >
              <Undo2 />
            </button>
            <button
              disabled={locked || !canRedo || busy}
              onClick={() => history(true)}
              title={t("previewImageRedo")}
              aria-label={t("previewImageRedo")}
            >
              <Redo2 />
            </button>
            <button
              disabled={!edits.length || writing || confirm || busy || save}
              aria-pressed={compare}
              onClick={() => setCompare(!compare)}
              title={t("previewImageCompare")}
              aria-label={t("previewImageCompare")}
            >
              <Columns2 />
            </button>
            <button
              className={source ? undefined : "zc-image-primary"}
              disabled={!canCopy || locked || !edits.length || busy}
              title={t("previewImageCopy")}
              aria-label={t("previewImageCopy")}
              onClick={() => void copy()}
            >
              <Copy />
              <span>{t("previewImageCopy")}</span>
            </button>
            {source && (
              <button
                className="zc-image-primary"
                disabled={locked || !edits.length || busy}
                title={t("previewImageSave")}
                aria-label={t("previewImageSave")}
                onClick={() => setSave(true)}
              >
                <Save />
                <span>{t("previewImageSave")}</span>
              </button>
            )}
            <button disabled={writing || confirm} onClick={requestClose} aria-label={t("previewImageClose")}>
              <X />
            </button>
          </header>
          <MarkupTools
            t={t}
            tool={tool}
            locked={locked}
            full={atLimit}
            crop={!!crop}
            selected={selected}
            color={selected?.color ?? color}
            weight={selected ? (selected.weight ?? 1) : weight}
            label={label}
            ratio={ratio}
            choose={choose}
            rotate={() => commit({ kind: "rotate" })}
            remove={() => update(null)}
            constrain={constrain}
            clear={clearGesture}
            apply={() => crop && commit(crop)}
            style={(c, w) => {
              if (selected) update({ ...selected, color: c, weight: w });
              else {
                setColor(c);
                setWeight(w);
              }
            }}
            text={(s) => {
              if (selected) update({ ...selected, label: s }, "text");
              else {
                setStatus(null);
                setLabel(s);
              }
            }}
            endText={endGroup}
          />
          <MarkupCanvas
            canvas={canvas}
            image={image}
            tool={tool}
            edits={edits}
            frame={frame}
            compare={compare}
            preview={preview}
            movingIndex={movingIndex}
            dragged={dragged}
            bounds={bounds}
            outline={outline}
            cursor={cursor}
            tabIndex={confirm ? -1 : 0}
            aria-label={t(tool === "select" ? "previewMarkCycle" : "previewImageDrawKeys")}
            aria-describedby={hint}
            onPointerDown={(e) => {
              if (locked || (atLimit && tool !== "select") || e.button !== 0 || !e.isPrimary) return;
              setStatus(null);
              const point = imagePoint(e.currentTarget.getBoundingClientRect(), frame, e.clientX, e.clientY);
              e.currentTarget.focus({ preventScroll: true });
              if (tool === "select") {
                const hit = selectMark(
                  edits,
                  original,
                  e.currentTarget.getContext("2d"),
                  point,
                  (8 * frame.width) / e.currentTarget.clientWidth
                );
                endGroup();
                setIndex(hit?.index ?? -1);
                if (hit) {
                  e.currentTarget.setPointerCapture(e.pointerId);
                  dragMark.current = {
                    from: point,
                    rect: e.currentTarget.getBoundingClientRect(),
                    selection: hit,
                  };
                }
                return;
              }
              if (tool === "text") {
                finish(point);
                return;
              }
              e.currentTarget.setPointerCapture(e.pointerId);
              if (tool === "crop" && crop) {
                const opposite = cropHandle(crop, point, (12 * frame.width) / e.currentTarget.clientWidth);
                if (opposite) {
                  setPoints([opposite, point]);
                  return;
                }
                if (
                  point.x >= crop.x &&
                  point.x <= crop.x + crop.width &&
                  point.y >= crop.y &&
                  point.y <= crop.y + crop.height
                ) {
                  moving.current = { from: point, box: crop };
                  return;
                }
              }
              clearGesture();
              setPoints([point]);
            }}
            onPointerMove={(e) => {
              if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
              if (dragMark.current) {
                setDragged(dragTo(e.clientX, e.clientY));
                return;
              }
              const point = imagePoint(e.currentTarget.getBoundingClientRect(), frame, e.clientX, e.clientY);
              if (moving.current) {
                const { box, from } = moving.current;
                setCrop(moveCrop(box, { x: point.x - from.x, y: point.y - from.y }, frame));
              } else if (points.length) setPoints(append(point));
            }}
            onPointerUp={(e) => {
              if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
              if (dragMark.current) {
                update(dragTo(e.clientX, e.clientY));
                dragMark.current = null;
                setDragged(null);
                return;
              }
              if (moving.current) {
                moving.current = null;
                return;
              }
              finish(imagePoint(e.currentTarget.getBoundingClientRect(), frame, e.clientX, e.clientY));
            }}
            onPointerCancel={clearGesture}
          />
          <footer id={hint} role="status">
            {statusMessage()}
            <span>{t(source ? "previewImageExportHint" : "previewImageNotice")}</span>
          </footer>
          {save && source && (
            <SaveImageCopy
              source={source}
              image={image}
              edits={edits}
              t={t}
              dismiss={() => setSave(false)}
              done={(name) => {
                setSaved(name);
                setStatus(null);
                setCopied(edits);
                setSave(false);
              }}
            />
          )}
          {confirm && (
            <div className="zc-image-guard">
              <div className="zc-image-tools" role="alert">
                <strong>{t("previewImageGuard")}</strong>
                <button autoFocus onClick={() => setConfirm(false)}>
                  {t("previewImageContinue")}
                </button>
                <button onClick={close}>{t("previewImageDiscard")}</button>
              </div>
            </div>
          )}
        </section>
      </div>
    </ModalPortal>
  );
}
