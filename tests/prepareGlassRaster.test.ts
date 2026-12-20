// @vitest-environment happy-dom
import { afterEach, expect, it, vi } from "vitest";
import { prepareGlassRaster } from "../src/appearance/prepareGlassRaster";

function setup(budget = 40) {
  vi.useFakeTimers();
  const wallpaper = document.createElement("div");
  document.body.append(wallpaper);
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
  vi.advanceTimersByTime(460);
  const layer = wallpaper.previousElementSibling as HTMLElement;
  expect(layer.inert).toBe(true);
  expect(layer.getAttribute("aria-hidden")).toBe("true");
  expect(layer.style.pointerEvents).toBe("none");
  vi.runAllTimers();
  expect(wallpaper.previousElementSibling).toBeNull();
  expect(prepareGlassRaster(wallpaper)).toBeUndefined();
});

it.each([0, 450, 460])("cancels on entry at %i ms", elapsed => {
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
  Object.assign(light, { animate: () => ({ cancel }) });
  prepareGlassRaster(wallpaper);
  vi.advanceTimersByTime(460);
  expect(cancel).not.toHaveBeenCalled();
  lens.dispatchEvent(new Event(type, { bubbles: true }));
  expect(cancel).toHaveBeenCalledTimes(2);
  vi.runAllTimers();
});
