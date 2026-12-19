// @vitest-environment happy-dom
import { afterEach, expect, it, vi } from "vitest";
import { prepareWorkspaceText } from "../src/utils/prepareWorkspaceText";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function scheduler() {
  let idle: IdleRequestCallback;
  let frame: FrameRequestCallback;
  vi.stubGlobal("requestIdleCallback", (callback: IdleRequestCallback) => { idle = callback; return 12; });
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => { frame = callback; return 13; });
  vi.stubGlobal("cancelIdleCallback", vi.fn());
  vi.stubGlobal("cancelAnimationFrame", vi.fn());
  return {
    run: (budget: number) => idle({ didTimeout: false, timeRemaining: () => budget }),
    next: () => frame(0)
  };
}

it("prepares one inert text batch at a time and cleans up on unmount", () => {
  const { run, next } = scheduler();
  const t = vi.fn(() => "准备浏览文件");
  const stop = prepareWorkspaceText(t);
  try {
    run(1);
    expect(t).not.toHaveBeenCalled();
    next();
    run(5);
    expect(t).toHaveBeenCalledOnce();
    const host = document.body.lastElementChild as HTMLElement;
    expect(host.inert).toBe(true);
    expect(host.getAttribute("aria-hidden")).toBe("true");
    expect(host.textContent).toBe("准备浏览文件");
    next();
    run(5);
    expect(document.body.lastElementChild).toBe(host);
  } finally {
    stop?.();
  }
  expect(document.body.textContent).toBe("");
  expect(cancelAnimationFrame).toHaveBeenCalledWith(13);
  expect(cancelIdleCallback).toHaveBeenCalledWith(12);
});

it("abandons outstanding text work when the startup budget expires", () => {
  const { run, next } = scheduler();
  const now = vi.spyOn(performance, "now").mockReturnValue(0);
  const t = vi.fn(() => "测试");
  const stop = prepareWorkspaceText(t);
  try {
    run(5);
    next();
    now.mockReturnValue(2000);
    run(5);
    expect(t).toHaveBeenCalledOnce();
    expect(document.body.textContent).toBe("");
  } finally {
    stop?.();
  }
});

it("does nothing when the webview has no idle scheduler", () => {
  vi.stubGlobal("requestIdleCallback", undefined);
  expect(prepareWorkspaceText(vi.fn())).toBeUndefined();
});
