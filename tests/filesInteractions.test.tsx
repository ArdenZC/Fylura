// @vitest-environment happy-dom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { fileWorkspaceApi as api } from "../src/api/fileWorkspaceApi";
import { makeTranslator } from "../src/i18n";
import { DragNavigator, type HoverDirectory } from "../src/views/fileLibrary/workbench/DragNavigator";
import { BasketComparison } from "../src/views/fileLibrary/management/BasketComparison";
import { observeTransfer, OPERATION_TIMING } from "../src/views/fileLibrary/management/operationTiming";
import type { BrowseOpenResponse } from "../src/types/fileWorkspace";

afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("only compares two available files and ignores stale completions", async () => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  const t = makeTranslator("en");
  const container = document.createElement("div");
  const root = createRoot(container);
  const files = ["a", "b"].map(id => ({ id, name: "same", path: id + "/same", isDirectory: false, status: "available" as const }));
  const render = (entries: typeof files) => act(() => root.render(<BasketComparison entries={entries} t={t} disabled={false}/>));
  let finish!: (value: "same") => void;
  const compare = vi.spyOn(api, "compareBasket").mockImplementation(() => new Promise(resolve => { finish = resolve; }));
  render([{ ...files[0], isDirectory: true }, files[1]]);
  const button = container.querySelector("button")!;
  expect(button.disabled).toBe(true);
  render(files);
  act(() => button.click());
  expect(compare).toHaveBeenCalledWith(["a", "b"], expect.any(AbortSignal));
  const signal = compare.mock.calls[0][1];
  act(() => button.click());
  expect(signal?.aborted).toBe(true);
  await act(async () => finish("same"));
  expect(container.textContent).not.toContain(t("fmBasketSame"));
  compare.mockResolvedValueOnce("unknown");
  await act(async () => button.click());
  expect(container.textContent).toContain(t("fmBasketUnknown"));
  render(files.slice(0, 1));
  expect(container.textContent).not.toContain(t("fmBasketUnknown"));
  act(() => root.unmount());
});

it("does not enumerate on a fly-by and releases a late drag branch exactly once", async () => {
  vi.useFakeTimers();
  const publish = vi.fn();
  const nav = new DragNavigator(publish);
  const dir: HoverDirectory = {
    sessionId: "source", pathRef: { id: "folder" }, current: () => true, pane: {} as HoverDirectory["pane"], label: "child"
  };
  let finish!: (value: BrowseOpenResponse) => void;
  const open = vi.spyOn(api, "browseBranch").mockImplementation(() => new Promise(resolve => { finish = resolve; }));
  const enumerate = vi.spyOn(api, "browseStartEnumeration");
  const dispose = vi.spyOn(api, "browseDispose").mockResolvedValue();
  nav.hover(dir, 10, 10);
  await vi.advanceTimersByTimeAsync(580);
  nav.hover(undefined, 40, 10);
  await vi.advanceTimersByTimeAsync(100);
  expect(open).not.toHaveBeenCalled();
  nav.hover(dir, 10, 10);
  await vi.advanceTimersByTimeAsync(600);
  expect(open).toHaveBeenCalledWith({ sessionId: "source", pathRef: { id: "folder" } });
  nav.close();
  finish({ sessionId: "late" } as BrowseOpenResponse);
  await vi.advanceTimersByTimeAsync(0);
  expect(dispose).toHaveBeenCalledExactlyOnceWith({ sessionId: "late" });
  expect(enumerate).not.toHaveBeenCalled();
  expect(publish).toHaveBeenLastCalledWith(null);
});

it("diagnoses one 500 ms frame gap and stops after the response window", () => {
  vi.useFakeTimers();
  let clock = 0;
  vi.spyOn(performance, "now").mockImplementation(() => clock);
  const frames = new Map<number, FrameRequestCallback>();
  let id = 0;
  vi.stubGlobal("requestAnimationFrame", (fn: FrameRequestCallback) => { frames.set(++id, fn); return id; });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => frames.delete(id));
  const tick = (ms: number) => {
    const batch = [...frames.values()]; frames.clear(); clock += ms;
    batch.forEach(fn => fn(clock));
  };
  const events: Record<string, unknown>[] = [];
  const handler = (event: Event) => events.push((event as CustomEvent).detail);
  window.addEventListener(OPERATION_TIMING, handler);
  try {
    const timing = observeTransfer("copy");
    tick(499);
    timing.complete();
    tick(500);
    window.dispatchEvent(new Event("keydown"));
    tick(12);
    timing.finish();
    vi.advanceTimersByTime(3000);
    expect(frames.size).toBe(0);
    expect(events.map(event => event.phase)).toEqual(["preview", "completed", "stall", "interaction"]);
    expect(events[2]).toEqual({ action: "copy", phase: "stall", durationMs: 500, elapsedMs: 999 });
    expect(events[3].durationMs).toBe(12);
  } finally {
    window.removeEventListener(OPERATION_TIMING, handler);
  }
});
