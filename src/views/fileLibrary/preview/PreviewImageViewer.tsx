import { Crop, Minus, Pencil, Plus, RotateCw } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { sampleTint } from "../../../appearance/wallpaper";
import type { Translator } from "../../../types/ui";
import type { OriginalImage } from "./SaveImageCopy";
import { ImageMarkup } from "./ImageMarkup";
import { usePreviewPinch } from "./usePreviewPinch";
import "./imageMarkup.css";

export function PreviewImageViewer({ url, alt, loaded, failed, t, original }: {
  original?: OriginalImage;
  url: string;
  alt: string;
  loaded: (url: string) => void;
  failed: () => void;
  t: Translator;
}) {
  const stage = useRef<HTMLDivElement>(null);
  const img = useRef<HTMLImageElement>(null);
  const pan = useRef<{ x:number; y:number; left:number; top:number } | null>(null);
  const [editor, setEditor] = useState<"crop" | "arrow" | "rotate" | null>(null);
  const [pixels, setPixels] = useState({ width: 0, height: 0 });
  const [bounds, setBounds] = useState({ width: 0, height: 0 });
  const [manual, setManual] = useState<number | null>(null);
  const fit = pixels.width && bounds.width
    ? Math.min(1, bounds.width / pixels.width, bounds.height / pixels.height) : 1;
  const zoom = manual ?? fit;
  const minimum = Math.min(fit, .1);
  usePreviewPinch(stage, url, zoom, minimum, 6, setManual);

  useLayoutEffect(() => {
    const node = stage.current;
    if (!node) return;
    const measure = () => {
      const width = node.clientWidth, height = node.clientHeight;
      if (width && height) setBounds({width, height});
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    return () => observer.disconnect();
  }, []);

  const changeZoom = (value: number | null) => {
    const node = stage.current;
    const next = value === null ? fit : Math.min(6, Math.max(minimum, value));
    setManual(value === null ? null : next);
    if (node) {
      const x = (node.scrollLeft + node.clientWidth / 2) / node.scrollWidth;
      const y = (node.scrollTop + node.clientHeight / 2) / node.scrollHeight;
      requestAnimationFrame(() => {
        if (node !== stage.current) return;
        node.scrollLeft = x * node.scrollWidth - node.clientWidth / 2;
        node.scrollTop = y * node.scrollHeight - node.clientHeight / 2;
      });
    }
  };
  const toggleFit = () => changeZoom(manual === null ? 1 : null);
  const ready = pixels.width > 0;
  const canPan = zoom > fit;
  const toggleHint = manual === null ? t("previewImagePixels") : t("previewImageFit");

  return <>
    <div className="zc-image-tools zc-image-view-tools">
      <button disabled={zoom <= minimum} onClick={() => changeZoom(zoom / 1.25)} aria-label={t("previewPdfZoomOut")}><Minus /></button>
      <button onClick={toggleFit} title={toggleHint} aria-label={toggleHint}>{Math.round(zoom * 100)}%</button>
      <button disabled={zoom >= 6} onClick={() => changeZoom(zoom * 1.25)} aria-label={t("previewPdfZoomIn")}><Plus /></button>
      <button disabled={!ready} onClick={() => setEditor("rotate")} title={t("previewImageRotate")} aria-label={t("previewImageRotate")}><RotateCw /></button>
      <button disabled={!ready} onClick={() => setEditor("crop")}><Crop />{t("previewImageCrop")}</button>
      <button disabled={!ready} onClick={() => setEditor("arrow")}><Pencil />{t("previewImageEdit")}</button>
    </div>
    <div ref={stage} className="zc-preview-image-stage" tabIndex={0} data-pan={canPan}
      onDoubleClick={toggleFit}
      onPointerDown={e => {
        if (!canPan || !e.isPrimary || e.button !== 0) return;
        const node = e.currentTarget;
        node.setPointerCapture(e.pointerId);
        pan.current = { x:e.clientX, y:e.clientY, left:node.scrollLeft, top:node.scrollTop };
      }}
      onPointerMove={e => {
        const pos = pan.current;
        if (!pos || !e.currentTarget.hasPointerCapture(e.pointerId)) return;
        e.currentTarget.scrollLeft = pos.left + pos.x - e.clientX;
        e.currentTarget.scrollTop = pos.top + pos.y - e.clientY;
      }}
      onLostPointerCapture={() => { pan.current = null; }}
    >
      <div className="zc-preview-image-plane" style={{
        width: ready ? Math.round(pixels.width * zoom) : "100%", height: ready ? Math.round(pixels.height * zoom) : "100%"
      }}>
        <img ref={img} className="zc-preview-image-value" src={url} alt={alt} draggable={false}
          style={ready ? { width: "100%", height: "100%" } : undefined}
          onLoad={event => {
            const image = event.currentTarget;
            setPixels({width:image.naturalWidth, height:image.naturalHeight});
            loaded(url);
            if (document.documentElement.dataset.appearance !== "liquid") return;
            try { stage.current?.style.setProperty("--preview-tint", sampleTint(image)); }
            catch { /* Canvas sampling is optional. */ }
          }} onError={failed} />
      </div>
    </div>
    {editor && img.current && <ImageMarkup source={original} image={img.current} initialTool={editor} close={() => setEditor(null)} t={t} />}
  </>;
}
