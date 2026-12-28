import { Parser } from "htmlparser2";
import { createContext, useContext, createElement, type CSSProperties, type ReactNode } from "react";

// Tokenize as data, never in the webview's document. Only the following
// structural elements, numeric spans and typed styles reach React. No URL,
// source attribute, event handler, class name or raw CSS rule is forwarded.
const tags = new Set(
  "main section article aside header footer nav div span h1 h2 h3 h4 h5 h6 p b strong i em u s del small sub sup pre code kbd blockquote dl dt dd ul ol li br hr figure figcaption table caption colgroup col thead tbody tfoot tr th td address abbr time mark ruby rt rp".split(
    " "
  )
);
const omit = new Set(
  "script style head template noscript frame frameset iframe title meta base link embed object svg math canvas audio video source track input textarea select button".split(
    " "
  )
);
const css = new Set(
  (
    "color background-color font-size font-weight font-style font-family text-align text-decoration text-indent text-transform line-height letter-spacing white-space word-break overflow-wrap vertical-align " +
    "margin margin-top margin-right margin-bottom margin-left padding padding-top padding-right padding-bottom padding-left " +
    "border border-radius border-color border-collapse border-spacing border-width width max-width height max-height " +
    "display flex-direction flex-wrap justify-content align-items gap grid-template-columns list-style-type"
  ).split(" ")
);
const displays = new Set(
  "block inline inline-block none flex inline-flex grid table table-cell table-row list-item".split(" ")
);
function styles(raw: string) {
  const result: Record<string, string> = {};
  for (const rule of raw.slice(0, 4096).split(";").slice(0, 64)) {
    const [key, value, extra] = rule.split(":");
    let name = key.trim().toLowerCase();
    if (name === "background") name = "background-color";
    if (!css.has(name) || !value || extra !== undefined) continue;
    const v = value.trim().replace(/\s*!important$/i, "");
    if (
      !v ||
      v.length > 128 ||
      !/^[\p{L}\d#.,'" %()\-]+$/u.test(v) ||
      /(?:^|[^\w])(?:url|var|env|attr|expression|image|element)\s*\(/i.test(v)
    )
      continue;
    if (v.includes("(") && !/^(?:rgb|hsl)a?\([\d., %]+\)$/i.test(v)) continue;
    if (name === "display" && !displays.has(v)) continue;
    if (name === "grid-template-columns" && !/^(?:\d{1,2}fr\s*){1,8}$/.test(v)) continue;
    if (!/^#[0-9a-f]{3,8}$/i.test(v) && /(^|\s)-\d|\d[eE]\d|\d{5,}/.test(v)) continue;
    result[name.replace(/-([a-z])/g, (_, letter: string) => letter.toUpperCase())] = v;
  }
  return result as CSSProperties;
}
type Element = { tag: string; attrs: Record<string, string>; children: (Element | string)[] };
type Rule = { selectors: string[]; props: CSSProperties };
export const PageImages = createContext<ReadonlyMap<string, string | null>>(new Map());
function Illustration({ token, alt }: { token: string; alt: string }) {
  const url = useContext(PageImages).get(token);
  return url ? <img src={url} alt={alt} /> : <span>{alt}</span>;
}

export function staticPage(source: string, illustrations?: Map<string, string>) {
  const root: Element = { tag: "div", attrs: {}, children: [] };
  const stack = [root],
    rules: Rule[] = [];
  let skipped = 0,
    style = "",
    inStyle = false,
    count = 0,
    partial = false;
  function addRules() {
    // Scan once, including unterminated comments and rules in truncated files.
    let cssText = "",
      cursor = 0;
    while (cursor < style.length) {
      const at = style.indexOf("/*", cursor);
      if (at < 0) {
        cssText += style.slice(cursor);
        break;
      }
      cssText += style.slice(cursor, at);
      const end = style.indexOf("*/", at + 2);
      if (end < 0) break;
      cursor = end + 2;
    }
    for (const rule of cssText.split("}")) {
      const at = rule.lastIndexOf("{");
      if (at <= 0) continue;
      const props = styles(rule.slice(at + 1));
      for (const sel of rule.slice(0, at).split(",")) {
        if (rules.length >= 128) {
          partial = true;
          return;
        }
        const selectors = sel.trim().split(/\s+/);
        if (
          selectors.length <= 4 &&
          selectors.every((s) => /^(?:\*|[a-z][\w-]*|[.#][\w-]+|[a-z][\w-]*\.[\w-]+)$/i.test(s))
        )
          rules.push({ selectors, props });
      }
    }
  }
  function append(text: string) {
    if (!text || (!text.trim() && /^(table|thead|tbody|tfoot|tr|colgroup)$/.test(stack.at(-1)!.tag))) return;
    if (++count > 13000) {
      partial = true;
      return;
    }
    stack.at(-1)!.children.push(text);
  }
  const parser = new Parser({
    onopentag(name, attrs) {
      if (name === "style" && (!skipped || (skipped === 1 && stack.length <= 2))) {
        inStyle = true;
        style = "";
      }
      if (skipped || omit.has(name) || attrs.hidden !== undefined || attrs["aria-hidden"] === "true") {
        skipped++;
        return;
      }
      if (stack.length > 48 || count >= 13000) {
        partial = true;
        skipped++;
        return;
      }

      const node: Element = { tag: name, attrs, children: [] };
      count++;
      stack.at(-1)!.children.push(node);
      stack.push(node);
    },
    ontext(text) {
      if (inStyle) {
        if (style.length < 32768) style += text.slice(0, 32768 - style.length);
      } else if (!skipped) append(text);
    },
    onclosetag(name) {
      if (inStyle && name === "style") {
        addRules();
        inStyle = false;
      }
      if (skipped) skipped--;
      else if (stack.length > 1) stack.pop();
    }
  });
  parser.end(source);
  let work = 750000;
  function matches(node: Element, sel: string) {
    if (sel === "*") return true;
    if (sel.startsWith("#")) return node.attrs.id === sel.slice(1);
    const [name, cls] = sel.split(".");
    return (
      (!name || node.tag === name) && (!cls || node.attrs.class?.slice(0, 256).split(/\s+/).includes(cls))
    );
  }
  function view(node: Element | string, key: number, parents: Element[]): ReactNode {
    if (typeof node === "string") return node;
    const { attrs, tag } = node;
    if (tag === "img") {
      const token = illustrations?.get(attrs.src);
      return token ? <Illustration key={key} token={token} alt={attrs.alt ?? ""} /> : (attrs.alt ?? null);
    }
    const dest = tags.has(tag) ? tag : tag === "body" ? "div" : "span";
    const style: CSSProperties = {};
    if (work <= 0) partial = true;
    else
      for (const { selectors, props } of rules) {
        if (--work < 0) {
          partial = true;
          break;
        }
        if (!matches(node, selectors.at(-1)!)) continue;
        let i = selectors.length - 2;
        for (let j = parents.length - 1; j >= 0 && i >= 0; j--) {
          work--;
          if (matches(parents[j], selectors[i])) i--;
        }
        if (i < 0) Object.assign(style, props);
      }
    if (attrs.style) Object.assign(style, styles(attrs.style));
    if (style.display === "none") return null;
    const props = {
      key,
      style,
      ...(tag === "td" || tag === "th"
        ? {
            colSpan: Math.max(1, Math.min(64, Number.parseInt(attrs.colspan, 10) || 1)),
            rowSpan: Math.max(1, Math.min(256, Number.parseInt(attrs.rowspan, 10) || 1))
          }
        : {})
    };
    if (["br", "hr", "col"].includes(tag)) return createElement(dest, props);
    const next = [...parents, node];
    const children = node.children.map((child, index) => view(child, index, next));
    if (tag === "html") return children;
    return createElement(dest, props, children);
  }
  return { content: view(root, 0, []), partial };
}
