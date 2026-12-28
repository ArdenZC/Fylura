import { useLayoutEffect, useRef, useState } from "react";
import type { PreviewExperienceState, PreviewImagePresentationState } from "./previewExperienceController";

// Only a short, non-interactive paint of the pixels already visible when the
// user requested a sibling. No asset token, URL, hidden image or read lease.
interface LastFrame {
  generation: string;
  key: string;
  title: string;
  position: string;
  host: PreviewExperienceState["host"];
  session: string;
  epoch: number;
}

export function useImageTurn(state: PreviewExperienceState, image: PreviewImagePresentationState | null) {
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
    const img = card?.querySelector<HTMLImageElement>(".zc-preview-image-value");
    const source = state.source;
    if (!node || !source || !state.previewId || !img?.complete || !img.naturalWidth
      || state.detailsOpen || state.phase !== "content" || image !== "ready" || frame) return;
    const stage = img.closest(".zc-preview-image-stage");
    const area = card?.querySelector(".zc-quick-preview-content")?.getBoundingClientRect();
    if (!stage || !area || !area.width || !area.height) return;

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
      setFrame({ key: source.key, title: source.displayName, position, host: state.host,
        generation: source.generation, session: state.previewId, epoch: state.frontendEpoch });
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
      && state.phase === "content" && image === "ready";
    if (!holding && !waitingForOwner) setFrame(null);
  }, [holding, valid, state.source, state.phase, state.frontendEpoch, frame, image]);

  return { capture, canvas, previousTitle: holding ? frame.title : null, previousPosition: holding ? frame.position : "" };
}
