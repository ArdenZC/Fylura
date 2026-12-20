// @vitest-environment happy-dom
import { afterEach, expect, it, vi } from "vitest";
import { prepareGlassRaster } from "../src/appearance/prepareGlassRaster";

function setup(budget = 40) {
  vi.useFakeTimers();
  const wallpaper = document.createElement("div");
  document.body.append(wallpaper);
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) =>
    window.setTimeout(() => callback(performance.now()), 16));
  vi.stubGlobal("cancelAnimationFrame", window.clearTimeout.bind(window));
  vi.stubGlobal("requestIdleCallback", (callback: IdleRequestCallback) =>
    window.setTimeout(() => callback({ didTimeout: false, timeRemaining: () => budget }), 1));
  vi.stubGlobal("cancelIdleCallback", window.clearTimeout.bind(window));
  return wallpaper;
}

afterEach(() => {
  document.body.replaceChildren();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

it("prepares once behind the wallpaper and releases the temporary layer", () => {
  const wallpaper = setup();
  prepareGlassRaster(wallpaper);
  vi.advanceTimersByTime(380);
  const layer = wallpaper.previousElementSibling as HTMLElement;
  expect(layer.inert).toBe(true);
  expect(layer.getAttribute("aria-hidden")).toBe("true");
  expect(layer.style.pointerEvents).toBe("none");
  vi.runAllTimers();
  expect(wallpaper.previousElementSibling).toBeNull();
  expect(prepareGlassRaster(wallpaper)).toBeUndefined();
});

it.each([0, 16, 366, 380])("cancels on entry at %i ms", elapsed => {
  const wallpaper = setup();
  const cancel = prepareGlassRaster(wallpaper);
  vi.advanceTimersByTime(elapsed);
  cancel?.();
  expect(vi.getTimerCount()).toBe(0);
  expect(wallpaper.previousElementSibling).toBeNull();
});

it("skips busy frames and forced colors", () => {
  const wallpaper = setup(5);
  prepareGlassRaster(wallpaper);
  vi.runAllTimers();
  expect(prepareGlassRaster(wallpaper)).toBeTypeOf("function");
  vi.stubGlobal("matchMedia", () => ({ matches: true }));
  vi.runAllTimers();
  expect(wallpaper.previousElementSibling).toBeNull();
});

it.each(["pointerdown", "keydown"])("releases the idle lens before %s reaches navigation", type => {
  const wallpaper = setup();
  const lens = document.createElement("span");
  lens.className = "ap-rail-lens";
  const light = document.createElement("span");
  lens.append(light);
  wallpaper.after(lens);
  const cancel = vi.fn();
  Object.assign(lens, { getAnimations: () => [], animate: () => ({ cancel }) });
  const sample = lens.cloneNode(true) as HTMLElement;
  Object.assign(sample, { animate: () => ({ cancel }) });
  Object.assign(sample.firstElementChild!, { animate: () => ({ cancel }) });
  vi.spyOn(lens, "cloneNode").mockReturnValue(sample);
  prepareGlassRaster(wallpaper);
  vi.advanceTimersByTime(380);
  expect(sample.isConnected).toBe(true);
  expect(sample.inert).toBe(true);
  expect(sample.previousElementSibling).toBe(lens);
  expect(sample.style.background).toBe("transparent");
  expect(cancel).not.toHaveBeenCalled();
  lens.dispatchEvent(new Event(type, { bubbles: true }));
  expect(sample.isConnected).toBe(false);
  expect(cancel).toHaveBeenCalledTimes(2);
  vi.runAllTimers();
});

it("retries only after a hidden window becomes visible", () => {
  const wallpaper = setup();
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  const cancel = prepareGlassRaster(wallpaper);
  vi.runAllTimers();
  expect(wallpaper.previousElementSibling).toBeNull();
  hidden.mockRestore();
  document.dispatchEvent(new Event("visibilitychange"));
  vi.advanceTimersByTime(2);
  expect(wallpaper.previousElementSibling).not.toBeNull();
  cancel?.();
});

it("does not start raster preparation after a user gesture", () => {
  const wallpaper = setup();
  prepareGlassRaster(wallpaper);
  vi.advanceTimersByTime(350);
  document.dispatchEvent(new Event("pointerdown"));
  expect(vi.getTimerCount()).toBe(0);
  expect(wallpaper.previousElementSibling).toBeNull();
});

it("prepares the initial paint immediately and permits remount before the first frame", () => {
  const wallpaper = setup();
  const dispose = prepareGlassRaster(wallpaper, true);
  expect(wallpaper.previousElementSibling).not.toBeNull();
  dispose?.();
  expect(wallpaper.previousElementSibling).toBeNull();
  const cancel = prepareGlassRaster(wallpaper, true);
  expect(wallpaper.previousElementSibling).not.toBeNull();
  cancel?.();
  expect(vi.getTimerCount()).toBe(0);
});
