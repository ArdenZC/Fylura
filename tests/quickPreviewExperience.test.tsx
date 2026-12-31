// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { makeTranslator } from "../src/i18n";
import { pdfBitmapSize, pdfFitScale } from "../src/views/fileLibrary/preview/renderers/PdfPreviewRenderer";
import type { OfficeLayout } from "../src/types/fileWorkspace";
import { OfficeReadingView } from "../src/views/fileLibrary/preview/OfficeReadingView";
import { cropBounds, cropHandle, moveCrop, exportGeometry, editedSize, imagePoint, paintEdits } from "../src/views/fileLibrary/preview/imageEdits";
import { previewArrowDirection } from "../src/views/fileLibrary/preview/previewSiblingNavigation";
import { PreviewExperienceController } from "../src/views/fileLibrary/preview/previewExperienceController";
import type { PreviewSourceProjection } from "../src/views/fileLibrary/preview/previewSource";
import { selectedWindow, useWorkspacePreview } from "../src/views/fileLibrary/preview/useSelectedPreview";

vi.mock("../src/views/fileLibrary/preview/usePreviewShortcut", () => ({ usePreviewShortcut() {} }));

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;
const t = makeTranslator("zh");
let container: HTMLDivElement;
let root: Root;
beforeEach(() => {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});
afterEach(() => {
  act(() => root.unmount());
  container.remove();
});

const props = { selectable: true, canZoom: true, canSearch: true, completeness: "complete", zh: true, t };

it("keeps headings, table columns and inert text in the Word reading view", () => {
  act(() => root.render(<OfficeReadingView {...props} format="docx"
    text={"# 预算\n## 成本\n<img src=x>\n甲\t乙\t\nA\t10\t\n"} />));
  expect(container.querySelector("h2")?.textContent).toBe("预算");
  expect(container.querySelector("h3")?.textContent).toBe("成本");
  expect(container.querySelector("img")).toBeNull();
  expect(container.querySelector("p")?.textContent).toBe("<img src=x>");
  expect(container.querySelectorAll("tr")).toHaveLength(2);
  expect(container.querySelectorAll("td")[3].textContent).toBe("10");
});

it("preserves spreadsheet addresses and bounds the grid for far-away cells", () => {
  act(() => root.render(<OfficeReadingView {...props} format="xlsx"
    text={"[总览]\nA1\t收入\nC1\t金额\nC8\t25\n\f[附表]\nXFD1048576\t99\n"} />));
  expect(container.querySelector("option")?.textContent).toBe("总览");
  expect(Array.from(container.querySelectorAll("tbody tr:first-child td"), x => x.textContent)).toEqual(["收入", "", "金额"]);
  expect(container.querySelector("tbody tr:last-child th")?.textContent).toBe("8");
  act(() => container.querySelector<HTMLButtonElement>('[aria-label="下一页"]')!.click());
  expect(container.querySelector("tbody th")?.textContent).toBe("XFD1048576");
  expect(container.querySelectorAll("td")).toHaveLength(1);
});

it("displays one slide at a time and distinguishes partial content", () => {
  act(() => root.render(<OfficeReadingView {...props} format="pptx" completeness="partial" text={"开场\n摘要\f结论\n正文"} />));
  expect(container.querySelector("[data-preview-partial]")).toBeTruthy();
  expect(container.querySelector("h2")?.textContent).toBe("开场");
  act(() => container.querySelector<HTMLButtonElement>('[aria-label="下一页"]')!.click());
  expect(container.querySelector("h2")?.textContent).toBe("结论");
  expect(container.querySelector(".zc-office-slide")?.textContent).not.toContain("摘要");
});

it.each(["xlsx", "pptx"] as const)("leaves focus on the %s page selector while Find stays open", format => {
  const text = format === "xlsx" ? "[A]\nA1\tOne\f[B]\nA1\tTwo" : "One\fTwo";
  act(() => root.render(<OfficeReadingView {...props} format={format} text={text} />));
  act(() => container.querySelector<HTMLButtonElement>("[data-office-find]")!.click());
  expect(document.activeElement).toBe(container.querySelector("input[type=search]"));
  const picker = container.querySelector<HTMLSelectElement>(".zc-office-pages select")!;
  picker.focus();
  act(() => {
    picker.value = "1";
    picker.dispatchEvent(new Event("change", { bubbles: true }));
  });
  expect(container.querySelector(".zc-office-page")?.textContent).toContain("Two");
  expect(document.activeElement).toBe(picker);
  expect(container.querySelector(".zc-preview-reader-tools")?.hasAttribute("hidden")).toBe(false);
});

it("reveals sheet matches after sizing and keeps Escape inside Find at a zoom limit", () => {
  const layout: OfficeLayout = { incomplete: false, styles: [], pages: [{ k: "", c: [{ k: "sheetView" }] }] };
  let onResize: (() => void) | undefined;
  const disconnect = vi.fn();
  vi.stubGlobal("ResizeObserver", class {
    constructor(private callback: () => void) {}
    observe() { onResize = this.callback; }
    disconnect = disconnect;
  });
  try {
    act(() => root.render(<OfficeReadingView {...props} format="xlsx" layout={layout} text={"[Sales]\nB8\tEnd"} />));
    const toggle = container.querySelector<HTMLButtonElement>("[data-office-find]")!;
    act(() => toggle.click());
    const input = container.querySelector("input")!;
    act(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, "End");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    const minus = container.querySelector<HTMLButtonElement>(".zc-preview-reader-tools div button")!;
    for (let i = 0; i < 4; i++) act(() => minus.click());
    expect(minus.getAttribute("aria-disabled")).toBe("true");
    expect(document.activeElement).toBe(minus);
    expect(container.textContent).toContain("70%");
    const hit = container.querySelector<HTMLElement>(".zc-layout-sheet mark")!;
    hit.scrollIntoView = vi.fn();
    onResize?.();
    expect(hit.scrollIntoView).toHaveBeenCalledOnce();
    disconnect.mockClear();
    act(() => { minus.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })); });
    expect(disconnect).toHaveBeenCalled();
    expect(container.querySelector("mark")).toBeNull();
    expect(document.activeElement).toBe(toggle);
  } finally {
    vi.unstubAllGlobals();
  }
});

it("keeps arrow navigation out of find, IME, editing, and scrollable controls", () => {
  const input = document.createElement("input");
  container.append(input);
  function direction(target: HTMLElement, init: KeyboardEventInit = {}) {
    const event = new KeyboardEvent("keydown", {key: "ArrowRight", ...init});
    target.dispatchEvent(event);
    return previewArrowDirection(event);
  }
  expect(direction(container)).toBe("next");
  expect(direction(container, {key:"ArrowLeft"})).toBe("previous");
  expect(direction(input)).toBeNull();
  expect(direction(container, {isComposing: true})).toBeNull();
  expect(direction(container, {shiftKey: true})).toBeNull();
  expect(direction(container, {altKey: true})).toBeNull();
  container.dataset.previewEditing = "true";
  expect(direction(container)).toBeNull();
  delete container.dataset.previewEditing;
  container.className = "zc-preview-sheet";
  Object.defineProperty(container, "scrollWidth", {value: 950});
  expect(direction(container)).toBeNull();
});

it("starts with the focused selection, skips unselected rows, and restores navigation on reopen", async () => {
  const items = ["A","B","C"].map((id): PreviewSourceProjection => ({
    source:"library", key:id, generation:"g", displayName:id, entryKind:"file",
    previewSource:{kind:"managed", fileId:id}
  }));
  const move = vi.fn(() => true);
  const controller = new PreviewExperienceController({
    createPreview: () => new Promise(() => {})
  } as unknown as ConstructorParameters<typeof PreviewExperienceController>[0]);
  let open!: () => boolean;
  function Harness({selected}: {selected: PreviewSourceProjection[]}) {
    const { handleSpace } = useWorkspacePreview(controller, items[2], {
      source:"library", currentKey:"C", generation:"g", currentIndex:2, loadedCount:3, hasMore:false, move
    }, selected, false);
    open = () => handleSpace(items[2], container);
    return null;
  }
  act(() => root.render(<Harness selected={[items[0],items[2]]} />));
  expect(open()).toBe(true);
  expect(controller.getState().navigation).toMatchObject({currentIndex:1, loadedCount:2});
  expect(await controller.moveSibling("previous")).toBe(true);
  expect(controller.getState().source?.key).toBe("A");
  expect(move).not.toHaveBeenCalled();
  controller.close();
  act(() => root.render(<Harness selected={[items[2]]} />));
  expect(open()).toBe(true);
  expect(controller.getState().navigation?.loadedCount).toBe(3);
  controller.close();
  expect(open()).toBe(true);
  expect(await controller.moveSibling("previous")).toBe(true);
  expect(move).toHaveBeenCalledWith("previous");
  controller.close();
});

it("includes a distant focused row in a bounded multi-selection", () => {
  const selected = Array.from({length:1200}, (_, i) => i);
  const result = selectedWindow(selected, value => value === 1198);
  expect(result.length).toBe(200);
  expect(result).toContain(1198);
  expect(selected[0]).toBe(0);
});

it("maps a reverse drag to bitmap pixels and applies crops after rotation without intermediate bitmaps", () => {
  const size = {width:1000,height:1600};
  const rect = {left:10,top:5,width:500,height:800} as DOMRect;
  const crop = cropBounds(imagePoint(rect,size,460,485),imagePoint(rect,size,60,85));
  expect(crop).toEqual({kind:"crop",x:100,y:160,width:800,height:800});
  expect(cropHandle(crop, {x:898,y:959}, 6)).toEqual({x:100,y:160});
  expect(moveCrop(crop,{x:2000,y:-900},size)).toEqual({...crop,x:200,y:0});
  const original = {width:1600,height:1000};
  const commands = [{kind:"rotate"} as const,crop];
  expect(editedSize(original, commands)).toEqual({width:800,height:800});
  expect(exportGeometry(original, [4800,3000], commands)).toEqual({turns:1,crop:[300,480,2400,2400]});
  expect(exportGeometry(original, [4800,3000], [...commands,{kind:"rotate"}])).toEqual({
    turns:2,crop:[1920,300,2400,2400]
  });
  expect(exportGeometry(original, [4801,3000], [{kind:"rotate"},{kind:"rotate"},{kind:"rotate"},{kind:"rotate"}]))
    .toEqual({turns:0,crop:[0,0,4801,3000]});
  const context = {resetTransform:vi.fn(), clearRect:vi.fn(), scale:vi.fn(), save:vi.fn(), restore:vi.fn(),
    translate:vi.fn(), rotate:vi.fn(), drawImage:vi.fn()};
  const canvas = {getContext:()=>context} as unknown as HTMLCanvasElement;
  paintEdits(canvas,{naturalWidth:1600,naturalHeight:1000} as HTMLImageElement,commands);
  expect(context.translate.mock.calls).toEqual([[-100,-160],[1000,0]]);
  expect(context.drawImage).toHaveBeenCalledTimes(1);
  expect(canvas.width).toBe(800);
});

it("fits wide PDF pages into a narrow pane and limits physical canvas allocations", () => {
  const landscape = {width: 2400, height: 1200};
  expect(pdfFitScale(landscape, {width: 256, height: 400}, "fit-width")).toBe(.1);
  expect(pdfFitScale(landscape, {width: 1216, height: 272}, "fit-page")).toBe(.2);
  const result = pdfBitmapSize({width: 8000, height: 12000}, 2)!;
  expect(result.width * result.height).toBeLessThanOrEqual(8000000);
  expect(result.height).toBeLessThanOrEqual(8192);
  expect(pdfBitmapSize({width: 1, height: Infinity}, 2)).toBeNull();
});

it("keeps Word page breaks within a styled run and hides the search row until requested", () => {
  const layout: OfficeLayout = {incomplete:false, styles:[], pages:[{k:"",c:[
    {k:"p",c:[{k:"r",c:[{k:"rPr",c:[{k:"b"}]}, {k:"t",t:"第一页"}, {k:"br",a:{type:"page"}},
      {k:"lastRenderedPageBreak"}, {k:"t",t:"<img src=x>"}]}]},
    {k:"sectPr",c:[{k:"pgSz",a:{w:"12000",h:"16500"}}]}
  ]}]};
  act(() => root.render(<OfficeReadingView {...props} format="docx" text="重排文本" layout={layout}/>));
  const pages = container.querySelectorAll<HTMLElement>(".zc-word-page");
  expect(Array.from(pages,p=>p.textContent)).toEqual(["第一页","<img src=x>"]);
  expect(pages[1].style.width).toBe("800px");
  expect(pages[1].querySelector("span")?.style.fontWeight).toBe("700");
  expect(container.querySelector("img")).toBeNull();
  expect(container.querySelector<HTMLElement>(".zc-preview-reader-tools")?.hidden).toBe(true);
  act(()=>container.querySelector<HTMLButtonElement>("[data-office-find]")!.click());
  expect(document.activeElement).toBe(container.querySelector('input[type=search]'));
  act(()=>container.querySelector<HTMLButtonElement>(".zc-office-mode")!.click());
  expect(container.querySelector(".zc-office-document")?.textContent).toBe("重排文本");
});

it("uses the worksheet's actual column sizes and cell spans for merged headings", () => {
  const layout: OfficeLayout = {incomplete:false,styles:[],pages:[{k:"",c:[
    {k:"col",a:{min:"1",max:"1",width:"18"}},{k:"mergeCell",a:{ref:"A1:B1"}}
  ]}]};
  act(()=>root.render(<OfficeReadingView {...props} format="xlsx" layout={layout}
    text={"[一季度]\nA1\t季度合计\nB2\t19"}/>));
  expect(container.querySelector<HTMLTableCellElement>("tbody td")?.colSpan).toBe(2);
  expect(container.querySelector<HTMLElement>("colgroup col:nth-child(2)")?.style.width).toBe("131px");
  expect(container.querySelector("tbody tr:last-child td:last-child")?.textContent).toBe("19");
});

it("displays typed worksheet dates and percentages without converting numeric-looking text", () => {
  const layout: OfficeLayout = {incomplete:false,styles:[
    {k:"workbookPr",a:{date1904:"1"}},{k:"numFmt",a:{numFmtId:"166",formatCode:"yyyy-mm-dd"}},
    {k:"cellXfs",c:[{k:"xf",a:{numFmtId:"166"}},{k:"xf",a:{numFmtId:"10"}}]}
  ], pages:[{k:"",c:[{k:"row",c:[
    {k:"c",a:{r:"A1",t:"n"}},{k:"c",a:{r:"B1",s:"1"}},{k:"c",a:{r:"C1",s:"1",t:"s"}}
  ]}]}]};
  act(()=>root.render(<OfficeReadingView {...props} format="xlsx" layout={layout}
    text={"[汇总]\nA1\t0\nB1\t0.125\nC1\t001"}/>));
  expect(Array.from(container.querySelectorAll("tbody td"),e=>e.textContent)).toEqual(["1904-01-01","12.50%","001"]);
});

it("fetches distinct pictures before expiry and releases them when leaving a document", async () => {
  const pic = (id: string) => ({
    k: "pic", c: [{ k: "blip", a: { token: id, mime: "image/png" } }]
  });
  const layout: OfficeLayout = { incomplete: false, styles: [], pages: [
    { k: "", c: [pic("preview-asset-1")] },
    { k: "", c: [pic("preview-asset-2"), pic("preview-asset-1")] }
  ] };
  const request = vi.fn(async () => ({ mediaType: "image/png", bytes: new Uint8Array([1]) }));
  const assets = { previewId: "preview", requestId: "request", sourceVersion: "v", request };
  const create = vi.spyOn(URL, "createObjectURL").mockReturnValueOnce("blob:one").mockReturnValueOnce("blob:two");
  const revoke = vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
  vi.stubGlobal("IntersectionObserver", undefined);
  try {
    await act(async () => root.render(
      <OfficeReadingView {...props} format="pptx" text={"第一页\f第二页"} assets={assets} layout={layout} />
    ));
    expect(request).toHaveBeenCalledTimes(2);
    expect(request).toHaveBeenCalledWith({
      previewId: "preview", requestId: "request", sourceVersion: "v", assetToken: "preview-asset-2"
    });
    expect(container.querySelector("img")?.getAttribute("src")).toBe("blob:one");
    request.mockRejectedValue(new Error("expired"));
    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="下一页"]')!.click());
    const pages = container.querySelector("select")!;
    expect(pages.options[pages.selectedIndex].textContent).toBe("2 / 2");
    expect(container.querySelector('.zc-office-tools [aria-live="polite"]')?.textContent).toContain("幻灯片 2 / 2");
    expect(Array.from(container.querySelectorAll("img"), n => n.getAttribute("src"))).toEqual(["blob:two", "blob:one"]);
    expect(request).toHaveBeenCalledTimes(2);
    expect(revoke).not.toHaveBeenCalled();
    act(() => root.render(<OfficeReadingView {...props} format="docx" text="另一份文档" />));
    expect(revoke.mock.calls).toEqual([["blob:one"], ["blob:two"]]);
  } finally {
    vi.unstubAllGlobals();
    create.mockRestore();
    revoke.mockRestore();
  }
});
