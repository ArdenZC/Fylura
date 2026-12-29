import { useRef, useState, type ReactNode } from "react";
import { Parser } from "htmlparser2";

type Frame = { label: string; desc: string; vis: string };

function caption(text: string) {
  if (!text.includes("&")) return text;
  let result = "";
  new Parser({
    ontext(value) {
      result += value;
    }
  }).end(text.replaceAll("<", "&lt;"));
  return result;
}

// Some offline presentations store their diagrams as a JSON frame table.
// Accept only a complete JSON object, never expressions or script callbacks.
function objectLiteral(source: string) {
  const start = /(?:^|[;\n\r])[ \t]*const\s+FRAMES\s*=\s*(?=\{)/.exec(source);
  if (!start) return;
  const at = start.index + start[0].length;
  let depth = 0,
    quoted = false;
  for (let i = at; i < source.length; i++) {
    const ch = source[i];
    if (quoted && ch === "\\") i++;
    else if (ch === '"') quoted = !quoted;
    else if (!quoted && ch === "{") depth++;
    else if (!quoted && ch === "}" && --depth === 0) {
      if (/^\s*(;|$)/.test(source.slice(i + 1))) return source.slice(at, i + 1);
      return;
    }
  }
}

export function frameTable(scripts: string[]) {
  const result = new Map<string, Frame[]>();
  let budget = 128;
  for (const script of scripts) {
    const data = objectLiteral(script);
    if (!data) continue;
    let table: unknown;
    try {
      table = JSON.parse(data);
    } catch {
      continue;
    }
    if (!table || typeof table !== "object" || Array.isArray(table)) continue;
    for (const [id, frames] of Object.entries(table)) {
      if (
        !/^[\w-]{1,64}$/.test(id) ||
        !Array.isArray(frames) ||
        !frames.length ||
        frames.length > Math.min(budget, 32) ||
        !frames.every(
          (f) =>
            f &&
            typeof f.label === "string" &&
            f.label.length <= 128 &&
            typeof f.desc === "string" &&
            f.desc.length <= 1024 &&
            typeof f.vis === "string" &&
            f.vis.length <= 16384
        )
      )
        continue;
      result.set(
        id,
        frames.map(({ label, desc, vis }) => ({ label: caption(label), desc: caption(desc), vis }))
      );
      budget -= frames.length;
    }
  }
  return result;
}

// Keep every diagram in document order. Find in preview can reveal a match
// in another step using the very same scroll container as the buttons.
export function PageFrames({
  steps,
  zh
}: {
  steps: { label: string; desc: string; figure: ReactNode }[];
  zh: boolean;
}) {
  const track = useRef<HTMLDivElement>(null);
  const [index, setIndex] = useState(0);
  const move = (step: number) => {
    const el = track.current;
    if (el) el.scrollLeft = (step * el.scrollWidth) / steps.length;
  };
  return (
    <div className="zc-static-sequence">
      <div
        className="zc-step-track"
        ref={track}
        onScroll={(event) => {
          const el = event.currentTarget;
          if (el.scrollWidth)
            setIndex(
              Math.max(0, Math.min(steps.length - 1, Math.round((el.scrollLeft * steps.length) / el.scrollWidth)))
            );
        }}
      >
        {steps.map((step, i) => (
          <div key={i} className="zc-step">
            <div className="zc-step-figure">{step.figure}</div>
            <div className="zc-step-caption">
              <strong>{step.label}</strong>
              {step.desc}
            </div>
          </div>
        ))}
      </div>
      {steps.length > 1 && (
        <div className="zc-step-buttons">
          <button type="button" aria-disabled={index === 0} onClick={() => index && move(index - 1)}>
            {zh ? "上一步" : "Previous"}
          </button>
          <span aria-live="polite">
            {index + 1} / {steps.length}
          </span>
          <button
            type="button"
            aria-disabled={index === steps.length - 1}
            onClick={() => index < steps.length - 1 && move(index + 1)}
          >
            {zh ? "下一步" : "Next"}
          </button>
        </div>
      )}
    </div>
  );
}
