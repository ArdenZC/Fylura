import { copyVisiblePages, paintPreviewFrame, paintVideoFrame } from "./previewTurnFrame";
import { copyReadingFrame } from "./previewReadingFrame";
import { captureAudioFrame } from "./AudioStage";
import type { PreviewSiblingDirection } from "./previewSiblingNavigation";
import { previewLayout, type PreviewLayout } from "./previewLayout";
import { useCallback, useLayoutEffect, useRef, useState } from "react";
import type { PreviewExperienceState, PreviewImagePresentationState } from "./previewExperienceController";

// Keep only a bounded, inert visual. Never retain an asset URL, token, player or read lease.
interface LastFrame {
  layout: PreviewLayout;
  kind: "pages" | "video" | "bitmap" | "audio";
  audio?: ReturnType<typeof captureAudioFrame>;
  generation: string;
  key: string;
  title: string;
  position: string;
  host: PreviewExperienceState["host"];
  session: string;
  epoch: number;
}

export function usePreviewTurn(
  state: PreviewExperienceState, image: PreviewImagePresentationState | null, pdf: PreviewImagePresentationState | null
) {
  const pages = useRef<HTMLDivElement>(null);
  const motion = useRef<{ direction: PreviewSiblingDirection; epoch: number; generation: string; session: string } | null>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const [frame, setFrame] = useState<LastFrame | null>(null);
  const [videoEpoch, setVideoEpoch] = useState(-1);
  const epoch = state.frontendEpoch;
  const videoSettled = useCallback(() => setVideoEpoch(previous => Math.max(previous, epoch)), [epoch]);
  const resolving = state.phase === "resolving" || state.phase === "loading";
  const envelope = state.snapshot?.representation;
  const representation = envelope?.representation;
  const family = representation?.family;
  const valid = frame && state.visible && frame.host === state.host && frame.session === state.previewId
    && state.source?.generation === frame.generation && !state.detailsOpen;
  const next = valid && state.source?.key !== frame.key;
  const waitingForVideo = next && state.phase === "content" && representation?.family === "media"
    && representation.mediaType.startsWith("video/") && state.snapshot?.effectiveCapabilities.canPlayback
    && envelope?.capabilities.canPlayback && videoEpoch !== epoch;
  const waiting = state.phase === "content" && (
    (family === "image" && (!image || image === "loading")) ||
    (family === "pdf" && (!pdf || pdf === "loading")) || waitingForVideo
  );
  const holding = next && (resolving || waiting);

  function capture(direction: PreviewSiblingDirection, position = "") {
    const node = canvas.current;
    const card = node?.closest("[data-preview-card]");
    // Stop sound on the input event, even when the next folder page is
    // still loading. The media component releases its resources at unmount.
    const media = card?.querySelector<HTMLMediaElement>(".zc-media audio, .zc-media video");
    media?.pause();
    const source = state.source;
    if (!node || !card || !source || !state.previewId || state.detailsOpen) return;
    motion.current = { direction, epoch: state.frontendEpoch, session: state.previewId, generation: source.generation };
    if (state.phase !== "content" || frame) return;
    const previous = { key: source.key, title: source.displayName, position, host: state.host,
      generation: source.generation, session: state.previewId, epoch: state.frontendEpoch,
      layout: previewLayout(source) };
    const area = card?.querySelector(".zc-quick-preview-content")?.getBoundingClientRect();
    if (!area || !area.width || !area.height) return;
    if (media instanceof HTMLVideoElement) {
      if (paintVideoFrame(node, area, media)) setFrame({ ...previous, kind: "video" });
      return;
    }
    if (media instanceof HTMLAudioElement) {
      const audio = captureAudioFrame(media);
      if (audio) setFrame({ ...previous, kind: "audio", audio });
      return;
    }
    if (pages.current && ((family === "text" && copyVisiblePages(card, area, pages.current))
      || copyReadingFrame(card, area, pages.current))) {
      setFrame({ ...previous, kind: "pages" });
      return;
    }
    const pdfScroll = pdf === "ready" && card.querySelector(".zc-preview-pdf-scroll");
    if (pdfScroll) {
      const visible = pdfScroll.querySelectorAll<HTMLCanvasElement>('[data-preview-pdf-page-state="rendered"] canvas');
      if (paintPreviewFrame(node, area, pdfScroll, visible)) setFrame({ ...previous, kind: "bitmap" });
      return;
    }
    const img = card.querySelector<HTMLImageElement>(".zc-preview-image-value");
    const stage = img?.closest(".zc-preview-image-stage");
    if (img?.complete && img.naturalWidth && image === "ready" && stage && paintPreviewFrame(node, area, stage, [img])) {
      setFrame({ ...previous, kind: "bitmap" });
    }
  }

  // A short directional settle on an accepted sibling only. Never fade to
  // blank, restart on inspector/zoom updates, or delay the next keystroke.
  useLayoutEffect(() => {
    const turn = motion.current;
    if (!turn) return;
    if (!state.visible || state.detailsOpen || state.previewId !== turn.session
      || state.source?.generation !== turn.generation || state.frontendEpoch > turn.epoch + 1) {
      motion.current = null;
      return;
    }
    if (turn.epoch === state.frontendEpoch || resolving || waiting) return;
    motion.current = null;
    // A queued key can land on the next item before this one has painted.
    // Avoid moving an intermediate frame in the opposite direction.
    if (state.phase !== "content" || state.navigationBusy || state.awaitingSibling
      || window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
    const body = canvas.current?.parentElement?.querySelector(".zc-quick-preview-content");
    body?.animate?.([{ translate: (turn.direction === "next" ? 4 : -4) + "px 0" }, { translate: "0 0" }],
      { duration: 115, easing: "ease-out" });
  }, [state, resolving, waiting]);

  useLayoutEffect(() => {
    const node = canvas.current;
    const layer = pages.current;
    if (!frame || !node) return;
    // Never extend the deadline on repeated input, even under slow I/O.
    const timer = window.setTimeout(() => setFrame(null), 350);
    return () => {
      window.clearTimeout(timer);
      node.width = node.height = 0;
      layer?.replaceChildren();
    };
  }, [frame]);

  useLayoutEffect(() => {
    if (!frame) return;
    const waitingForOwner = valid && state.frontendEpoch === frame.epoch && state.source?.key === frame.key
      && state.phase === "content" && (frame.kind !== "bitmap" || image === "ready" || pdf === "ready");
    if (!holding && !waitingForOwner) setFrame(null);
  }, [holding, valid, state.source, state.phase, state.frontendEpoch, frame, image, pdf]);

  return {
    onVideoSettled: waitingForVideo ? videoSettled : undefined,
    capture, canvas, pages, frameKind: holding ? frame.kind : null,
    audioFrame: holding ? frame.audio : undefined,
    previousLayout: holding ? frame.layout : null,
    previousTitle: holding ? frame.title : null,
    previousPosition: holding ? frame.position : ""
  };
}
