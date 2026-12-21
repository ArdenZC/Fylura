// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { stageSettingsLayout } from "../src/views/settings/stageSettingsLayout";

let paint: FrameRequestCallback;
let idle: IdleRequestCallback;
let owner: HTMLElement;
let stop: (() => void) | undefined;

beforeEach(() => {
  owner = document.createElement("div");
  document.documentElement.dataset.appearance = "liquid";
  vi.stubGlobal("innerHeight", 860);
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => { paint = callback; return 1; });
  vi.stubGlobal("requestIdleCallback", (callback: IdleRequestCallback) => { idle = callback; return 2; });
  vi.stubGlobal("cancelIdleCallback", vi.fn());
  vi.stubGlobal("cancelAnimationFrame", vi.fn());
});

afterEach(() => {
  stop?.();
  stop = undefined;
  delete document.documentElement.dataset.appearance;
  vi.unstubAllGlobals();
});

it("releases the first-frame layout after paint even if idle time runs out", () => {
  stop = stageSettingsLayout(owner);
  paint(0);
  expect(owner.hasAttribute("data-settings-first-frame")).toBe(true);
  idle({ didTimeout: true, timeRemaining: () => 0 });
  expect(owner.hasAttribute("data-settings-first-frame")).toBe(false);
});

it.each(["keydown", "pointerdown", "wheel", "scroll", "focusin"])("restores the full layout before %s", type => {
  stop = stageSettingsLayout(owner);
  document.dispatchEvent(new Event(type));
  expect(owner.hasAttribute("data-settings-first-frame")).toBe(false);
  expect(cancelAnimationFrame).toHaveBeenCalledWith(1);
});

it("cancels pending layout on unmount and skips tall or classic views", () => {
  stop = stageSettingsLayout(owner);
  paint(0);
  stop?.();
  expect(cancelIdleCallback).toHaveBeenCalledWith(2);
  expect(owner.hasAttribute("data-settings-first-frame")).toBe(false);
  vi.stubGlobal("innerHeight", 1200);
  expect(stageSettingsLayout(owner)).toBeUndefined();
  vi.stubGlobal("innerHeight", 700);
  document.documentElement.dataset.appearance = "classic";
  expect(stageSettingsLayout(owner)).toBeUndefined();
});
