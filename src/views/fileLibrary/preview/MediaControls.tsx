import {
  ChevronDown,
  Maximize,
  Minimize,
  Pause,
  Play,
  RotateCw,
  Volume1,
  Volume2,
  VolumeX
} from "lucide-react";
import { useState, type ReactNode, type RefObject } from "react";
import type { Translator } from "../../../types/ui";

function time(seconds: number) {
  const n = Number.isFinite(seconds) ? Math.max(0, Math.floor(seconds)) : 0;
  const part = (value: number) => String(value).padStart(2, "0");
  const minutes = Math.floor(n / 60);
  return (
    (minutes >= 60 ? Math.floor(minutes / 60) + ":" + part(minutes % 60) : String(minutes)) +
    ":" +
    part(n % 60)
  );
}

// Native inputs retain their keyboard, pointer and screen reader behavior.
// Both rails use the same geometry, including the endpoints at 0 and 100%.
function MediaSlider({
  label,
  value,
  max,
  step,
  description,
  wave,
  change
}: {
  label: string;
  value: number;
  max: number;
  step: number;
  description: string;
  wave?: string;
  change: (value: number) => void;
}) {
  const bounded = Math.min(max, Math.max(0, value));
  const progress = (max ? (100 * bounded) / max : 0) + "%";
  return (
    <div className="zc-media-slider">
      <input
        type="range"
        aria-label={label}
        aria-valuetext={description}
        min={0}
        max={max || 1}
        step={step}
        disabled={!max}
        value={bounded}
        onChange={(e) => change(e.currentTarget.valueAsNumber)}
      />
      {wave && (
        <svg className="zc-media-wave" aria-hidden="true" viewBox="0 0 359 48" preserveAspectRatio="none">
          <polygon points={wave} />
          <polygon points={wave} style={{ clipPath: "inset(0 calc(100% - " + progress + ") 0 0)" }} />
        </svg>
      )}
      <span aria-hidden="true" className="zc-media-rail">
        <span className="zc-media-level" style={{ width: progress }} />
        <span className="zc-media-knob" style={{ left: progress }} />
      </span>
    </div>
  );
}

function SkipTen({ back = false }: { back?: boolean }) {
  return (
    <svg aria-hidden="true" width="23" height="23" viewBox="0 0 24 24" fill="none">
      <path
        transform={back ? "translate(24 0) scale(-1 1)" : undefined}
        d="M17 2.6 20 6l-3.6 2.6M19.8 6A9.1 9.1 0 1 0 21 12"
        stroke="currentColor"
        strokeWidth="1.65"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <text x="11.7" y="15.5" textAnchor="middle" fill="currentColor" fontSize="9" fontWeight="650">
        10
      </text>
    </svg>
  );
}

interface Props {
  player: RefObject<HTMLMediaElement | null>;
  video: boolean;
  full: boolean;
  playing: boolean;
  duration: number;
  position: number;
  wave: string;
  t: Translator;
  seek: (seconds: number) => void;
  toggle: () => void;
  rotate: () => void;
  toggleFull: () => void;
}

export function MediaControls({
  player,
  video,
  full,
  playing,
  duration,
  position,
  wave,
  t,
  seek,
  toggle,
  rotate,
  toggleFull
}: Props) {
  const [volume, setVolume] = useState(1);
  const [muted, setMuted] = useState(false);
  const [rate, setRate] = useState(1);
  const silent = muted || volume === 0;
  const Speaker = silent ? VolumeX : volume < 0.5 ? Volume1 : Volume2;
  const Action = playing ? Pause : Play;
  const Expand = full ? Minimize : Maximize;
  const playLabel = t(playing ? "previewMediaPause" : "previewMediaPlay");

  function adjustVolume(value: number, mute: boolean) {
    const el = player.current;
    if (!el) return;
    el.volume = value;
    el.muted = mute;
    setVolume(value);
    setMuted(mute);
  }
  const button = (label: string, icon: ReactNode, action: () => void, disabled = false) => (
    <button type="button" title={label} aria-label={label} onClick={action} disabled={disabled}>
      {icon}
    </button>
  );

  return (
    <div className="zc-media-deck">
      <div className="zc-media-timeline">
        <time>{time(position)}</time>
        <MediaSlider
          label={t("previewMediaSeek")}
          value={position}
          max={duration}
          step={0.01}
          description={time(position)}
          wave={wave}
          change={seek}
        />
        <time>{time(duration)}</time>
      </div>
      <div className="zc-media-actions">
        <div className="zc-media-volume">
          {button(
            t(silent ? "previewMediaUnmute" : "previewMediaMute"),
            <Speaker size={18} aria-hidden="true" />,
            () => adjustVolume(volume || 1, !silent)
          )}
          <MediaSlider
            label={t("previewMediaVolume")}
            value={silent ? 0 : volume}
            max={1}
            step={0.01}
            description={Math.round((silent ? 0 : volume) * 100) + "%"}
            change={(value) => adjustVolume(value, false)}
          />
        </div>
        <div className="zc-media-transport">
          {button(t("previewMediaBack"), <SkipTen back />, () => seek(position - 10), !duration)}
          <button
            className="zc-media-play"
            type="button"
            aria-label={playLabel}
            title={playLabel}
            onClick={toggle}
          >
            <Action aria-hidden="true" size={19} fill="currentColor" strokeWidth={1.4} />
          </button>
          {button(t("previewMediaForward"), <SkipTen />, () => seek(position + 10), !duration)}
        </div>
        <div className="zc-media-options">
          <label className="zc-media-speed" title={t("previewMediaSpeed")}>
            <span aria-hidden="true">{rate}×</span>
            <ChevronDown aria-hidden="true" size={13} />
            <select
              aria-label={t("previewMediaSpeed")}
              value={rate}
              onChange={(e) => {
                const next = Number(e.currentTarget.value);
                if (player.current) player.current.playbackRate = next;
                setRate(next);
              }}
            >
              {[0.5, 0.75, 1, 1.25, 1.5, 2].map((n) => (
                <option key={n} value={n}>
                  {n}×
                </option>
              ))}
            </select>
          </label>
          {video && button(t("previewMediaRotate"), <RotateCw size={17} aria-hidden="true" />, rotate)}
          {video &&
            button(
              t(full ? "previewMediaExit" : "previewMediaFull"),
              <Expand size={17} aria-hidden="true" />,
              toggleFull
            )}
        </div>
      </div>
    </div>
  );
}
