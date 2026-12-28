// No controls, live resources, IDs or event handlers may cross a turn.
// Only small, already visible text pages can keep their typesetting.
function textPage(page: HTMLElement) {
  const nodes = page.querySelectorAll("*");
  if (nodes.length > 600 || (page.textContent?.length ?? 0) > 24000) return false;
  return [page, ...nodes].every((node) =>
    /^(SECTION|DIV|P|SPAN|BR|H[1-6]|TABLE|COLGROUP|COL|TR|TH|TD|THEAD|TBODY|B|I|STRONG|EM)$/.test(node.tagName)
    && node.getAttributeNames().every((name) => /^(class|style|rowspan|colspan)$/.test(name))
    && !/url\s*\(/i.test(node.getAttribute("style") ?? "")
  );
}

export function copyVisiblePages(card: Element, area: DOMRect, layer: HTMLElement) {
  const viewport = card.querySelector(".zc-office-page .zc-preview-reader-body");
  if (!viewport || card.querySelector(".zc-preview-reader-tools:not([hidden])")) return false;
  // A long Word part may be tens of thousands of CSS pixels tall. Clip
  // against the scrolling parent and the actual preview, not the document.
  const body = viewport.getBoundingClientRect();
  const scroll = viewport.closest(".zc-office-page")!.getBoundingClientRect();
  const left = Math.max(body.left, scroll.left, area.left);
  const top = Math.max(body.top, scroll.top, area.top);
  const bottom = Math.min(body.bottom, scroll.bottom, area.bottom);
  const width = Math.min(body.right, scroll.right, area.right) - left;
  if (width <= 0 || bottom <= top) return false;
  const fragment = document.createDocumentFragment();
  for (const page of viewport.querySelectorAll<HTMLElement>(".zc-word-page, .zc-layout-slide")) {
    const rect = page.getBoundingClientRect();
    if (rect.bottom <= top || rect.top >= bottom || rect.width <= 0) continue;
    if (fragment.childElementCount >= 3 || !textPage(page) || !page.offsetWidth) return false;
    const copy = page.cloneNode(true) as HTMLElement;
    Object.assign(copy.style, {
      position: "absolute", margin: "0", left: rect.left - left + "px", top: rect.top - top + "px",
      transformOrigin: "top left", transform: "scale(" + rect.width / page.offsetWidth + ")"
    });
    fragment.append(copy);
  }
  if (!fragment.childElementCount) return false;
  const mask = document.createElement("div");
  Object.assign(mask.style, {
    overflow: "hidden", position: "absolute", left: left - area.left + "px", top: top - area.top + "px",
    width: width + "px", height: bottom - top + "px"
  });
  mask.append(fragment);
  layer.replaceChildren(mask);
  return true;
}

export function paintPreviewFrame(
  node: HTMLCanvasElement, area: DOMRect, stage: Element,
  pictures: Iterable<HTMLImageElement | HTMLCanvasElement>
) {
  const clip = stage.getBoundingClientRect();
  const ratio = Math.min(window.devicePixelRatio || 1, 1600 / Math.max(area.width, area.height));
  let painted = false;
  try {
    const ctx = node.getContext("2d");
    if (!ctx) return false;
    node.width = Math.ceil(area.width * ratio);
    node.height = Math.ceil(area.height * ratio);
    ctx.scale(ratio, ratio);
    ctx.beginPath();
    ctx.rect(clip.x - area.x, clip.y - area.y, clip.width, clip.height);
    ctx.clip();
    for (const picture of pictures) {
      const rect = picture.getBoundingClientRect();
      if (!rect.width || !rect.height || rect.bottom <= clip.top || rect.top >= clip.bottom) continue;
      ctx.drawImage(picture, rect.x - area.x, rect.y - area.y, rect.width, rect.height);
      painted = true;
    }
  } catch {
    painted = false;
  }
  if (!painted) node.width = node.height = 0;
  return painted;
}
