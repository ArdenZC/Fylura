// Keep decoded pixels only. Cloning an img, even into a detached document
// fragment, could start a second request against an expiring object URL.
function officeBitmap(image: HTMLImageElement, budget: { pixels: number; images: number }) {
  if (!image.parentElement?.matches(".zc-office-picture") || !image.complete
    || !image.naturalWidth || !image.naturalHeight || !image.src.startsWith("blob:")
    || !image.getAttributeNames().every(name => /^(style|src|draggable|alt)$/.test(name))) return;
  const { width, height } = image.getBoundingClientRect();
  if (!width || !height || budget.images <= 0) return;
  const scale = Math.min(1, 1200 / Math.max(width, height));
  const w = Math.ceil(width * scale), h = Math.ceil(height * scale);
  if (w * h > budget.pixels) return;
  budget.images--;
  budget.pixels -= w * h;
  const canvas = document.createElement("canvas");
  canvas.width = w;
  canvas.height = h;
  canvas.style.cssText = image.style.cssText;
  try {
    const context = canvas.getContext("2d");
    if (!context) return;
    context.drawImage(image, 0, 0, w, h);
    return canvas;
  } catch {
    return;
  }
}

// No controls, live resources, IDs or event handlers may cross a turn.
function staticPage(page: HTMLElement, sheetHeight?: number) {
  const slide = page.classList.contains("zc-layout-slide");
  const budget = { pixels: 1_600_000, images: 6 };
  let elements = 601, characters = 24000;
  function copy(node: Element): HTMLElement | undefined {
    if (--elements < 0 || /url\s*\(/i.test(node.getAttribute("style") ?? "")) return;
    if (!sheetHeight && node instanceof HTMLImageElement) return officeBitmap(node, budget);
    // Page numbers are already resolved by WordPages. Carry the printed
    // value alone without making the snapshot another live page field.
    if (!slide && !sheetHeight && node.matches("span[data-word-field]")) {
      if (node.attributes.length !== 1 || node.childElementCount
        || !/^(pageNumber|pageCount)$/.test(node.getAttribute("data-word-field") ?? "")
        || !/^(\d{1,9}|…)$/.test(node.textContent ?? "")) return;
      const field = document.createElement("span");
      field.textContent = node.textContent;
      characters -= field.textContent?.length ?? 0;
      return characters < 0 ? undefined : field;
    }
    if (!/^(SECTION|DIV|P|SPAN|BR|H[1-6]|TABLE|COLGROUP|COL|TR|TH|TD|THEAD|TBODY|B|I|STRONG|EM)$/.test(node.tagName)
      || !node.getAttributeNames().every(name => /^(class|style|rowspan|colspan)$/.test(name)
        || (sheetHeight && /^(scope|data-grid-lines|data-frozen|data-col)$/.test(name))
        || (slide && name === "data-slide-fit" && node.matches(".zc-slide-text")
          && /^(auto|label)$/.test(node.getAttribute(name) ?? "")))) return;
    const result = node.cloneNode(false) as HTMLElement;
    for (const child of node.childNodes) {
      if (child.nodeType === Node.TEXT_NODE) {
        characters -= child.nodeValue?.length ?? 0;
        if (characters < 0) return;
        result.appendChild(child.cloneNode());
      } else if (child instanceof Element) {
        // The header carries column widths in the copy. Do not spend the
        // snapshot's node budget on a second set of column descriptors.
        if (sheetHeight && child.tagName === "COLGROUP") continue;
        if (sheetHeight && node.tagName === "TBODY" && child instanceof HTMLElement && child.offsetTop >= sheetHeight) break;
        const safe = copy(child);
        if (!safe) return;
        result.appendChild(safe);
      }
    }
    return result;
  }
  return copy(page);
}

// Only bridge a grid at its origin. Never copy the offscreen body of a
// worksheet or show an incomplete chart, wrapped merge or scrolled pane.
function copySheet(sheet: HTMLElement, area: DOMRect, layer: HTMLElement) {
  if (sheet.scrollTop || sheet.scrollLeft || !sheet.clientHeight || sheet.scrollWidth > sheet.clientWidth + 1
    || sheet.querySelector(".zc-sheet-picture")) return false;
  const table = sheet.querySelector("table");
  const rect = sheet.getBoundingClientRect();
  if (!table || !rect.width || Math.abs(rect.width - sheet.offsetWidth) > 1) return false;
  const copy = staticPage(table, sheet.clientHeight);
  if (!copy || copy.querySelector('td[rowspan]:not([rowspan="1"])')) return false;
  const headers = table.querySelectorAll("thead th");
  copy.querySelectorAll<HTMLElement>("thead th").forEach((cell, i) => {
    cell.style.width = headers[i].getBoundingClientRect().width + "px";
  });
  const frame = document.createElement("div");
  frame.className = "zc-office-page";
  Object.assign(frame.style, {
    overflow: "clip", position: "absolute", left: rect.left - area.left + "px", top: rect.top - area.top + "px",
    width: rect.width + "px", height: rect.height + "px", scrollbarGutter: "auto"
  });
  const grid = document.createElement("div");
  grid.className = "zc-preview-sheet zc-layout-sheet";
  Object.assign(grid.style, { width: "100%", height: "100%", overflow: "hidden" });
  grid.append(copy);
  frame.append(grid);
  layer.replaceChildren(frame);
  return true;
}

export function copyVisiblePages(card: Element, area: DOMRect, layer: HTMLElement) {
  const viewport = card.querySelector(".zc-office-page .zc-preview-reader-body");
  if (!viewport || card.querySelector(".zc-preview-reader-tools:not([hidden])")) return false;
  const sheet = viewport.querySelector<HTMLElement>(".zc-layout-sheet");
  if (sheet) return copySheet(sheet, area, layer);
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
    if (fragment.childElementCount >= 3 || !page.offsetWidth) return false;
    const copy = staticPage(page);
    if (!copy) return false;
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

function paintClipped(
  node: HTMLCanvasElement, area: DOMRect, stage: Element,
  paint: (ctx: CanvasRenderingContext2D, clip: DOMRect) => boolean
) {
  const clip = stage.getBoundingClientRect();
  if (area.width <= 0 || area.height <= 0 || clip.width <= 0 || clip.height <= 0) return false;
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
    painted = paint(ctx, clip);
  } catch {
    painted = false;
  }
  if (!painted) node.width = node.height = 0;
  return painted;
}

export function paintPreviewFrame(
  node: HTMLCanvasElement, area: DOMRect, stage: Element,
  pictures: Iterable<HTMLImageElement | HTMLCanvasElement>
) {
  return paintClipped(node, area, stage, (ctx, clip) => {
    let painted = false;
    for (const picture of pictures) {
      const rect = picture.getBoundingClientRect();
      if (!rect.width || !rect.height || rect.bottom <= clip.top || rect.top >= clip.bottom) continue;
      ctx.drawImage(picture, rect.x - area.x, rect.y - area.y, rect.width, rect.height);
      painted = true;
    }
    return painted;
  });
}

// Capture the pixels already decoded by the player, never its URL, controls
// or an additional stream. Mirror the stage's object-fit and quarter turns.
export function paintVideoFrame(node: HTMLCanvasElement, area: DOMRect, video: HTMLVideoElement) {
  const stage = video.closest(".zc-media-stage");
  if (!stage || stage.hasAttribute("hidden") || video.readyState < 2 || video.error
    || !video.videoWidth || !video.videoHeight) return false;
  const rotation = Number(/^rotate\((-?\d+)deg\)$/.exec(video.style.transform)?.[1] ?? 0);
  if (rotation % 90) return false;
  return paintClipped(node, area, stage, (ctx, clip) => {
    const sideways = rotation % 180 !== 0;
    const scale = Math.min((sideways ? clip.height : clip.width) / video.videoWidth,
      (sideways ? clip.width : clip.height) / video.videoHeight);
    const width = scale * video.videoWidth, height = scale * video.videoHeight;
    ctx.translate(clip.left - area.left + clip.width / 2, clip.top - area.top + clip.height / 2);
    ctx.rotate(rotation * Math.PI / 180);
    ctx.drawImage(video, -width / 2, -height / 2, width, height);
    return true;
  });
}
