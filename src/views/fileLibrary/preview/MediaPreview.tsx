import { OpenCurrentPreview } from "./PreviewOpenExternal";
import { Music2 } from "lucide-react";
import { MediaControls } from "./MediaControls";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Translator } from "../../../types/ui";
import {
  CHUNK,
  compatibleWave,
  mediaBlob,
  previewStreamUrl,
  waveform,
  type Media,
  type RequestAsset
} from "./mediaSource";
import "./mediaPreview.css";

interface Props {
  previewId: string;
  requestId: string;
  sourceVersion: string;
  media: Media;
  title: string;
  request: RequestAsset;
  t: Translator;
}

export function MediaPreview({ media, title, previewId, requestId, sourceVersion, request, t }: Props) {
  const host = useRef<HTMLDivElement>(null);
  const player = useRef<HTMLMediaElement | null>(null);
  const video = media.mediaType.startsWith("video/");
  const attach = useCallback((node: HTMLMediaElement | null) => {
    player.current = node;
  }, []);
  const [cover, setCover] = useState("");
  const [wave, setWave] = useState("");
  const [duration, setDuration] = useState(0);
  const [position, setPosition] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [waiting, setWaiting] = useState(true);
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    if (!waiting) {
      setSlow(false);
      return;
    }
    const timer = window.setTimeout(() => setSlow(true), 180);
    return () => window.clearTimeout(timer);
  }, [waiting]);
  const [rotation, setRotation] = useState(0);
  const [full, setFull] = useState(false);
  const [notice, setNotice] = useState("");
  const [error, setError] = useState<"previewMediaUnavailable" | "previewMediaUnsupported" | "previewMediaLargeUnsupported" | "previewMediaTimeout" | null>(null);
  const { assetToken, lengthBytes, mediaType, tags } = media;

  useLayoutEffect(() => {
    const el = player.current;
    if (!el) return;
    const binding = { previewId, requestId, sourceVersion, assetToken };
    const abort = new AbortController();
    const { signal } = abort;
    let url = "";
    let artwork = "";
    let small: Blob | undefined;
    const readMedia = () => mediaBlob(
      { family: "media", lengthBytes, mediaType, assetToken }, binding, request, signal
    );
    let lease: number | undefined;
    let checking = false;
    let startup: number | undefined;
    const setSource = (src: string) => {
      window.clearTimeout(startup);
      // Some embedded decoders stay at HAVE_NOTHING indefinitely for an
      // unsupported container. Bound startup without timing out paused media.
      startup = window.setTimeout(
        () => {
          if (!signal.aborted && !el.readyState) failed("timeout");
        },
        lengthBytes <= 16 * CHUNK ? 4500 : 15000
      );
      el.src = src;
    };
    let triedStream = false;
    let triedBlob = false;
    let repacked = false;
    let converting = false;
    let pcmRequested = false;
    const fail = () => {
      if (signal.aborted) return;
      window.clearInterval(lease);
      window.clearTimeout(startup);
      el.pause();
      setError("previewMediaUnavailable");
    };
    const inline = async () => {
      triedBlob = true;
      small = await readMedia();
      if (signal.aborted) return;
      url = URL.createObjectURL(small);
      setSource(url);
    };
    const stream = (pcm = false) => {
      triedStream = true;
      setSource(previewStreamUrl(binding, pcm));
      // Keep a paused stream usable while the preview is open. The same
      // one-byte gate re-checks access, current identity and idle expiry.
      lease = window.setInterval(() => {
        if (checking || signal.aborted) return;
        checking = true;
        void request({ ...binding, offsetBytes: 0, maxBytes: 1 })
          .catch(fail)
          .finally(() => {
            checking = false;
          });
      }, 20000);
    };
    const failed = (cause?: Event | "timeout") => {
      if (signal.aborted || converting) return;
      window.clearInterval(lease);
      window.clearTimeout(startup);
      // Some WebKit decoders accept a typed range response but reject
      // the same media via blob URL. Try each transport at most once.
      if (!triedStream) {
        try {
          stream();
          return;
        } catch {
          // Non-native hosts may not have a protocol handler.
        }
      }
      if (
        !video &&
        !pcmRequested &&
        lengthBytes <= 16 * CHUNK &&
        ["audio/flac", "audio/ogg", "audio/mp4", "audio/webm", "audio/aac", "audio/wav"].includes(mediaType)
      ) {
        pcmRequested = true;
        try {
          stream(true);
          return;
        } catch {
          /* Web-only hosts may have no native protocol. */
        }
      }
      if (!triedBlob && lengthBytes <= 16 * CHUNK) {
        void inline().catch(fail);
      } else if (
        !repacked &&
        small &&
        [
          "video/x-msvideo",
          "video/x-matroska",
          "video/quicktime",
          "video/webm",
          "audio/flac",
          "audio/ogg",
          "audio/wav",
          "audio/mp4",
          "audio/webm",
          "audio/aac"
        ].includes(mediaType)
      ) {
        repacked = true;
        converting = true;
        const input = small;
        const pcm = () => compatibleWave(binding, request, signal);
        const converted = video
          ? import("./mediaRemux").then(({ remux }) => remux(input, signal, pcm))
          : pcm().then((bytes) => new Blob([bytes], { type: "audio/wav" }));
        void converted
          .then((result) => {
            if (signal.aborted) return;
            converting = false;
            if (url) URL.revokeObjectURL(url);
            if (!video) small = result;
            url = URL.createObjectURL(result);
            setSource(url);
          })
          .catch(() => {
            if (!signal.aborted) setError("previewMediaUnsupported");
          });
      } else {
        el.pause();
        setError(cause === "timeout" ? "previewMediaTimeout"
          : el.error?.code === 2 ? "previewMediaUnavailable"
          : lengthBytes > 16 * CHUNK ? "previewMediaLargeUnsupported" : "previewMediaUnsupported");
      }
    };
    // Browsing past a track must not pull its entire contents just to draw
    // a waveform. Reuse inline data or defer that bounded work until play.
    let drawing = false;
    const drawWave = () => {
      if (drawing || video || signal.aborted || typeof OfflineAudioContext !== "function"
        || !(el.duration > 0 && el.duration <= 600) || (!small && lengthBytes > 8 * CHUNK)) return;
      drawing = true;
      void (small ? Promise.resolve(small) : readMedia())
        .then((blob) => signal.aborted ? "" : waveform(blob, el.duration, signal))
        .then((path) => { if (!signal.aborted) setWave(path); })
        .catch(() => undefined)
        .finally(() => { drawing = false; });
    };
    const metadata = () => {
      window.clearTimeout(startup);
      setWaiting(false);
      if (small) drawWave();
    };
    const onPlaying = () => { if (!small) drawWave(); };
    const onFull = () => setFull(document.fullscreenElement === host.current);
    document.addEventListener("fullscreenchange", onFull);
    el.addEventListener("error", failed);
    el.addEventListener("loadedmetadata", metadata);
    el.addEventListener("playing", onPlaying, { once: true });
    if (lengthBytes <= CHUNK) {
      void inline().catch(fail);
    } else {
      try {
        stream();
      } catch {
        failed();
      }
    }
    if (tags?.artwork && tags.artworkMime) {
      void request({ ...binding, assetToken: tags.artwork })
        .then(({ bytes, mediaType: mime }) => {
          if (signal.aborted || mime !== tags.artworkMime || !["image/png", "image/jpeg"].includes(mime))
            return;
          artwork = URL.createObjectURL(new Blob([Uint8Array.from(bytes)], { type: mime }));
          setCover(artwork);
        })
        .catch(() => undefined);
    }
    return () => {
      abort.abort();
      window.clearInterval(lease);
      window.clearTimeout(startup);
      document.removeEventListener("fullscreenchange", onFull);
      el.removeEventListener("error", failed);
      el.removeEventListener("loadedmetadata", metadata);
      el.removeEventListener("playing", onPlaying);
      el.pause();
      el.removeAttribute("src");
      el.load();
      if (url) URL.revokeObjectURL(url);
      if (artwork) URL.revokeObjectURL(artwork);
    };
  }, [
    previewId,
    requestId,
    sourceVersion,
    assetToken,
    mediaType,
    lengthBytes,
    video,
    tags?.artwork,
    tags?.artworkMime,
    request
  ]);

  function toggle() {
    const el = player.current;
    if (!el || error) return;
    if (!el.paused) el.pause();
    else
      void el.play().catch((e) => {
        // The media error event owns container fallback and may already have
        // started a retry before this play promise is rejected.
        if (e.name !== "AbortError" && e.name !== "NotSupportedError" && el === player.current) {
          setError("previewMediaUnsupported");
        }
      });
  }
  function seek(value: number) {
    const el = player.current;
    if (!el || !duration) return;
    el.currentTime = Math.min(duration, Math.max(0, value));
    setPosition(el.currentTime);
  }
  const events = {
    onPlay: () => setPlaying(true),
    onPause: () => setPlaying(false),
    onWaiting: () => setWaiting(true),
    onPlaying: () => setWaiting(false),
    onCanPlay: () => setWaiting(false),
    onDurationChange: () => {
      const seconds = player.current?.duration ?? 0;
      setDuration(Number.isFinite(seconds) ? seconds : 0);
    },
    onTimeUpdate: () => setPosition(player.current?.currentTime ?? 0)
  };
  return (
    <div className="zc-media" ref={host} data-preview-media={video ? "video" : "audio"}>
      {!video && cover && !error && (
        <img alt="" aria-hidden="true" className="zc-media-atmosphere" src={cover} />
      )}
      <div className="zc-media-stage" hidden={!!error}>
        {video ? (
          <video
            ref={attach}
            {...events}
            playsInline
            preload="metadata"
            style={{
              transform: "rotate(" + rotation + "deg)",
              width: rotation % 180 ? "100cqh" : "100%",
              height: rotation % 180 ? "100cqw" : "100%"
            }}
            aria-label={title}
            onClick={toggle}
          />
        ) : (
          <>
            <audio ref={attach} {...events} preload="metadata" aria-label={title} />
            <div className="zc-media-art">
              {cover ? <img alt="" src={cover} /> : <Music2 aria-hidden="true" size={48} />}
            </div>
            <strong>{tags?.title || title}</strong>
            <span>
              {[tags?.artist, tags?.album].filter(Boolean).join(" · ") ||
                mediaType.split("/")[1].toUpperCase()}
            </span>
          </>
        )}
        {waiting && slow ? (
          <span role="status" className="zc-media-wait">
            {t("previewMediaLoading")}
          </span>
        ) : null}
      </div>
      {error ? (
        <div className="zc-media-alert">
          <span role="alert">{t(error)}</span>
          {error !== "previewMediaUnavailable" && <OpenCurrentPreview />}
        </div>
      ) : null}
      {!error && (
        <MediaControls
          player={player}
          video={video}
          full={full}
          playing={playing}
          duration={duration}
          position={position}
          wave={wave}
          t={t}
          seek={seek}
          toggle={toggle}
          rotate={() => setRotation((value) => (value + 90) % 360)}
          toggleFull={() => {
            setNotice("");
            const op = full ? document.exitFullscreen?.() : host.current?.requestFullscreen?.();
            if (!op) setNotice(t("previewMediaNoFull"));
            else void op.catch(() => setNotice(t("previewMediaNoFull")));
          }}
        />
      )}
      {notice && (
        <span className="zc-media-notice" role="status">
          {notice}
        </span>
      )}
    </div>
  );
}
