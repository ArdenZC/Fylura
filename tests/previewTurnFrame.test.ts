// @vitest-environment happy-dom

import { expect, it, vi } from "vitest";
import { copyVisiblePages, paintPreviewFrame, paintVideoFrame } from "../src/views/fileLibrary/preview/previewTurnFrame";
import { copyReadingFrame } from "../src/views/fileLibrary/preview/previewReadingFrame";

const area = new DOMRect(20, 60, 700, 360);
function visibleWord() {
  const card = document.createElement("div");
  card.innerHTML = '<div class="zc-office-page"><div class="zc-preview-reader-body"></div></div>';
  const scroll = card.firstElementChild!;
  const body = scroll.firstElementChild!;
  scroll.getBoundingClientRect = () => area;
  body.getBoundingClientRect = () => new DOMRect(20, -1020, 700, 15000);
  for (let index = 0; index < 10; index++) {
    const page = document.createElement("section");
    page.className = "zc-word-page";
    page.textContent = String(index + 1);
    Object.defineProperty(page, "offsetWidth", { value: 680 });
    page.getBoundingClientRect = () => new DOMRect(30, index * 1000 - 1020, 680, 990);
    body.append(page);
  }
  return { card, layer: document.createElement("div"), page: body.children[1] };
}

it("holds only the clipped visible paper of a long document without moving its source", () => {
  const { card, layer, page } = visibleWord();
  expect(copyVisiblePages(card, area, layer)).toBe(true);
  expect(layer.textContent).toBe("2");
  expect(layer.querySelector<HTMLElement>(".zc-word-page")?.style.top).toBe("-80px");
  expect(card.contains(page)).toBe(true);
});

it("keeps Word page numbers as printed text without retaining field markers", () => {
  const { card, layer, page } = visibleWord();
  page.innerHTML = '<span data-word-field="pageNumber">2</span> / <span data-word-field="pageCount">10</span>';
  expect(copyVisiblePages(card, area, layer)).toBe(true);
  expect(layer.textContent).toBe("2 / 10");
  expect(layer.querySelector("[data-word-field]")).toBeNull();
});

it.each(["<img>", "<button>Test</button>", "<span id=old>id</span>", "<div data-token=x></div>",
  '<span data-word-field="pageNumber"><img></span>', '<span data-word-field="unknown">2</span>',
  "<span style='background:url(test)'></span>", "x".repeat(24001), "<span></span>".repeat(601)])
("skips visual copies with live resources, identifiers or too much content", (markup) => {
  const { card, layer, page } = visibleWord();
  page.innerHTML = markup;
  expect(copyVisiblePages(card, area, layer)).toBe(false);
  expect(layer.childElementCount).toBe(0);
});

it.each(["zc-layout-slide", "zc-word-page"])("keeps %s text and decoded picture pixels without copying a live URL", kind => {
  const { card, layer, page } = visibleWord();
  page.className = kind;
  page.innerHTML = (kind === "zc-layout-slide" ? '<div class="zc-slide-text" data-slide-fit="auto"><p>Result</p></div>' : '<p>Result</p>')
    + '<span class="zc-office-picture"><img alt="" draggable="false" src="blob:picture" style="width:120%;left:-10%"></span>';
  const image = page.querySelector("img")!;
  Object.defineProperties(image, {
    complete: { value: true }, naturalWidth: { value: 2500 }, naturalHeight: { value: 1250 }
  });
  image.getBoundingClientRect = () => new DOMRect(0, 0, 2400, 1200);
  const drawImage = vi.fn();
  const context = vi.spyOn(HTMLCanvasElement.prototype, "getContext")
    .mockReturnValue({ drawImage } as unknown as CanvasRenderingContext2D);
  try {
    expect(copyVisiblePages(card, area, layer)).toBe(true);
    expect(drawImage).toHaveBeenCalledWith(image, 0, 0, 1200, 600);
    expect(layer.querySelector("canvas")?.style.left).toBe("-10%");
    expect(layer.querySelector("p")?.textContent).toBe("Result");
    expect(layer.innerHTML).not.toContain("blob:");
    expect(layer.querySelector("img")).toBeNull();
    expect(card.contains(image)).toBe(true);
    layer.replaceChildren();
    drawImage.mockImplementationOnce(() => { throw new Error("disposed"); });
    expect(copyVisiblePages(card, area, layer)).toBe(false);
    image.setAttribute("data-token", "invalid");
    expect(copyVisiblePages(card, area, layer)).toBe(false);
    expect(layer.childElementCount).toBe(0);
  } finally {
    context.mockRestore();
  }
});

it("only holds the visible first rows of an unscrolled plain grid", () => {
  const { card, layer } = visibleWord();
  const sheet = document.createElement("div");
  sheet.className = "zc-preview-sheet zc-layout-sheet";
  sheet.innerHTML = '<table data-grid-lines="true"><thead><tr><th scope="col">A</th></tr></thead>'
    + '<tbody><tr><td>First</td></tr><tr><td>Offscreen</td></tr></tbody></table>';
  card.querySelector(".zc-preview-reader-body")!.replaceChildren(sheet);
  Object.defineProperties(sheet, { clientHeight: { value: 360 }, offsetWidth: { value: 700 } });
  sheet.getBoundingClientRect = () => area;
  Object.defineProperty(sheet.querySelector("tbody tr:last-child"), "offsetTop", { value: 362 });
  expect(copyVisiblePages(card, area, layer)).toBe(true);
  expect(layer.textContent).toBe("AFirst");
  layer.replaceChildren();
  Object.defineProperty(sheet, "scrollWidth", { value: 940, configurable: true });
  expect(copyVisiblePages(card, area, layer)).toBe(false);
  Object.defineProperty(sheet, "scrollWidth", { value: 0 });
  sheet.scrollTop = 20;
  expect(copyVisiblePages(card, area, layer)).toBe(false);
  sheet.scrollTop = 0;
  sheet.querySelector("td")!.rowSpan = 2;
  expect(copyVisiblePages(card, area, layer)).toBe(false);
  sheet.querySelector("td")!.rowSpan = 1;
  sheet.appendChild(document.createElement("div")).className = "zc-sheet-picture";
  expect(copyVisiblePages(card, area, layer)).toBe(false);
  expect(layer.childElementCount).toBe(0);
});

it("copies only visible PDF canvases within the pixel cap and frees a failed paint", () => {
  const node = document.createElement("canvas");
  const drawImage = vi.fn();
  const noop = () => undefined;
  Object.defineProperty(node, "getContext", { value: () => ({ drawImage, scale: noop, beginPath: noop, rect: noop, clip: noop }) });
  const first = document.createElement("canvas");
  const second = document.createElement("canvas");
  first.getBoundingClientRect = () => area;
  second.getBoundingClientRect = () => new DOMRect(0, 500, 700, 360);
  expect(paintPreviewFrame(node, new DOMRect(0, 0, 4000, 2400), first, [first, second])).toBe(true);
  expect(node.width).toBeLessThanOrEqual(1600);
  expect(drawImage).toHaveBeenCalledTimes(1);
  drawImage.mockImplementationOnce(() => { throw new Error("unmounted"); });
  expect(paintPreviewFrame(node, area, first, [first])).toBe(false);
  expect(node.width).toBe(0);
});

it("paints only a decoded video frame, respecting rotation and letterboxing", () => {
  const stage = document.createElement("div");
  stage.className = "zc-media-stage";
  stage.getBoundingClientRect = () => area;
  const video = document.createElement("video");
  video.style.transform = "rotate(90deg)";
  stage.append(video);
  const node = document.createElement("canvas");
  const noop = () => {};
  const ctx = { scale: noop, rect: noop, clip: noop, beginPath: noop, translate: vi.fn(), rotate: vi.fn(), drawImage: vi.fn() };
  Object.defineProperty(node, "getContext", { value: () => ctx });
  expect(paintVideoFrame(node, area, video)).toBe(false);
  Object.defineProperties(video, { readyState: { value: 2 }, videoWidth: { value: 1920 }, videoHeight: { value: 1080 } });
  expect(paintVideoFrame(node, area, video)).toBe(true);
  expect(ctx.translate).toHaveBeenCalledWith(350, 180);
  expect(ctx.rotate).toHaveBeenCalledWith(Math.PI / 2);
  expect(ctx.drawImage).toHaveBeenCalledWith(video, -180, -101.25, 360, 202.5);
  ctx.drawImage.mockImplementationOnce(() => { throw new Error("decode ended"); });
  expect(paintVideoFrame(node, area, video)).toBe(false);
  expect(node.width).toBe(0);
});

function readingView(kind: string, body: string) {
  const card = document.createElement("section");
  const layer = document.createElement("div");
  card.innerHTML = '<div class="zc-quick-preview-content"><article class="zc-preview-representation zc-preview-'
    + kind + '">' + body + '</article></div>';
  const root = card.querySelector("article")!;
  for (const item of [root, ...root.querySelectorAll("pre")]) {
    item.getBoundingClientRect = () => new DOMRect(30, -180, 400, 850);
  }
  return { card, layer, root };
}

it.each(["archive-tree", "folder-summary", "structured-tree", "table"])("holds a bounded %s without attributes or controls", kind => {
  const { card, layer, root } = readingView(kind, '<div id="old" data-preview-tree-key="never"><span>Notes</span></div>');
  expect(copyReadingFrame(card, area, layer)).toBe(true);
  expect(layer.textContent).toBe("Notes");
  expect(layer.innerHTML).not.toContain("never");
  expect(layer.querySelector("[id]")).toBeNull();
  expect(layer.querySelector("article")?.style.top).toBe("-240px");
  expect(root.isSameNode(card.querySelector("article"))).toBe(true);
  for (const html of ['<a href="#">unsafe</a>', '<img>', '<input>', '<svg></svg>', '<span style="background:url(x)"></span>',
    '<span class="other"></span>', '<span></span>'.repeat(600), "x".repeat(24001)]) {
    layer.replaceChildren();
    root.innerHTML = html;
    expect(copyReadingFrame(card, area, layer)).toBe(false);
    expect(layer.childElementCount).toBe(0);
  }
});

it("keeps scrolled long logs aligned with bounded text and logarithmic range reads", () => {
  const { card, layer, root } = readingView("text", '<pre class="zc-preview-text-value"></pre>');
  const text = root.querySelector("pre")!;
  const sample = Array.from({ length: 5000 }, (_, i) => String(i).padStart(5, "0") + "x".repeat(34) + "\n").join("");
  text.textContent = sample;
  const top = area.top - 3500 * 20;
  text.getBoundingClientRect = () => new DOMRect(30, top, 400, 100000);
  let offset = 0;
  const measure = vi.fn(() => new DOMRect(35, top + Math.floor(offset / 40) * 20, 6, 18));
  const mock = vi.spyOn(document, "createRange").mockReturnValue({
    setStart: (_: Node, i: number) => { offset = i; }, setEnd: () => {}, getBoundingClientRect: measure
  } as unknown as Range);
  try {
    expect(copyReadingFrame(card, area, layer)).toBe(true);
    expect(layer.textContent).toContain("03500");
    expect(layer.textContent!.length).toBeLessThan(1000);
    expect(measure.mock.calls.length).toBeLessThan(42);
    const first = Number(layer.textContent!.slice(0, 5));
    expect(layer.querySelector("pre")?.style.top).toBe((first - 3500) * 20 + "px");
    text.textContent = "x".repeat(sample.length);
    expect(copyReadingFrame(card, area, layer)).toBe(false);
  } finally {
    mock.mockRestore();
  }
});

it("preserves scrolled preformatted text but skips open Find and markup", () => {
  const { card, layer, root } = readingView("text", '<pre class="zc-preview-text-value">a\nb</pre>');
  expect(copyReadingFrame(card, area, layer)).toBe(true);
  expect(layer.querySelector("pre")?.style.top).toBe("-240px");
  expect(layer.textContent).toBe("a\nb");
  root.querySelector("pre")!.innerHTML = "<mark>a</mark>";
  expect(copyReadingFrame(card, area, layer)).toBe(false);
  root.querySelector("pre")!.textContent = "hello";
  root.insertAdjacentHTML("afterbegin", '<div class="zc-preview-reader-tools"></div>');
  expect(copyReadingFrame(card, area, layer)).toBe(false);
});
