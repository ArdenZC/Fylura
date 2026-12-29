import type { CSSProperties } from "react";

const css = new Set(
  (
    "color background-color font-size font-weight font-style font-family text-align text-decoration text-indent text-transform line-height letter-spacing white-space word-break overflow-wrap vertical-align " +
    "margin margin-top margin-right margin-bottom margin-left padding padding-top padding-right padding-bottom padding-left " +
    "border border-radius border-color border-collapse border-spacing border-width width max-width height max-height " +
    "display flex flex-direction flex-wrap justify-content align-items align-self min-width min-height gap grid-template-columns list-style-type"
  ).split(" ")
);
const displays = new Set(
  "block inline inline-block none flex inline-flex grid table table-cell table-row list-item".split(" ")
);
function styles(raw: string, palette: Map<string, string>) {
  const result: Record<string, string> = {};
  for (const rule of raw.slice(0, 4096).split(";").slice(0, 64)) {
    const [key, value, extra] = rule.split(":");
    let name = key.trim().toLowerCase();
    if (name === "background") name = "background-color";
    if (!css.has(name) || !value || extra !== undefined) continue;
    if (value.length > 160) continue;
    // Only substitute prevalidated local colors, never pass var() to the host.
    let v = value
      .trim()
      .replace(/\s*!important$/i, "")
      .replace(/var\(\s*(--[\w-]+)\s*\)/g, (token, key) => palette.get(key) ?? token);
    if (name === "grid-template-columns") {
      const repeated = /^repeat\(\s*([1-8])\s*,\s*1fr\s*\)$/.exec(v);
      if (repeated) v = Array(Number(repeated[1])).fill("1fr").join(" ");
      const cols = v.split(/\s+/);
      if (cols.length > 8 || cols.some((n) => !/^(?:\d{1,2}(?:\.\d{1,3})?|\.\d{1,3})fr$/.test(n))) continue;
    }
    if (
      !v ||
      v.length > 128 ||
      !/^[\p{L}\d#.,'" %()\-]+$/u.test(v) ||
      /(?:^|[^\w])(?:url|var|env|attr|expression|image|element)\s*\(/i.test(v)
    )
      continue;
    if (v.includes("(") && !/^(?:rgb|hsl)a?\([\d., %]+\)$/i.test(v)) continue;
    if (name === "display" && !displays.has(v)) continue;
    if (/(^|\s)-\d|\d[eE]\d|\d{5,}/.test(v.replace(/#[\da-f]{3,8}\b/gi, ""))) continue;
    result[name.replace(/-([a-z])/g, (_, letter: string) => letter.toUpperCase())] = v;
  }
  return result as CSSProperties;
}

export type PageElement = { tag: string; attrs: Record<string, string>; children: (PageElement | string)[] };
type Rule = { parts: string[]; props: CSSProperties; weight: number; order: number };

// Drop at-rules (including print styles) and comments in a single pass.
// A truncated stylesheet cannot consume the remaining HTML.
function* blocks(input: string) {
  let start = 0,
    depth = 0,
    selector = "",
    nested = false;
  for (let i = 0; i < input.length; i++) {
    if (input[i] === "/" && input[i + 1] === "*") {
      const end = input.indexOf("*/", i + 2);
      if (end < 0) return;
      i = end + 1;
      if (!depth) start = i + 1;
    } else if (input[i] === "{") {
      if (!depth) {
        selector = input.slice(start, i).trim();
        start = i + 1;
        nested = false;
      } else nested = true;
      depth++;
    } else if (depth && input[i] === "}") {
      if (!--depth) {
        if (!nested && selector && !selector.startsWith("@")) {
          yield [selector, input.slice(start, i)] as const;
        }
        start = i + 1;
      }
    } else if (!depth && input[i] === ";") start = i + 1;
  }
}

export function pageStyles(sheets: string[]) {
  const palette = new Map<string, string>();
  const index = new Map<string, Rule[]>();
  const classes = new WeakMap<PageElement, string[]>();
  let order = 0,
    work = 750000,
    limited = false;
  const classNames = (node: PageElement) => {
    if (!classes.has(node)) classes.set(node, node.attrs.class?.slice(0, 256).split(/\s+/).filter(Boolean) ?? []);
    return classes.get(node)!;
  };
  for (const sheet of sheets) {
    for (const [selector, text] of blocks(sheet)) {
      if (selector === ":root") {
        for (const pair of text.slice(0, 4096).split(";")) {
          const match = /^\s*(--[\w-]{1,64})\s*:\s*(#[\da-f]{3,8}|var\((--[\w-]+)\))\s*$/i.exec(pair);
          if (!match || palette.size >= 64) continue;
          const color = match[3] ? palette.get(match[3]) : match[2];
          if (color) palette.set(match[1], color);
        }
        continue;
      }
      const props = styles(text, palette);
      if (!Object.keys(props).length) continue;
      for (const sel of selector.split(",")) {
        if (order >= 2048) {
          limited = true;
          break;
        }
        if (sel.length > 160) continue;
        const parts = sel.trim().replace(/>/g, " > ").split(/\s+/);
        if (
          parts.length > 7 ||
          parts[0] === ">" ||
          parts.at(-1) === ">" ||
          parts.some((s) => !/^(?:\*|>|#[\w-]+|[a-z][\w-]*|(?:[a-z][\w-]*)?(?:\.[\w-]+){1,3})$/i.test(s))
        )
          continue;
        const target = parts.at(-1)!;
        const key = target.match(/\.[\w-]+/)?.[0] ?? target;
        const weight = parts.reduce(
          (sum, s) =>
            sum + (s.startsWith("#") ? 100 : (s.match(/\./g)?.length ?? 0) * 10 + Number(/^[a-z]/i.test(s))),
          0
        );
        if (!index.has(key)) index.set(key, []);
        index.get(key)!.push({ parts, props, weight, order: order++ });
      }
    }
  }

  function matches(node: PageElement, sel: string) {
    if (sel === "*") return true;
    if (sel.startsWith("#")) return node.attrs.id === sel.slice(1);
    const [name, ...names] = sel.split(".");
    return (!name || node.tag === name) && names.every((n) => classNames(node).includes(n));
  }

  // Index by the rightmost class/tag. Rules for unrelated elements do not
  // multiply the work per node or use up the text/structure budget.
  function styleFor(node: PageElement, parents: PageElement[]) {
    const style: CSSProperties = {};
    if (work > 0) {
      const keys = new Set(["*", node.tag, ...classNames(node).map((n) => "." + n)]);
      if (node.attrs.id && node.attrs.id.length <= 160) keys.add("#" + node.attrs.id);
      const candidates = [...keys].flatMap((key) => index.get(key) ?? []);
      candidates.sort((a, b) => a.weight - b.weight || a.order - b.order);
      for (const { parts, props } of candidates) {
        if (--work < 0) break;
        if (!matches(node, parts.at(-1)!)) continue;
        let i = parts.length - 2;
        for (let j = parents.length - 1; j >= 0 && i >= 0 && --work >= 0; j--) {
          const direct = parts[i] === ">";
          if (direct) i--;
          if (i >= 0 && matches(parents[j], parts[i])) i--;
          else if (direct) break;
        }
        if (i < 0) Object.assign(style, props);
      }
    }
    if (work <= 0) limited = true;
    if (node.attrs.style) Object.assign(style, styles(node.attrs.style, palette));
    return style;
  }
  return {
    styleFor,
    classNames,
    get limited() {
      return limited;
    }
  };
}
