import { Parser } from "htmlparser2";
import { pageStyles, type PageElement as Element } from "./pageStyles";
import { frameTable, PageFrames } from "./pageFrames";
import { staticIllustration } from "./staticIllustration";
import { createContext, useContext, createElement, type CSSProperties, type ReactNode } from "react";

// Tokenize as data, never in the webview's document. Only the following
// structural elements, numeric spans and typed styles reach React. No URL,
// source attribute, event handler, class name or raw CSS rule is forwarded.
const tags = new Set(
  "main section article aside header footer nav div span details summary h1 h2 h3 h4 h5 h6 p b strong i em u s del small sub sup pre code kbd blockquote dl dt dd ul ol li br hr figure figcaption table caption colgroup col thead tbody tfoot tr th td address abbr time mark ruby rt rp".split(
    " "
  )
);
const omit = new Set(
  "script style head template noscript frame frameset iframe title meta base link embed object math canvas audio video source track input textarea select button".split(
    " "
  )
);
export const PageImages = createContext<ReadonlyMap<string, string | null>>(new Map());
function Illustration({ token, alt }: { token: string; alt: string }) {
  const url = useContext(PageImages).get(token);
  return url ? <img src={url} alt={alt} /> : <span>{alt}</span>;
}

export function staticPage(source: string, illustrations?: Map<string, string>, zh = false) {
  const root: Element = { tag: "div", attrs: {}, children: [] };
  const scripts: string[] = [];
  const sheets: string[] = [];
  let count = 0,
    partial = false,
    scriptBudget = 128 * 1024;
  let styleBudget = 128 * 1024,
    styleLimited = false;
  function parse(parent: Element, source: string) {
    const fragment = parent !== root;
    const stack = [parent];
    let skipped = 0,
      inHead = false,
      inStyle = false,
      inScript = false;
    const parser = new Parser({
      onopentag(name, attrs) {
        if (name === "head" && !skipped) inHead = true;
        if (
          !fragment &&
          name === "script" &&
          (!skipped || (skipped === 1 && inHead)) &&
          !attrs.src &&
          attrs.hidden === undefined &&
          scripts.length < 32 &&
          !stack.some((entry) => entry.tag === "svg")
        ) {
          inScript = true;
          scripts.push("");
        }
        if (
          !fragment &&
          name === "style" &&
          (!skipped || (skipped === 1 && inHead)) &&
          !stack.some((entry) => entry.tag === "svg") &&
          !/^(?:print|speech)$/i.test(attrs.media ?? "")
        ) {
          inStyle = true;
          if (sheets.length < 64) sheets.push("");
          else {
            inStyle = false;
            styleLimited = true;
          }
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
        if (inScript) {
          const used = Math.min(scriptBudget, text.length);
          scripts[scripts.length - 1] += text.slice(0, used);
          scriptBudget -= used;
        } else if (inStyle) {
          const used = Math.min(styleBudget, text.length);
          sheets[sheets.length - 1] += text.slice(0, used);
          styleBudget -= used;
          if (used < text.length) styleLimited = true;
        } else if (!skipped && text) {
          const node = stack.at(-1)!;
          if (!text.trim() && /^(table|thead|tbody|tfoot|tr|colgroup)$/.test(node.tag)) return;
          const last = node.children.length - 1;
          if (typeof node.children[last] === "string") node.children[last] += text;
          else if (++count > 13000) partial = true;
          else node.children.push(text);
        }
      },
      onclosetag(name) {
        if (name === "style") inStyle = false;
        if (name === "script") inScript = false;
        if (name === "head") inHead = false;
        if (skipped) skipped--;
        else if (stack.length > 1) stack.pop();
      }
    });
    parser.end(source);
  }
  parse(root, source);
  const css = pageStyles(sheets);
  const hasClass = (node: Element, name: string) => css.classNames(node).includes(name);
  const slideRoots = new Set<Element>();
  const containers = new Set<Element>();
  let deckWidth = 0,
    deckHeight = 0;

  // A scripted deck often starts with every slide hidden. Present its
  // sibling pages in order, without executing the program that reveals them.
  function inspect(node: Element, parents: Element[]) {
    if (node.tag === "svg") return;
    const elements = node.children.filter((child): child is Element => typeof child !== "string");
    const reveal = hasClass(node, "slides");
    const slides = elements.filter(
      (child) =>
        /^(section|article|div)$/.test(child.tag) &&
        (hasClass(child, "slide") || (reveal && child.tag === "section"))
    );
    const chain = [...parents, node];
    if (slides.length >= 2 && slides.length * 2 >= elements.length) {
      const first = css.styleFor(slides[0], chain);
      if (
        reveal ||
        node.attrs.id === "canvas" ||
        slides.every((s) => s.attrs["data-index"] !== undefined) ||
        slides.slice(0, 3).some((s) => css.styleFor(s, chain).display === "none")
      ) {
        const size = (value: unknown, low: number, high: number) => {
          const n = typeof value === "string" && /^\d{3,4}px$/.test(value) ? parseInt(value, 10) : 0;
          return n >= low && n <= high ? n : 0;
        };
        const canvas = css.styleFor(node, parents);
        deckWidth = size(first.width, 480, 2560) || size(canvas.width, 480, 2560);
        deckHeight = size(first.height, 240, 1600) || size(canvas.height, 240, 1600);
        for (const slide of slides) slideRoots.add(slide);
        for (const parent of chain) containers.add(parent);
        return;
      }
    }
    for (const child of elements) {
      if (slideRoots.size) break;
      inspect(child, chain);
    }
  }
  inspect(root, []);
  const frames = frameTable(slideRoots.size ? scripts : []);

  function view(node: Element | string, key: number, parents: Element[], fragment = false): ReactNode {
    if (typeof node === "string") return node;
    const { attrs, tag } = node;
    if (tag === "svg") return staticIllustration(node, key);
    if (tag === "img") {
      const token = illustrations?.get(attrs.src);
      return token ? <Illustration key={key} token={token} alt={attrs.alt ?? ""} /> : (attrs.alt ?? null);
    }
    const slide = slideRoots.has(node);
    const style = css.styleFor(node, parents);
    if (slide) {
      if (style.display === "none") style.display = style.flexDirection ? "flex" : "block";
      style.width = deckWidth || "100%";
      style.height = "auto";
      style.minHeight = deckWidth && deckHeight ? deckHeight : undefined;
      style.maxHeight = "none";
      for (const prop of ["margin", "marginLeft", "marginRight", "marginTop", "marginBottom"] as const)
        delete style[prop];
    } else if (containers.has(node)) {
      // Never inherit a fixed, dark presentation stage around the pages.
      for (const name of Object.keys(style)) {
        if (!["fontFamily", "fontSize", "color"].includes(name)) delete style[name as keyof CSSProperties];
      }
    } else if (style.display === "none") return null;
    if (
      slideRoots.size &&
      tag === "nav" &&
      parents.some((p) => containers.has(p)) &&
      !parents.some((p) => slideRoots.has(p)) &&
      hasClass(node, "nav")
    )
      return null;
    // Rebuild only empty demo slots inside a recognized presentation.
    // Diagram fragments share the document node budget and inert renderer.
    const group = !fragment && attrs["data-demo"] && frames.get(attrs["data-demo"]);
    if (
      group &&
      tag === "div" &&
      parents.some((p) => slideRoots.has(p)) &&
      node.children.some(
        (c) =>
          typeof c !== "string" &&
          hasClass(c, "demovis") &&
          c.children.every((part) => typeof part === "string" && !part.trim())
      )
    ) {
      frames.delete(attrs["data-demo"]);
      const steps = group.map(({ label, desc, vis }) => {
        const diagram: Element = { tag: "div", attrs: { class: "framewrap" }, children: [] };
        parse(diagram, vis);
        return { label, desc, figure: view(diagram, 0, [...parents, node], true) };
      });
      return <PageFrames key={key} steps={steps} zh={zh} />;
    }
    const dest = slide
      ? "section"
      : tag === "body" || tag === "details"
        ? "div"
        : tag === "summary"
          ? "strong"
          : tags.has(tag)
            ? tag
            : "span";
    const props = {
      key,
      style,
      ...(slide ? { className: "zc-static-slide" } : {}),
      ...(tag === "td" || tag === "th"
        ? {
            colSpan: Math.max(1, Math.min(64, Number.parseInt(attrs.colspan, 10) || 1)),
            rowSpan: Math.max(1, Math.min(256, Number.parseInt(attrs.rowspan, 10) || 1))
          }
        : {})
    };
    if (["br", "hr", "col"].includes(tag)) return createElement(dest, props);
    const next = [...parents, node];
    const children = node.children.map((child, index) => view(child, index, next, fragment));
    if (tag === "html") return children;
    return createElement(dest, props, children);
  }
  const content = view(root, 0, []);
  return { content, partial, styleLimited: styleLimited || css.limited, slideCount: slideRoots.size, deckWidth };
}
