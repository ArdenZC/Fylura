import type { CSSProperties } from "react";
import type { OfficeNode as N } from "../../../../types/fileWorkspace";
import { child, num } from "./parts";
import { enabled, fontName, gradient } from "./officeColors";

export const emu = (s?: string, fallback = 0) => num(s, fallback * 9525, -1e8, 1e8) / 9525;
export type DrawingColor = (node?: N) => string | undefined;
export function slideText(draw: DrawingColor) {
  function runStyle(props?: N, scale = 1): CSSProperties {
    if (!props) return {};
    const a = props?.a,
      style: CSSProperties = {};
    const latin = fontName(child(props, "latin")?.a?.typeface),
      east = fontName(child(props, "ea")?.a?.typeface);
    if (latin || east)
      style.fontFamily = [latin, east, '"Microsoft YaHei"', '"PingFang SC"', "sans-serif"].filter(Boolean).join(",");
    const shift = num(a?.baseline, 0, -100000, 100000);
    if (a?.sz) style.fontSize = (num(a.sz, 1800, 300, 28000) / 75) * scale * (shift ? 0.7 : 1);
    else if (shift) style.fontSize = ".7em";
    if (shift) style.verticalAlign = shift / 70000 + "em";
    if (a?.spc) style.letterSpacing = num(a.spc, 0, -500, 5000) / 100 + "pt";
    if (a?.b) style.fontWeight = enabled(a.b) ? 700 : 400;
    if (a?.i) style.fontStyle = enabled(a.i) ? "italic" : "normal";
    if (a?.u) style.textDecoration = a.u === "none" ? "none" : "underline";
    const ramp = child(props, "gradFill");
    const color = draw(child(props, "solidFill")) ?? draw(child(ramp, "gs"));
    if (color) style.color = color;
    // Some themes express a solid text color as two identical gradient
    // stops. Keep that ink as a fallback, including in high contrast.
    if (ramp && ramp.c?.some(n => n.k === "gs" && draw(n) !== color)) {
      style.backgroundImage = gradient(props, draw);
    }
    const line = child(props, "ln");
    const stroke = draw(child(line, "solidFill"));
    if (stroke) {
      style.WebkitTextStroke = Math.min(8, emu(line?.a?.w, 1)) + "px " + stroke;
      if (child(props, "noFill")) style.color = "transparent";
    }
    return style;
  }
  function spacing(n?: N) {
    const pct = child(n, "spcPct")?.a?.val,
      pt = child(n, "spcPts")?.a?.val;
    if (pt) return num(pt, 0, 0, 72000) / 75 + "px";
    if (pct) return num(pct, 100000, 0, 500000) / 100000 + "em";
  }
  // Resolve level defaults from master, layout placeholder, and local list
  // before applying paragraph and run overrides. No template strings are rendered.
  return function paragraphs(body?: N, defaults: (N | undefined)[] = []) {
    const list = child(body, "lstStyle");
    const bodyPr = child(body, "bodyPr");
    const scale = num(child(bodyPr, "normAutofit")?.a?.fontScale, 100000, 10000, 100000) / 100000;
    const numbers: number[] = [];
    return body?.c
      ?.filter((n) => n.k === "p")
      .map((p, index) => {
        const local = child(p, "pPr");
        const depth = Math.trunc(num(local?.a?.lvl, 0, 0, 8));
        const key = "lvl" + (depth + 1) + "pPr";
        const cascade = [...defaults, list]
          .map((src) => child(src, key))
          .concat(local)
          .filter((v): v is N => !!v);
        const props = Object.assign({}, ...cascade.map((n) => n.a)) as Record<string, string>;
        const style: CSSProperties = {};
        let bullet: string | undefined;
        let counter: N | undefined;
        for (const level of cascade) {
          Object.assign(style, runStyle(child(level, "defRPr"), scale));
          if (child(level, "buNone") || child(level, "buChar") || child(level, "buAutoNum")) {
            counter = child(level, "buAutoNum");
            bullet = child(level, "buChar")?.a?.char?.slice(0, 6);
            // Legacy symbol fonts often encode bullets as control or
            // private-use characters, which render as missing glyphs.
            if (bullet && /[\u0000-\u001f\u007f-\u009f\ue000-\uf8ff]/u.test(bullet)) bullet = "•";
          }
          const before = spacing(child(level, "spcBef")),
            after = spacing(child(level, "spcAft")),
            line = spacing(child(level, "lnSpc"));
          if (before && index) style.marginTop = before;
          if (after) style.marginBottom = after;
          if (line) style.lineHeight = line.endsWith("em") ? Number.parseFloat(line) : line;
        }
        // A larger master font would otherwise leave an invisible tall
        // line box even when every run specifies its own smaller size.
        const runs = p.c?.filter(run => {
          if (run.k === "br" || run.k === "t") return true;
          if (run.k !== "r") return false;
          const props = child(run, "rPr");
          // Explicit no-fill labels on backing shapes are not visible
          // captions. A separate text box may sit over the same area.
          return !child(props, "noFill") || !!draw(child(child(props, "ln"), "solidFill"));
        }) ?? [];
        const hasText = runs.some(r => (r.t ?? child(r, "t")?.t)?.trim());
        const sizes = runs
          .filter(r => r.k !== "br")
          .map(r => num(child(r, "rPr")?.a?.sz, 0, 0, 28000));
        if (sizes?.length && sizes.every((size) => size >= 300))
          style.fontSize = (sizes.reduce((max, v) => Math.max(max, v), 0) / 75) * scale;
        if (counter && hasText) {
          numbers.length = depth + 1;
          const value =
            numbers[depth] === undefined ? Math.trunc(num(counter.a?.startAt, 1, 1, 32767)) : numbers[depth] + 1;
          numbers[depth] = value;
          const kind = counter.a?.type ?? "arabicPeriod";
          const base = kind.startsWith("alpha")
            ? String.fromCharCode((kind.includes("Uc") ? 65 : 97) + ((value - 1) % 26))
            : String(value);
          bullet = kind.endsWith("ParenBoth")
            ? "(" + base + ")"
            : base + (kind.endsWith("ParenR") ? ")" : kind.endsWith("Plain") ? "" : ".");
        } else if (hasText) numbers.length = Math.min(numbers.length, depth);
        if (enabled(props.rtl)) style.direction = "rtl";
        if (bodyPr?.a?.wrap === "none") style.whiteSpace = "pre";
        style.textAlign =
          props.algn === "ctr"
            ? "center"
            : props.algn === "r"
              ? "right"
              : props.algn === "just"
                ? "justify"
                : "left";
        style.paddingLeft = Math.max(0, emu(props.marL));
        style.paddingRight = Math.max(0, emu(props.marR));
        style.textIndent = emu(props.indent);
        return (
          <p key={index} style={style} className={style.backgroundImage ? "zc-slide-gradient-text" : undefined}>
            {hasText && bullet && (
              <span className="zc-slide-bullet" style={{ minWidth: Math.max(0, -emu(props.indent)) }}>
                {bullet}
              </span>
            )}
            {runs.map((run, i) => {
              if (run.k === "br") return <br key={i} />;
              const value = run.t ?? child(run, "t")?.t;
              const overrides = child(run, "rPr");
              if (!overrides && runs.length === 1) return value;
              const ink = runStyle(overrides, scale);
              return (
                <span key={i} style={ink} className={ink.backgroundImage ? "zc-slide-gradient-text" : undefined}>
                  {value}
                </span>
              );
            })}
            {!runs.length && <br />}
          </p>
        );
      });
  };
}
