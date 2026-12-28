import { previewLayout, type PreviewLayout } from "./previewLayout";
import { useLayoutEffect, useRef, useState } from "react";
import type { PreviewExperienceState, PreviewImagePresentationState } from "./previewExperienceController";

// Only a brief, inert paint of the visible image or short plain text.
// Never retain markup, asset tokens, playback, controls or a read lease.
interface LastFrame {
  layout: PreviewLayout;
  text: string | null;
  generation: string;
  key: string;
  title: string;
  position: string;
  host: PreviewExperienceState["host"];
  session: string;
  epoch: number;
}

export function usePreviewTurn(state: PreviewExperienceState, image: PreviewImagePresentationState | null) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [frame, setFrame] = useState<LastFrame | null>(null);
  const resolving = state.phase === "resolving" || state.phase === "loading";
  const loadingImage = state.phase === "content"
    && state.snapshot?.representation?.representation.family === "image" && (!image || image === "loading");
  const valid = frame && state.visible && frame.host === state.host && frame.session === state.previewId
    && state.source?.generation === frame.generation && !state.detailsOpen;
  const holding = valid && state.source?.key !== frame.key && (resolving || loadingImage);

  function capture(position = "") {
    const node = canvas.current;
    const card = node?.closest("[data-preview-card]");
    // Stop sound on the input event, even when the next folder page is
    // still loading. The media component releases its resources at unmount.
    card?.querySelector<HTMLMediaElement>(".zc-media audio, .zc-media video")?.pause();
    const source = state.source;
    if (!node || !source || !state.previewId || state.detailsOpen || state.phase !== "content" || frame) return;
    const previous = { key: source.key, title: source.displayName, position, host: state.host,
      generation: source.generation, session: state.previewId, epoch: state.frontendEpoch,
      layout: previewLayout(source) };
    const text = card?.querySelector<HTMLElement>(".zc-preview-text .zc-preview-text-value");
    const area = card?.querySelector(".zc-quick-preview-content")?.getBoundingClientRect();
    if (!area || !area.width || !area.height) return;
    if (text) {
      const value = text.textContent;
      if (value && value.length <= 16384 && !text.childElementCount
        && text.offsetHeight <= area.height - 56 && !card?.querySelector(".zc-preview-reader-tools:not([hidden])")
        && Number(text.parentElement?.style.zoom || 1) === 1) {
        setFrame({ ...previous, text: value });
      }
      return;
    }
    const img = card?.querySelector<HTMLImageElement>(".zc-preview-image-value");
    if (!img?.complete || !img.naturalWidth || image !== "ready") return;
    const stage = img.closest(".zc-preview-image-stage");
    if (!stage) return;

    const clip = stage.getBoundingClientRect();
    const rect = img.getBoundingClientRect();
    const ratio = Math.min(window.devicePixelRatio || 1, 1600 / Math.max(area.width, area.height));
    node.width = Math.ceil(area.width * ratio);
    node.height = Math.ceil(area.height * ratio);
    try {
      const context = node.getContext("2d");
      if (!context) {node.width = node.height = 0; return;}
      context.scale(ratio, ratio);
      context.beginPath();
      context.rect(clip.x - area.x, clip.y - area.y, clip.width, clip.height);
      context.clip();
      context.drawImage(img, rect.x - area.x, rect.y - area.y, rect.width, rect.height);
      setFrame({ ...previous, text: null });
    } catch {
      node.width = node.height = 0;
    }
  }

  useLayoutEffect(() => {
    const node = canvas.current;
    if (!frame || !node) return;
    // Never extend the deadline on repeated input, even under slow I/O.
    const timer = window.setTimeout(() => setFrame(null), 350);
    return () => {
      window.clearTimeout(timer);
      node.width = node.height = 0;
    };
  }, [frame]);

  useLayoutEffect(() => {
    if (!frame) return;
    const waitingForOwner = valid && state.frontendEpoch === frame.epoch && state.source?.key === frame.key
      && state.phase === "content" && (frame.text !== null || image === "ready");
    if (!holding && !waitingForOwner) setFrame(null);
  }, [holding, valid, state.source, state.phase, state.frontendEpoch, frame, image]);

  return {
    capture, canvas, heldText: holding ? frame.text : null,
    previousLayout: holding ? frame.layout : null,
    previousTitle: holding ? frame.title : null,
    previousPosition: holding ? frame.position : ""
  };
}
