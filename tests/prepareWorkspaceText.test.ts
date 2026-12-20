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
  vi.stubGlobal("requestIdleCallback", vi.fn((callback: IdleRequestCallback) => { idle = callback; return 12; }));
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

it("does nothing when the webview has no idle scheduler", () => {
  vi.stubGlobal("requestIdleCallback", undefined);
  expect(prepareWorkspaceText(vi.fn())).toBeUndefined();
});

it("preserves progress across long frame gaps and limits each batch", () => {
  const clock = vi.spyOn(performance, "now").mockReturnValue(0);
  const { run: tick, next } = scheduler();
  const dispose = prepareWorkspaceText(key => key);
  tick(4);
  expect(document.body.textContent).toBe("fileLibraryBrowseDetachedDesc");
  clock.mockReturnValue(3000);
  next();
  tick(12);
  expect(document.body.firstElementChild?.childElementCount).toBe(3);
  expect(document.body.textContent).toContain("browseLocationsEmptyDesc");
  dispose?.();
  expect(document.body.childElementCount).toBe(0);
});

it("stops scheduling on busy frames and never forces layout", () => {
  const { run: tick, next } = scheduler();
  const dispose = prepareWorkspaceText(key => key);
  for (let i = 0; i < 12; i++) { tick(1); next(); }
  tick(20);
  expect(document.body.childElementCount).toBe(0);
  dispose?.();
});

it("cancels pending visibility work on unmount", () => {
  vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  const { run: tick } = scheduler();
  const dispose = prepareWorkspaceText(key => key);
  tick(10);
  dispose?.();
  document.dispatchEvent(new Event("visibilitychange"));
  expect(window.requestIdleCallback).toHaveBeenCalledTimes(1);
});

it("stages only library text with the initial overview and defers settings", () => {
  const { run } = scheduler();
  const dispose = prepareWorkspaceText(key => key, true);
  expect(document.body.textContent).toContain("browsePlaceDownloads");
  expect(document.body.textContent).not.toContain("languageDesc");
  run(4);
  expect(document.body.textContent).toBe("languageDesc");
  dispose?.();
  expect(document.body.childElementCount).toBe(0);
});

it("pauses Settings text only for library activation and cancels pending work on unmount", () => {
  vi.useFakeTimers();
  const { run } = scheduler();
  const stop = prepareWorkspaceText(key => key, true);
  const button = document.createElement("button");
  const icon = document.createElement("span");
  button.append(icon);
  document.body.append(button);
  try {
    button.dataset.navTarget = "scanner";
    icon.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    button.dataset.navTarget = "library";
    button.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab" }));
    expect(cancelIdleCallback).not.toHaveBeenCalled();
    icon.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    expect(cancelIdleCallback).toHaveBeenCalledWith(12);
    vi.advanceTimersByTime(150);
    button.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    vi.advanceTimersByTime(100);
    expect(requestIdleCallback).toHaveBeenCalledOnce();
    vi.advanceTimersByTime(100);
    expect(requestIdleCallback).toHaveBeenCalledTimes(2);
    run(4);
    expect(document.body.textContent).toBe("languageDesc");
    icon.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    expect(cancelAnimationFrame).toHaveBeenCalledWith(13);
    stop?.();
    vi.advanceTimersByTime(250);
    expect(requestIdleCallback).toHaveBeenCalledTimes(2);
  } finally {
    button.remove();
    stop?.();
    vi.useRealTimers();
  }
  expect(document.body.childElementCount).toBe(0);
});

it("uses bounded frames for Settings and releases the batch when navigation changes", () => {
  const { next } = scheduler();
  const stop = prepareWorkspaceText(key => key, true);
  const button = document.createElement("button");
  button.dataset.navTarget = "settings";
  document.body.append(button);
  try {
    button.dispatchEvent(new PointerEvent("pointerdown", { button: 2, isPrimary: true }));
    expect(cancelIdleCallback).not.toHaveBeenCalled();
    button.dispatchEvent(new PointerEvent("pointerdown", { button: 0, isPrimary: true }));
    expect(cancelIdleCallback).toHaveBeenCalledWith(12);
    next();
    expect(document.body.firstElementChild?.childElementCount).toBe(3);
    expect(document.body.textContent).toContain("languageDesc");
    button.dataset.navTarget = "library";
    button.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    expect(cancelAnimationFrame).toHaveBeenCalledWith(13);
  } finally {
    button.remove();
    stop?.();
  }
  expect(document.body.childElementCount).toBe(0);
});
