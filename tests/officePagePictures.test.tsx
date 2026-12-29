// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { makeTranslator } from "../src/i18n";
import { OfficeReadingView } from "../src/views/fileLibrary/preview/OfficeReadingView";
import { SlidePictures } from "../src/views/fileLibrary/preview/office/slidePictures";
import { parseOfficeLayout, parseSlideAsset, parseWordAsset } from "../src/api/previewOfficeWire";

vi.mock("../src/views/fileLibrary/preview/usePreviewShortcut", () => ({ usePreviewShortcut() {} }));
(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;
const id = (i: number) => "preview-asset-slide-00000000-0000-4000-8000-" + String(i).padStart(12, "0");
const pic = (i: number) => ({ k: "pic", c: [{ k: "blip", a: { token: id(i), mime: "image/png" } }] });
const page = (...ids: number[]) => ({ k: "", c: ids.map(pic) });
const layout = parseOfficeLayout({ pages: [page(1), page(2, 2, 3), page(4)], styles: [], incomplete: false });
const data = { mediaType: "image/png", bytes: new Uint8Array([1, 2]) };
const identity = { previewId: "preview", requestId: "request", sourceVersion: "v" };
let el: HTMLDivElement, root: Root;
beforeEach(() => {
  el = document.createElement("div");
  document.body.append(el);
  root = createRoot(el);
  vi.stubGlobal("IntersectionObserver", undefined);
  vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:test");
  vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
});
afterEach(() => {
  act(() => root.unmount());
  el.remove();
  if (vi.isFakeTimers()) vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

async function mount(request: (input: { assetToken: string }) => Promise<typeof data>, documentLayout = layout) {
  const t = makeTranslator("zh");
  await act(async () =>
    root.render(
      <OfficeReadingView
        selectable
        canZoom
        canSearch
        completeness="partial"
        zh
        t={t}
        format="pptx"
        text={"第一页\f第二页\f第三页"}
        assets={{ ...identity, request }}
        layout={documentLayout}
      />
    )
  );
}
async function flip(dir = "下一页") {
  await act(async () => el.querySelector<HTMLButtonElement>('[aria-label="' + dir + '"]')!.click());
}

it("only fetches the current slide and reuses shared images after reading and paging back", async () => {
  const request = vi.fn(async () => data);
  await mount(request);
  expect(request).toHaveBeenCalledTimes(1);
  expect(request).toHaveBeenCalledWith({ ...identity, assetToken: id(1) });
  await flip();
  expect(request).toHaveBeenCalledTimes(3);
  expect(el.querySelectorAll("img")).toHaveLength(3);
  await flip("上一页");
  expect(request).toHaveBeenCalledTimes(3);
  expect(URL.revokeObjectURL).not.toHaveBeenCalled();
  act(() => root.render(null));
  expect(URL.revokeObjectURL).toHaveBeenCalledTimes(3);
});

it("skips queued pictures of a slide left during a slow read, and ignores late completions", async () => {
  let done!: (asset: typeof data) => void;
  const slow = new Promise<typeof data>((r) => {
    done = r;
  });
  const request = vi.fn(async () => data).mockImplementationOnce(() => slow);
  await mount(request);
  await flip();
  await flip();
  expect(request).toHaveBeenCalledTimes(1);
  await act(async () => done(data));
  expect(request).toHaveBeenCalledTimes(2);
  expect(request).toHaveBeenLastCalledWith({ ...identity, assetToken: id(4) });
  expect(URL.createObjectURL).toHaveBeenCalledTimes(1);
  expect(el.querySelectorAll("img")).toHaveLength(1);
});

it("revokes idle LRU entries, deduplicates subscriptions and rejects mismatched images", async () => {
  const request = vi.fn(async () => data);
  const cache = new SlidePictures({ ...identity, request });
  const show = vi.fn();
  for (let i = 0; i < 65; i++) {
    const drop = cache.watch(id(i), "image/png", show);
    await new Promise((r) => setTimeout(r, 0));
    drop?.();
  }
  expect(request).toHaveBeenCalledTimes(65);
  expect(URL.revokeObjectURL).toHaveBeenCalledTimes(1);
  cache.watch(id(64), "image/png", show);
  expect(request).toHaveBeenCalledTimes(65);
  cache.watch(id(0), "image/jpeg", show);
  await new Promise((r) => setTimeout(r, 0));
  expect(show).toHaveBeenLastCalledWith(null);
  expect(request).toHaveBeenCalledTimes(66);
  cache.clear();
  expect(URL.revokeObjectURL).toHaveBeenCalledTimes(65);
});

it("does not allocate a URL after disposal", async () => {
  let done!: (asset: typeof data) => void;
  const slow = new Promise<typeof data>((r) => {
    done = r;
  });
  await mount(() => slow);
  act(() => root.render(null));
  await act(async () => done(data));
  expect(URL.createObjectURL).not.toHaveBeenCalled();
});

it("bounds slide selectors independently from expiring byte assets", () => {
  const parse = (count: number) =>
    parseOfficeLayout({
      pages: [page(...Array.from({ length: count }, (_, i) => i)), page()],
      styles: [],
      incomplete: false,
    });
  expect(parse(256).pages).toHaveLength(2);
  expect(() => parseOfficeLayout(layout, "docx")).toThrow();
  expect(() => parseOfficeLayout(layout, "xlsx")).toThrow();
  expect(parseOfficeLayout(layout, "pptx")).toEqual(layout);
  expect(() => parse(257)).toThrow();
  expect(() => parseOfficeLayout({ pages: [page(1)], styles: [], incomplete: false })).toThrow();
  expect(() =>
    parseOfficeLayout({
      pages: [
        page(),
        { k: "", c: [{ k: "blip", a: { token: "preview-asset-slide-bad", mime: "image/png" } }] },
      ],
      styles: [],
      incomplete: false,
    })
  ).toThrow();
});

it("keeps slide numbers and resumes the layout after an over-budget page", async () => {
  const request = vi.fn(async () => data);
  await mount(request, parseOfficeLayout({
    pages: [page(1), { k: "", a: { type: "textOnly" } }, page(4)],
    styles: [],
    incomplete: true,
  }));
  await flip();
  expect(el.querySelector(".zc-office-slide")?.textContent).toContain("第二页");
  expect(el.querySelector("button.zc-office-mode")).toBeNull();
  expect(request).toHaveBeenCalledTimes(1);
  await flip();
  expect(request).toHaveBeenLastCalledWith({ ...identity, assetToken: id(4) });
  expect(el.querySelectorAll("img")).toHaveLength(1);
});

it("retries a timed-out picture once behind other visible images and skips fast denials", async () => {
  let time = 0;
  vi.spyOn(performance, "now").mockImplementation(() => time);
  const request = vi.fn(async ({ assetToken }: { assetToken: string }) => {
    if (assetToken === id(1)) time += 8001;
    if (assetToken !== id(2)) throw new Error("unavailable");
    return data;
  });
  const cache = new SlidePictures({ ...identity, request });
  const show = vi.fn();
  for (const key of [1, 2, 3]) cache.watch(id(key), "image/png", show);
  await new Promise((r) => setTimeout(r, 0));
  expect(request.mock.calls.map(([req]) => req.assetToken)).toEqual([id(1), id(2), id(3), id(1)]);
  expect(show.mock.calls).toEqual([["blob:test"], [null], [null]]);
  cache.clear();
});

it("drops a pending timeout retry when the page changes", async () => {
  let time = 0;
  vi.spyOn(performance, "now").mockImplementation(() => time);
  let drop: (() => void) | undefined;
  const request = vi.fn(async ({ assetToken }: { assetToken: string }) => {
    if (assetToken === id(1)) {
      time += 8000;
      throw new Error("timeout");
    }
    drop?.();
    return data;
  });
  const cache = new SlidePictures({ ...identity, request });
  const show = vi.fn();
  drop = cache.watch(id(1), "image/png", show);
  cache.watch(id(2), "image/png", show);
  await new Promise((r) => setTimeout(r, 0));
  expect(request).toHaveBeenCalledTimes(2);
  expect(show.mock.calls).toEqual([["blob:test"]]);
  cache.clear();
});

const pageKey = (i: number) => id(i).replace("-slide-", "-page-");
const directory = (n: number, opening = page()) => parseOfficeLayout({
  pages: [opening], styles: [], incomplete: false,
  slideTokens: Array.from({length: n}, (_,i) => pageKey(i+1)),
}, "pptx");
const body = (text: string, office: unknown = null) => ({
  mediaType: "application/vnd.fylura.slide+json",
  bytes: new TextEncoder().encode(JSON.stringify({text, partial: false, office})),
});
async function jump(index: number) {
  const select = el.querySelector<HTMLSelectElement>(".zc-office-pages select")!;
  await act(async () => {
    select.value = String(index - 1);
    select.dispatchEvent(new Event("change", {bubbles:true}));
  });
}

it("loads only the requested manifest entry, keeps exact numbering and reuses recent layouts", async () => {
  const request = vi.fn(async () => body("Last page"));
  await mount(request, directory(130));
  expect(request).not.toHaveBeenCalled();
  expect(el.querySelector("option")?.textContent).toBe("1 / 130");
  await jump(130);
  expect(el.textContent).toContain("Last page");
  expect(request).toHaveBeenCalledWith({...identity,assetToken: pageKey(130)});
  await jump(1);
  expect(el.textContent).not.toContain("Last page");
  await jump(130);
  expect(request).toHaveBeenCalledTimes(1);
  expect(el.textContent).toContain("Last page");
});

it("does not publish a late slide or start skipped pages during rapid navigation", async () => {
  let release!: (data: ReturnType<typeof body>) => void;
  const request = vi.fn(async () => body("Current")).mockImplementationOnce(
    () => new Promise((resolve) => {release = resolve;})
  );
  await mount(request, directory(8));
  const frame = el.querySelector(".zc-office-page");
  await jump(2);
  expect(el.querySelector(".zc-office-page")).toBe(frame);
  expect(frame?.getAttribute("aria-busy")).toBe("true");
  expect(el.querySelector('[data-slide-loading="true"]')).not.toBeNull();
  await jump(4);
  await jump(8);
  await act(async () => release(body("Obsolete")));
  expect(request).toHaveBeenCalledTimes(2);
  expect(request).toHaveBeenLastCalledWith({...identity,assetToken:pageKey(8)});
  expect(el.textContent).toContain("Current");
  expect(el.textContent).not.toContain("Obsolete");
});

it("holds painted art but lets the latest manifest page bypass obsolete pictures", async () => {
  let finishImage!: (asset: typeof data) => void;
  let finishPage!: (asset: typeof data) => void;
  const request = vi.fn(async ({ assetToken }: { assetToken: string }) => {
    if (assetToken === id(2)) return new Promise<typeof data>(resolve => { finishImage = resolve; });
    if (assetToken === pageKey(2)) return new Promise<typeof data>(resolve => { finishPage = resolve; });
    if (assetToken === pageKey(5))
      return body("Current", { pages: [page(1, 5)], styles: [], incomplete: false });
    return data;
  });
  const reads = () => request.mock.calls.map(([input]) => input.assetToken);
  await mount(request, directory(5, page(1, 2, 3)));
  const first = el.querySelector("img");
  expect(first).not.toBeNull();
  await jump(2);
  expect(reads()).toEqual([id(1), id(2)]);
  await act(async () => finishImage(data));
  expect(reads()).toEqual([id(1), id(2), pageKey(2)]);
  expect(el.querySelector("img")).toBe(first);
  expect(URL.createObjectURL).toHaveBeenCalledTimes(1);
  await jump(4);
  await jump(5);
  await act(async () => finishPage(body("Obsolete")));
  expect(reads()).toEqual([id(1), id(2), pageKey(2), pageKey(5), id(5)]);
  expect(el.querySelectorAll("img")).toHaveLength(2);
  expect(URL.revokeObjectURL).not.toHaveBeenCalled();
});

it.each([1, 3])(
  "rechecks queued pictures after returning to a held slide and settling on page %i",
  async (target) => {
    let finishImage!: (asset: typeof data) => void;
    let finishPage!: (asset: typeof data) => void;
    const request = vi.fn(async ({ assetToken }: { assetToken: string }) =>
      assetToken === pageKey(3) ? body("Third") : data
    )
      .mockImplementationOnce(() => new Promise(resolve => { finishImage = resolve; }))
      .mockImplementationOnce(() => new Promise(resolve => { finishPage = resolve; }));
    await mount(request, directory(3, page(1, 2)));
    const frame = el.querySelector(".zc-office-page");
    await jump(2);
    await act(async () => finishImage(data));
    await jump(1);
    expect(el.querySelector(".zc-office-page")).toBe(frame);
    if (target === 3) await jump(3);
    expect(request).toHaveBeenCalledTimes(2);
    await act(async () => finishPage(body("Obsolete")));
    const expected = target === 1 ? [id(1), id(2)] : [pageKey(3)];
    expect(request.mock.calls.map(([input]) => input.assetToken)).toEqual([id(1), pageKey(2), ...expected]);
    expect(el.querySelectorAll("img")).toHaveLength(target === 1 ? 2 : 0);
    expect(el.textContent).not.toContain("Obsolete");
  }
);

it("keeps page navigation and permits a retry after a failed or invalid response", async () => {
  const request = vi.fn(async () => body("Recovered")).mockResolvedValueOnce(data);
  await mount(request,directory(12));
  await jump(3);
  expect(el.querySelector('[role="status"]')?.textContent).toContain("此页暂时无法预览");
  await act(async () => el.querySelector<HTMLButtonElement>('[role="status"] button')!.click());
  expect(el.textContent).toContain("Recovered");
  await flip();
  expect(request).toHaveBeenLastCalledWith({...identity,assetToken:pageKey(4)});
});

it("renders validated single-slide pictures without leaking the directory into nested replies", async () => {
  const layout = {pages:[page(8)],styles:[],incomplete:false};
  const request = vi.fn(async () => data).mockResolvedValueOnce(body("Inline",layout));
  await mount(request,directory(30));
  await jump(30);
  expect(request).toHaveBeenCalledTimes(2);
  expect(request).toHaveBeenLastCalledWith({...identity,assetToken:id(8)});
  expect(el.querySelectorAll("img")).toHaveLength(1);
  const parse = (office: unknown) => {
    const packet=body("test",office);
    return parseSlideAsset(packet.mediaType,packet.bytes);
  };
  expect(() => parse(directory(2))).toThrow();
  expect(() => parse({...layout,pages:[page(),page()]})).toThrow();
  expect(() => parse({...layout,pages:[{k:"",c:[{k:"blip",a:{token:pageKey(1),mime:"image/png"}}]}]})).toThrow();
  expect(() => parseOfficeLayout({...layout,slideTokens:[pageKey(1),pageKey(1)]},"pptx")).toThrow();
  expect(() => parseOfficeLayout(directory(2),"xlsx")).toThrow();
  expect(() => directory(513)).toThrow();
  expect(() => parseSlideAsset(body("").mediaType,new Uint8Array(2*1024*1024+1))).toThrow();
});

const wordFlow = (name: string, count = 1, picture?: number) => ({
  pages: [{
    k: "",
    c: Array.from({ length: count }, (_, i) => ({
      k: "p",
      c: [
        { k: "pPr", c: [{ k: "pageBreakBefore" }] },
        { k: "r", c: [
          { k: "t", t: name + (i + 1) },
          ...(!i && picture ? [{ k: "inline", c: [pic(picture)] }] : []),
        ] },
      ],
    })),
  }],
  styles: [],
  incomplete: false,
});
const textOnly = { pages: [{ k: "", a: { type: "textOnly" } }], styles: [], incomplete: true };
const wordKeys = (length: number) => Array.from({ length }, (_, i) => pageKey(i + 1));
const wordReply = (text: string, office: unknown = null, partial = false) => ({
  mediaType: "application/vnd.fylura.word+json",
  bytes: new TextEncoder().encode(JSON.stringify({ text, partial, office })),
});

async function openWord(
  request: (input: { assetToken: string }) => Promise<typeof data>,
  opening: object = wordFlow("First", 2),
  sourceVersion = "v",
  count = 5
) {
  const layout = parseOfficeLayout({ ...opening, wordTokens: wordKeys(count) }, "docx");
  await act(async () => root.render(
    <OfficeReadingView
      key={sourceVersion}
      format="docx"
      assets={{ ...identity, request, sourceVersion }}
      layout={layout}
      text="Opening text"
      canZoom canSearch selectable zh
      completeness="complete"
      t={makeTranslator("zh")}
    />
  ));
}

it("limits DOCX directories and assets to the correct format and a single flow per response", () => {
  const first = wordFlow("A", 1, 3);
  const directory = { ...first, wordTokens: wordKeys(512) };
  const parse = (office: unknown) => {
    const packet = wordReply("B", office);
    return parseWordAsset(packet.mediaType, packet.bytes);
  };
  expect(parseOfficeLayout(directory, "docx")).toEqual(directory);
  expect(parse(first).office).toEqual(first);
  expect(() => parseOfficeLayout(first, "docx")).toThrow();
  for (const format of ["xlsx", "pptx", undefined] as const)
    expect(() => parseOfficeLayout(directory, format)).toThrow();
  for (const wordTokens of [wordKeys(1), wordKeys(513), [pageKey(1), pageKey(1)], [id(1), id(2)], null])
    expect(() => parseOfficeLayout({ ...first, wordTokens }, "docx")).toThrow();
  expect(() => parseOfficeLayout({ ...directory, slideTokens: wordKeys(2) }, "docx")).toThrow();
  expect(() => parse(directory)).toThrow();
  expect(() => parse({ ...first, pages: [page(), page()] })).toThrow();
  expect(() => parse({ ...first, pages: [page(...wordKeys(257).map((_, i) => i))] })).toThrow();
  expect(() => parseWordAsset(body("").mediaType, body("").bytes)).toThrow();
  expect(() => parseWordAsset(wordReply("").mediaType, new Uint8Array(2 * 1024 * 1024 + 1))).toThrow();
});

// happy-dom has no layout engine. Give every flow 1200 physical pixels and
// use the real scroll listener, page picker and request queue.
function scrollWord() {
  const box = el.querySelector<HTMLElement>(".zc-office-page")!;
  const slots = Array.from(box.querySelectorAll<HTMLElement>("[data-word-slot]"));
  Object.defineProperties(box, {
    clientHeight: { value: 500 },
    scrollHeight: { value: slots.length * 1200 },
  });
  box.getBoundingClientRect = () => new DOMRect(0, 10, 500, 500);
  const rect = HTMLElement.prototype.getBoundingClientRect;
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const slot = this.closest<HTMLElement>("[data-word-slot]");
    if (!slot) return rect.call(this);
    const start = 10 + Number(slot.dataset.wordSlot) * 1200 - box.scrollTop;
    if (this === slot) return new DOMRect(0, start, 500, 1200);
    if (!this.matches(".zc-word-page")) return rect.call(this);
    const pages = [...slot.querySelectorAll(".zc-word-page")];
    const h = 1200 / pages.length;
    return new DOMRect(0, start + h * pages.indexOf(this), 500, h);
  });
  return async (y: number) => act(async () => {
    box.scrollTop = y;
    box.dispatchEvent(new Event("scroll"));
    await new Promise(requestAnimationFrame);
  });
}

it("scrolls across Word boundaries without a part picker, preserving page numbers, focus and shared pictures", async () => {
  // Let animation frames drive scrolling, but don't start idle indexing halfway
  // through a navigation assertion on slower CI workers.
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const request = vi.fn(async ({ assetToken }: { assetToken: string }) =>
    assetToken === id(1) ? data : wordReply("End text", wordFlow("Last", 3, 1)));
  await openWord(request, wordFlow("First", 2, 1), "v", 512);
  const scroll = scrollWord();
  expect(request).toHaveBeenCalledTimes(1);
  expect(request).toHaveBeenCalledWith({ ...identity, assetToken: id(1) });
  expect(el.querySelector("[data-word-part], [aria-label='下一段'], [aria-label='上一段']")).toBeNull();
  const box = el.querySelector<HTMLElement>(".zc-office-page")!;
  const first = box.querySelector(".zc-word-page");
  box.focus();
  await scroll(300);
  expect(request).toHaveBeenLastCalledWith({ ...identity, assetToken: pageKey(2) });
  expect(box.querySelector(".zc-word-page")).toBe(first);
  expect(box.querySelectorAll(".zc-word-page")).toHaveLength(5);
  expect(box.querySelector("[data-word-part-index='1'] img")?.getAttribute("src")).toBe("blob:test");
  await scroll(1220);
  expect(document.activeElement).toBe(box);
  const picker = el.querySelector<HTMLSelectElement>(".zc-word-navigation select")!;
  expect(picker.getAttribute("aria-label")).toBe("第 3 页");
  picker.focus();
  await jump(4);
  expect(box.scrollTop).toBe(1594);
  expect(document.activeElement).toBe(picker);
  await scroll(20);
  expect(picker.getAttribute("aria-label")).toBe("第 1 页");
  await scroll(1200);
  expect(request.mock.calls.map(([a]) => a.assetToken)).toEqual([id(1), pageKey(2), pageKey(3)]);
  await openWord(request, textOnly, "new");
  expect(URL.revokeObjectURL).toHaveBeenCalledTimes(1);
  expect(el.textContent).not.toContain("Last");
});

it("uses Home and End on the reader while respecting composition and preserving keyboard focus", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const request = vi.fn(async () => wordReply("Final", wordFlow("Final", 2)));
  await openWord(request);
  const box = el.querySelector<HTMLElement>(".zc-office-page")!;
  box.focus();
  async function press(key: string, isComposing = false) {
    const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, isComposing });
    await act(async () => { box.dispatchEvent(event); });
    return event.defaultPrevented;
  }
  expect(await press("End", true)).toBe(false);
  expect(request).not.toHaveBeenCalled();
  expect(await press("End")).toBe(true);
  expect(request).toHaveBeenCalledWith({ ...identity, assetToken: pageKey(5) });
  expect(box.querySelector("[data-word-part-index='4']")?.textContent).toContain("Final2");
  expect(await press("Home")).toBe(true);
  expect(box.querySelector("[data-word-part-index='0']")?.textContent).toContain("First1");
  expect(document.activeElement).toBe(box);
});

it("continues through plain text and failed Word reads, with a local retry that returns focus to the reader", async () => {
  const request = vi.fn(async () => wordReply("Recovered", wordFlow("Restored")))
    .mockResolvedValueOnce(wordReply("Plain text", null, true))
    .mockResolvedValueOnce(body("Wrong format"));
  await openWord(request, textOnly, "v", 4);
  const scroll = scrollWord();
  expect(el.querySelector(".zc-office-document")?.textContent).toBe("Opening text");
  expect(el.querySelector("button.zc-office-mode")).toBeNull();
  await scroll(1200);
  expect(el.querySelector("[data-word-part-index='1'] .zc-office-document")?.textContent).toBe("Plain text");
  expect(el.querySelector("[data-preview-partial]")).not.toBeNull();
  await scroll(2400);
  expect(el.querySelector(".zc-slide-state")?.textContent).toContain("此处内容暂时无法预览");
  await scroll(3600);
  expect(el.querySelector("[data-word-part-index='3'] .zc-word-body")?.textContent).toBe("Restored1");
  await scroll(2400);
  await act(async () => el.querySelector<HTMLButtonElement>(".zc-slide-state button")!.click());
  expect(document.activeElement).toBe(el.querySelector(".zc-office-page"));
  expect(el.querySelector("[data-word-part-index='2'] .zc-word-body")?.textContent).toBe("Restored1");
  expect(el.querySelector("[data-preview-partial]")).toBeNull();
  act(() => el.querySelector<HTMLButtonElement>("button.zc-office-mode")!.click());
  expect(el.querySelector("[data-word-part-index='2'] .zc-office-document")?.textContent).toBe("Recovered");
  expect(el.querySelector("[data-word-total]")).toBeNull();
  await scroll(1200);
  expect(el.querySelector("[data-word-part-index='1'] .zc-office-document")?.textContent).toBe("Plain text");
  expect(request).toHaveBeenCalledTimes(4);
});

it("keeps the current Word page interactive during a slow read and discards superseded scroll requests", async () => {
  let release!: (value: typeof data) => void;
  const request = vi.fn(async () => wordReply("Current", textOnly))
    .mockImplementationOnce(() => new Promise((resolve) => { release = resolve; }));
  await openWord(request);
  const scroll = scrollWord();
  const first = el.querySelector(".zc-office-page");
  await scroll(400);
  expect(el.querySelector(".zc-office-page")).toBe(first);
  expect(el.querySelector("[data-word-loading=true]")).not.toBeNull();
  expect(el.querySelector("[data-slide-loading]")).toBeNull();
  expect(first?.hasAttribute("inert")).toBe(false);
  expect(first?.textContent).toContain("First1");
  expect(el.querySelector('.zc-word-wait[role="status"]')).not.toBeNull();
  await scroll(3100);
  await scroll(5400);
  await act(async () => release(wordReply("Obsolete", wordFlow("Obsolete", 1, 2))));
  expect(request).toHaveBeenCalledTimes(2);
  expect(request).toHaveBeenLastCalledWith({ ...identity, assetToken: pageKey(5) });
  expect(el.querySelector("[data-word-loading]")).toBeNull();
  expect(el.querySelector("[data-word-part-index='4'] .zc-office-document")?.textContent).toBe("Current");
  expect(el.textContent).not.toContain("Obsolete");
});

it("bounds mounted Word layouts, keeps oversized flows out of the DOM and restores earlier pages", async () => {
  const request = vi.fn(async () => wordReply("Oversized", wordFlow("Too many", 513)))
    .mockResolvedValueOnce(wordReply("Second", wordFlow("Second", 64)));
  await openWord(request);
  const scroll = scrollWord();
  act(() => el.querySelector<HTMLButtonElement>("[data-office-find]")!.click());
  expect(el.querySelector("input[type=search]")).toBe(document.activeElement);
  await scroll(1200);
  expect(el.querySelectorAll("[data-word-part-index='1'] .zc-word-page")).toHaveLength(64);
  expect(el.querySelector(".zc-word-navigation option:last-child")?.textContent).toBe("第 66 页");
  await scroll(3100);
  expect(el.querySelector("[data-word-slot='0']")?.getAttribute("style")).toContain("1200px");
  expect(el.querySelector(".zc-word-page")).toBeNull();
  expect(el.querySelector(".zc-office-document")?.textContent).toBe("Oversized");
  expect(el.querySelectorAll("[data-word-part-index]").length).toBeLessThanOrEqual(4);
  await scroll(0);
  expect(el.querySelectorAll(".zc-word-page")).toHaveLength(2);
});


async function findWord(value: string) {
  const field = el.querySelector<HTMLInputElement>(".zc-preview-reader-tools input")!;
  act(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(field, value);
    field.dispatchEvent(new Event("input", { bubbles: true }));
  });
  return field;
}

async function until(check: () => boolean) {
  for (let i = 0; i < 100 && !check(); i++)
    await act(async () => { await new Promise((done) => setTimeout(done, 8)); });
  expect(check()).toBe(true);
}

it("finds literal text across Word runs and parts, keeps focus and jumps by global page", async () => {
  const split = {
    ...wordFlow("B"),
    pages: [{ k: "", c: [{ k: "p", c: [
      { k: "r", c: [{ k: "t", t: "跨样式A[" }] },
      { k: "r", c: [{ k: "t", t: "1]中文" }] },
    ] }] }],
  };
  const request = vi.fn(async ({ assetToken }: { assetToken: string }) =>
    assetToken === pageKey(2) ? wordReply("A[1]中文", split) : wordReply("a[1]中文", wordFlow("a[1]中文", 2, 3))
  );
  await openWord(request, wordFlow("First", 2), "v", 3);
  act(() => el.querySelector<HTMLButtonElement>("[data-office-find]")!.click());
  const field = await findWord("a[1]中文");
  const selected = () => el.querySelector(".zc-office-page mark");
  const status = () => el.querySelector(".zc-preview-reader-tools [role=status]")?.textContent;
  await until(() => status() === "1 / 3" && !!el.querySelector("[data-word-total='5']"));
  expect(document.activeElement).toBe(field);
  expect(Array.from(el.querySelectorAll("mark"), node => node.textContent).join("")).toBe("A[1]中文");
  expect(selected()?.closest("[data-word-part-index]")?.getAttribute("data-word-part-index")).toBe("1");
  expect(request.mock.calls.some(([a]) => a.assetToken === id(3))).toBe(false);
  await act(async () => { field.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", shiftKey: true, bubbles: true })); });
  expect(status()).toBe("3 / 3");
  expect(selected()?.textContent).toBe("a[1]中文");
  expect(selected()?.closest("[data-word-part-index]")?.getAttribute("data-word-part-index")).toBe("2");
  expect(document.activeElement).toBe(field);
  await act(async () => { field.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); });
  expect(status()).toBe("1 / 3");
  await findWord("never-found");
  expect(status()).toBe("没有匹配项");
  expect(selected()).toBeNull();
  const pages = el.querySelector<HTMLSelectElement>("[data-word-total]")!;
  await act(async () => {
    pages.value = "4";
    pages.dispatchEvent(new Event("change", { bubbles: true }));
  });
  expect(el.querySelector("[data-word-total]")?.getAttribute("aria-label")).toBe("第 5 / 5 页");
  await flip("上一页");
  expect(el.querySelector("[data-word-total]")?.getAttribute("aria-label")).toBe("第 4 / 5 页");
  await flip("上一页");
  expect(el.querySelector("[data-word-total]")?.getAttribute("aria-label")).toBe("第 3 / 5 页");
  await flip("下一页");
  expect(el.querySelector("[data-word-total]")?.getAttribute("aria-label")).toBe("第 4 / 5 页");
});

it("continues multilevel Word lists after jumping over a part, finding text and revisiting earlier pages", async () => {
  const item = (text: string, list: string, level = "0") => ({
    k: "p", c: [
      { k: "pPr", c: [{ k: "numPr", c: [
        { k: "numId", a: { val: list } }, { k: "ilvl", a: { val: level } },
      ] }] },
      { k: "r", c: [{ k: "t", t: text }] },
    ],
  });
  const flow = (...items: ReturnType<typeof item>[]) => ({
    pages: [{ k: "", c: [
      ...items,
      { k: "sectPr", c: [{ k: "headerReference", a: { id: "h", type: "default" } }] },
      { k: "header", a: { id: "h" }, c: [item("Heading", "2")] },
    ] }],
    styles: [
      { k: "numberLevel", a: { id: "2", lvl: "0", type: "decimal", start: "10", val: "%1)" } },
      { k: "numberLevel", a: { id: "2", lvl: "1", type: "lowerLetter", start: "1", val: "%1.%2)" } },
      { k: "numberLevel", a: { id: "9", lvl: "0", type: "decimal", start: "1", val: "%1)" } },
    ],
    incomplete: true,
  });
  const opening = flow(item("Begin", "2"), item("Child", "2", "1"));
  const middle = flow(item("Independent", "9"));
  const tail = flow(item("Next", "2", "1"), item("Last", "2"), item("Reset", "2", "1"), item("Other", "9"));
  const request = vi.fn(async ({ assetToken }: { assetToken: string }) =>
    assetToken === pageKey(2) ? wordReply("Middle", middle) : wordReply("Tail", tail)
  );
  const markers = () => Array.from(el.querySelectorAll(".zc-office-page .zc-word-body .zc-word-marker"),
    n => n.textContent);
  await openWord(request, opening, "list", 3);
  expect(markers()).toEqual(["10)", "10.a)"]);
  act(() => el.querySelector<HTMLButtonElement>("[data-office-find]")!.click());
  await findWord("Last");
  await until(() => !!el.querySelector("[data-word-total='3']") && !!el.querySelector(".zc-word-body mark"));
  expect(markers()).toEqual(["10.b)", "11)", "11.a)", "2)"]);
  expect(el.querySelector(".zc-word-header .zc-word-marker")?.textContent).toBe("10)");
  expect(el.querySelector(".zc-word-body mark")?.textContent).toBe("Last");
  await findWord("");
  await jump(1);
  expect(markers()).toEqual(["10)", "10.a)"]);
  await jump(2);
  expect(markers()).toEqual(["1)"]);
  await jump(3);
  expect(markers()).toEqual(["10.b)", "11)", "11.a)", "2)"]);
});

it("indexes alternating Word headers at the same continuous page number as the visible part", async () => {
  const tail = wordFlow("Tail");
  const refs = ["default", "even"].map(type => ({ k: "headerReference", a: { type, id: type } }));
  const page = { k: "", c: [
    ...tail.pages[0].c,
    { k: "sectPr", c: refs },
    { k: "evenAndOddHeaders" },
    ...refs.map(({ a }) => ({
      k: "header", a: { id: a.id }, c: [{ k: "p", c: [{ k: "r", c: [
        { k: "t", t: a.type === "even" ? "Verso" : "Recto" }, { k: "pageNumber" },
      ] }] }],
    })),
  ] };
  const request = vi.fn(async () => wordReply("Tail", { ...tail, pages: [page] }));
  await openWord(request, wordFlow("Cover"), "v", 2);
  act(() => el.querySelector<HTMLButtonElement>("[data-office-find]")!.click());
  await findWord("Verso");
  await until(() => !!el.querySelector(".zc-word-header mark"));
  expect(el.querySelector(".zc-word-header")?.textContent).toBe("Verso2");
  expect(el.querySelector("[data-word-total]")?.getAttribute("aria-label")).toBe("第 2 / 2 页");
  await findWord("Recto");
  expect(el.querySelector(".zc-preview-reader-tools [role=status]")?.textContent).toBe("没有匹配项");
});

it("keeps partial Word search explicit, then retries only missing parts and recovers the page count", async () => {
  const request = vi.fn(async () => wordReply("Recovered", wordFlow("Recovered", 3)))
    .mockRejectedValueOnce(new Error("unavailable"));
  await openWord(request, wordFlow("First", 2), "v", 2);
  act(() => el.querySelector<HTMLButtonElement>("[data-office-find]")!.click());
  await findWord("Recovered");
  const status = () => el.querySelector(".zc-preview-reader-tools [role=status]")?.textContent;
  await until(() => !!status()?.includes("仅部分内容可查找"));
  expect(status()).not.toContain("没有匹配项");
  expect(el.querySelector("[data-word-total]")).toBeNull();
  const retry = [...el.querySelectorAll("button")].find(b => b.textContent === "重试未加载的内容");
  act(() => retry!.click());
  await until(() => status() === "1 / 3" && !!el.querySelector("[data-word-total='5']"));
  expect(el.querySelector("mark")?.textContent).toBe("Recovered");
});


it("tracks a matched Word page when the previous page remains visible above it", async () => {
  const request = vi.fn(async () => wordReply("Tail", wordFlow("Tail")));
  await openWord(request, wordFlow("Line", 2), "v", 2);
  act(() => el.querySelector<HTMLButtonElement>("[data-office-find]")!.click());
  const box = el.querySelector<HTMLElement>(".zc-office-page")!;
  box.getBoundingClientRect = () => new DOMRect(0, 10, 420, 520);
  const rect = HTMLElement.prototype.getBoundingClientRect;
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    if (this.tagName === "MARK") return new DOMRect(20, 284, 48, 12);
    return rect.call(this);
  });
  await findWord("Line2");
  await until(() => el.querySelector<HTMLSelectElement>("[data-word-total]")?.value === "1");
  expect(el.querySelector("mark")?.textContent).toBe("Line2");
});

it("announces a missing picture on its own slide without flagging embedded vectors", async () => {
  const picture = (...c: unknown[]) => ({ k: "", c: [{ k: "pic", c: [{ k: "blip", c }] }] });
  const vector = {
    k: "vector", a: { x: "0", y: "0", w: "12", h: "12" },
    c: [{ k: "vectorPath", a: { fill: "none", stroke: "#102030", width: "1", type: "even" }, t: "M0 0L12 12" }],
  };
  await mount(async () => data, parseOfficeLayout({
    pages: [page(1), picture(), picture(vector)], styles: [], incomplete: true,
  }));
  const warning = () => el.querySelector(".zc-office-missing-picture");
  expect(warning()).toBeNull();
  await flip();
  expect(warning()?.textContent).toBe("图片未显示");
  expect(el.querySelector(".zc-office-mode")?.getAttribute("aria-label")).toContain("无法显示此图片");
  await flip();
  expect(warning()).toBeNull();
  expect(el.querySelector(".zc-office-picture svg")).not.toBeNull();
});
