// These projections contain only renderer-owned text and layout. Rebuild
// the few presentational tags from scratch, never a live link, data field,
// user style, handler or request identity. Large trees simply skip the hold.
const passive = /^(ARTICLE|SECTION|DIV|SPAN|SMALL|STRONG|P|H3|UL|LI|TABLE|CAPTION|THEAD|TBODY|TR|TH|TD)$/;
const readerClasses = /^(?:zc-preview-(?:representation|empty|table|tree|structured-tree|archive|folder)(?:-[a-z-]+)?|sr-only)$/;

function copySummary(root: HTMLElement) {
  let elements = 600, characters = 24000;
  function copy(el: Element): HTMLElement | undefined {
    if (--elements < 0 || !passive.test(el.tagName) || !(el instanceof HTMLElement)
      || el.scrollLeft || el.scrollTop || el.hasAttribute("style")) return;
    const result = document.createElement(el.localName);
    for (const name of el.classList) {
      if (!readerClasses.test(name)) return;
      result.classList.add(name);
    }
    for (const flag of ["data-preview-archive-unsafe", "data-preview-partial"]) {
      if (el.getAttribute(flag) === "true") result.setAttribute(flag, "true");
    }
    for (const child of el.childNodes) {
      if (child instanceof Text) {
        characters -= child.length;
        if (characters < 0) return;
        result.append(child.data);
      } else if (child instanceof Element) {
        const inner = copy(child);
        if (!inner) return;
        result.appendChild(inner);
      }
    }
    return result;
  }
  return copy(root);
}

// Locate a screenful without splitting every line of a long log. Include
// the start of the first wrapped paragraph so the copied lines wrap exactly
// where they did in the original. Never retain a range in the source DOM.
function textSlice(text: Text, area: DOMRect) {
  const limit = 16384;
  if (text.length <= limit) return { value: text.data, shift: 0 };
  const range = document.createRange();
  if (typeof range.getBoundingClientRect !== "function") return;
  function at(i: number) {
    range.setStart(text, i);
    range.setEnd(text, i + 1);
    return range.getBoundingClientRect();
  }
  function offset(y: number) {
    let lo = 0, hi = text.length;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if (at(mid).bottom < y) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  }
  const first = offset(area.top - 24), last = offset(area.bottom + 24);
  if (last <= first || last - first > limit) return;
  const prefix = Math.max(0, first - limit);
  const line = text.substringData(prefix, first - prefix).lastIndexOf("\n");
  if (line < 0 && prefix > 0) return;
  const start = prefix + line + 1;
  if (last - start > limit) return;
  const shift = start ? at(start).top - at(0).top : 0;
  if (!Number.isFinite(shift) || shift < 0) return;
  return { value: text.substringData(start, last - start), shift };
}

export function copyReadingFrame(card: Element, area: DOMRect, layer: HTMLElement) {
  const content = card.querySelector(".zc-quick-preview-content");
  const root = content?.querySelector<HTMLElement>(":scope > .zc-preview-representation");
  if (!root) return false;
  const text = root.matches(".zc-preview-text") ? root.querySelector<HTMLElement>("pre.zc-preview-text-value") : null;
  if (!text && !root.matches(".zc-preview-folder-summary, .zc-preview-archive-tree, .zc-preview-table, .zc-preview-structured-tree")) return false;
  const rect = (text ?? root).getBoundingClientRect();
  if (!rect.width || !rect.height || rect.bottom <= area.top || rect.top >= area.bottom) return false;
  let frame: HTMLElement | undefined;
  let shift = 0;
  if (text) {
    if (!(text.firstChild instanceof Text) || text.childNodes.length !== 1
      || Number(text.parentElement?.style.zoom || 1) !== 1
      || root.querySelector(".zc-preview-reader-tools:not([hidden]), .zc-preview-representation-meta")) return false;
    const slice = textSlice(text.firstChild, area);
    if (!slice?.value) return false;
    frame = document.createElement("pre");
    frame.className = "zc-preview-text-value";
    frame.textContent = slice.value;
    shift = slice.shift;
  } else {
    frame = copySummary(root);
    if (!frame) return false;
  }
  Object.assign(frame.style, {
    position: "absolute", margin: "0", width: rect.width + "px", height: rect.height - shift + "px",
    left: rect.left - area.left + "px", top: rect.top - area.top + shift + "px"
  });
  layer.replaceChildren(frame);
  return true;
}
