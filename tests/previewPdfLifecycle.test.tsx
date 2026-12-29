// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { makeTranslator } from "../src/i18n";
import { PdfPreviewRenderer } from "../src/views/fileLibrary/preview/renderers/PdfPreviewRenderer";
import { PreviewFailureAction } from "../src/views/fileLibrary/preview/PreviewOpenExternal";

const getDocument = vi.hoisted(() => vi.fn());
vi.mock("../src/views/fileLibrary/preview/renderers/pdfRangeTransport", () => ({
  getDocument,
  PDF_RANGE_CHUNK_BYTES: 1024 * 1024,
  GlobalWorkerOptions: {},
  PreviewPdfRangeTransport: class {
    abort() {}
    setErrorHandler() {}
  }
}));

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;
const representation = { family: "pdf", assetToken: "pdf-token", mediaType: "application/pdf", lengthBytes: 10_000_000 } as const;
const capabilities = {
  canSearch: false, canZoom: true, canPlayback: false, canSelectText: false,
  canNavigateInternal: false, canNavigateSiblings: true, canOpenExternal: true,
  canReveal: false, canRequestMaterialization: false
};
const envelope = { representation, capabilities, completeness: "complete" as const, warnings: [], sourceVersion: "v1" };
const source = {
  key: "pdf", generation: "query", previewSource: { kind: "managed", fileId: "pdf" },
  displayName: "report.pdf", entryKind: "file", source: "library"
} as const;
const snapshot = {
  source: source.previewSource, previewId: "preview", requestId: "request", sessionId: "session",
  state: "ready", sourceVersion: "v1", hostKind: "zen_floating", representation: envelope,
  effectiveCapabilities: capabilities
} as const;
const observers = new Map<number, (visible: boolean[]) => void>();
let host: HTMLElement;
let root: Root;

beforeEach(() => {
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(416);
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(600);
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    return new DOMRect(0, 760 * (Number(this.dataset.previewPdfPage ?? 1) - 1), 400, 760);
  });
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({ drawImage: vi.fn() } as unknown as CanvasRenderingContext2D);
  vi.stubGlobal("IntersectionObserver", class {
    constructor(private receive: (entries: { isIntersecting: boolean }[]) => void) {}
    observe(el: HTMLElement) {
      observers.set(Number(el.dataset.previewPdfPage), states => this.receive(states.map(isIntersecting => ({ isIntersecting }))));
    }
    disconnect() {}
  });
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
  observers.clear();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function page() {
  return {
    cleanup: vi.fn(),
    getViewport: ({ scale }: { scale: number }) => ({ width: 400 * scale, height: 1200 * scale }),
    render: vi.fn(() => ({ promise: Promise.resolve(), cancel: vi.fn() }))
  };
}

async function open(getPage: (index: number) => Promise<ReturnType<typeof page>>, offerOpen = true) {
  getDocument.mockReturnValue({ promise: Promise.resolve({ numPages: 3, getPage }), destroy: vi.fn(async () => {}) });
  const onPdfPresentationState = vi.fn();
  await act(async () => {
    root.render(
      <PreviewFailureAction.Provider value={offerOpen ? <button data-offer>Open</button> : null}>
        <PdfPreviewRenderer {...{ representation, source, snapshot, envelope, onPdfPresentationState }}
          t={makeTranslator("en")} requestPreviewAsset={vi.fn()} />
      </PreviewFailureAction.Provider>
    );
  });
  await act(async () => { await vi.dynamicImportSettled(); });
  expect(observers.size).toBe(3);
  return onPdfPresentationState;
}

const frame = (index: number) => host.querySelector<HTMLElement>('.zc-preview-pdf-page[data-preview-pdf-page="' + index + '"]')!;
const nearby = (index: number, ...states: boolean[]) => act(async () => { observers.get(index)!(states); });

it("does not rasterize a late offscreen page and keeps its measured height on return", async () => {
  const first = page();
  let resolve!: (p: typeof first) => void;
  const delayed = new Promise<typeof first>(done => { resolve = done; });
  const load = vi.fn(() => delayed);
  await open(load);
  await nearby(1, true, false);
  expect(load).not.toHaveBeenCalled();
  await nearby(1, true);
  await nearby(1, false);
  await act(async () => { resolve(first); });
  expect(first.render).not.toHaveBeenCalled();
  expect(first.cleanup).toHaveBeenCalledOnce();
  expect(frame(1).querySelector("canvas")).toBeNull();
  expect(frame(1).style.minHeight).toBe("1200px");
  await nearby(1, true);
  expect(frame(1).dataset.previewPdfPageState).toBe("rendered");
  expect(first.render).toHaveBeenCalledOnce();
  await nearby(1, false);
  expect(frame(1).style.minHeight).toBe("1200px");
  expect(frame(1).querySelector("canvas")).toBeNull();
});

it("reuses a pending page across a short reversal and cancels its drawing after leaving", async () => {
  const first = page();
  let resolve!: (p: typeof first) => void;
  const load = vi.fn(() => new Promise<typeof first>(done => { resolve = done; }));
  let finish!: () => void;
  const cancel = vi.fn();
  first.render.mockReturnValueOnce({ promise: new Promise<void>(done => { finish = done; }), cancel });
  await open(load);
  await nearby(1, true);
  await nearby(1, false);
  await nearby(1, true);
  expect(load).toHaveBeenCalledOnce();
  await act(async () => { resolve(first); });
  expect(frame(1).dataset.previewPdfPageState).toBe("rendering");
  await nearby(1, false);
  expect(cancel).toHaveBeenCalledOnce();
  expect(first.cleanup).toHaveBeenCalledOnce();
  await act(async () => finish());
  expect(frame(1).dataset.previewPdfPageState).toBe("deferred");
  expect(frame(1).querySelector("canvas")).toBeNull();
});

it.each([true, false])("keeps other pages readable and shares one host action for nearby failures (allowed %s)", async allowed => {
  const broken = page();
  broken.render.mockImplementation(() => ({ promise: Promise.reject(new Error("render")), cancel: vi.fn() }));
  const publish = await open(async index => {
    if (index === 1) throw new Error("getPage");
    return index === 2 ? broken : page();
  }, allowed);
  await nearby(1, true);
  expect(publish).toHaveBeenCalledWith(expect.any(String), "failed");
  await nearby(2, true);
  await nearby(3, true);
  expect(host.querySelectorAll(".zc-preview-pdf-page-error")).toHaveLength(2);
  expect(frame(3).dataset.previewPdfPageState).toBe("rendered");
  expect(host.querySelectorAll("[data-offer]")).toHaveLength(allowed ? 1 : 0);
  await nearby(1, false);
  expect(host.querySelectorAll("[data-offer]")).toHaveLength(allowed ? 1 : 0);
  await nearby(2, false);
  expect(host.querySelectorAll("[data-offer]")).toHaveLength(0);
});

it("survives a synchronous draw error and removes the action after a successful retry", async () => {
  const first = page();
  first.render.mockImplementationOnce(() => { throw new Error("draw failed"); });
  const publish = await open(async () => first);
  await nearby(1, true);
  expect(frame(1).dataset.previewPdfPageState).toBe("failed");
  expect(host.querySelector("[data-offer]")).not.toBeNull();
  await nearby(1, false);
  await nearby(1, true);
  expect(publish).toHaveBeenLastCalledWith(expect.any(String), "ready");
  expect(host.querySelector("[data-offer]")).toBeNull();
  expect(frame(1).dataset.previewPdfPageState).toBe("rendered");
});
