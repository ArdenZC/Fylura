import { Music2 } from "lucide-react";

interface Track {
  title: string;
  subtitle: string;
  cover?: string | HTMLCanvasElement;
}

function pixels(source: HTMLCanvasElement, className?: string) {
  return <canvas className={className} width={source.width} height={source.height}
    ref={target => { target?.getContext("2d")?.drawImage(source, 0, 0); }} />;
}

export function AudioStage({ title, subtitle, cover }: Track) {
  return (
    <>
      <div className="zc-media-art">
        {!cover ? <Music2 aria-hidden="true" size={48} />
          : typeof cover === "string" ? <img alt="" src={cover} /> : pixels(cover)}
      </div>
      <strong>{title}</strong>
      <span>{subtitle}</span>
    </>
  );
}

// Keep only the already displayed artwork and labels. Never hold an audio
// element, its source, the cover URL or any of the playback controls.
export function captureAudioFrame(audio: HTMLAudioElement) {
  const stage = audio.closest<HTMLElement>(".zc-media-stage");
  if (!stage || stage.hidden || stage.parentElement?.scrollTop || audio.error) return;
  const height = stage.getBoundingClientRect().height;
  const title = stage.querySelector(":scope > strong")?.textContent;
  const subtitle = stage.querySelector(":scope > span:not([role])")?.textContent;
  if (!height || !title || !subtitle || title.length + subtitle.length > 2048) return;
  const image = stage.querySelector<HTMLImageElement>(".zc-media-art img");
  let cover: HTMLCanvasElement | undefined;
  if (image) {
    if (!image.complete || !image.naturalWidth || !image.naturalHeight || !image.src.startsWith("blob:")) return;
    const scale = Math.min(1, 600 / Math.max(image.naturalWidth, image.naturalHeight));
    cover = document.createElement("canvas");
    cover.width = Math.ceil(image.naturalWidth * scale);
    cover.height = Math.ceil(image.naturalHeight * scale);
    try {
      const ctx = cover.getContext("2d");
      if (!ctx) return;
      ctx.drawImage(image, 0, 0, cover.width, cover.height);
    } catch {
      return;
    }
  }
  return { title, subtitle, height, cover };
}

export function AudioTurnFrame({ frame }: { frame: NonNullable<ReturnType<typeof captureAudioFrame>> }) {
  return (
    <div inert className="zc-preview-turn-frame" aria-hidden="true">
      <div className="zc-media" style={{ gridTemplateRows: frame.height + "px" }}>
        {frame.cover && pixels(frame.cover, "zc-media-atmosphere")}
        <div className="zc-media-stage">
          <AudioStage {...frame} />
        </div>
      </div>
    </div>
  );
}
