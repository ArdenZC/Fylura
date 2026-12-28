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
