// @vitest-environment happy-dom

import { expect, it, vi } from "vitest";
import { copyVisiblePages, paintPreviewFrame } from "../src/views/fileLibrary/preview/previewTurnFrame";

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

it.each(["<img>", "<button>Test</button>", "<span id=old>id</span>", "<div data-token=x></div>",
  "<span style='background:url(test)'></span>", "x".repeat(24001), "<span></span>".repeat(601)])
("skips visual copies with live resources, identifiers or too much content", (markup) => {
  const { card, layer, page } = visibleWord();
  page.innerHTML = markup;
  expect(copyVisiblePages(card, area, layer)).toBe(false);
  expect(layer.childElementCount).toBe(0);
});

it("keeps fitted slide text and decoded picture pixels without copying a live URL", () => {
  const { card, layer, page } = visibleWord();
  page.className = "zc-layout-slide";
  page.innerHTML = '<div class="zc-slide-text" data-slide-fit="auto"><p>Result</p></div>'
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
