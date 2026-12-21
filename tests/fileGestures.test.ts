// @vitest-environment happy-dom
import { describe, expect, it, vi } from "vitest";
import { edgeSpeed, historySwipe } from "../src/views/fileLibrary/workbench/trackpad";
import { createElement, useRef } from "react";
import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";
import { bindPinch, usePreviewPinch } from "../src/views/fileLibrary/preview/usePreviewPinch";

function wheel(timeStamp: number, deltaX: number, deltaY = 0) {
  return { timeStamp, deltaX, deltaY, deltaMode: 0 } as WheelEvent;
}

describe("file gestures", () => {
  it("uses a single history step for an entire momentum tail", () => {
    const swipe = historySwipe();
    expect(swipe(wheel(0, -58), true)).toBeUndefined();
    expect(swipe(wheel(12, -59), true)).toBe("back");
    for (let i = 30; i < 900; i += 30) expect(swipe(wheel(i, -110), true)).toBeUndefined();
    expect(swipe(wheel(1300, 120), true)).toBe("forward");
  });

  it("does not steal vertical scrolling, horizontal content, pinch or modified wheels", () => {
    for (const first of [wheel(0, 1, 25), { ...wheel(0, 120), ctrlKey: true },
      { ...wheel(0, -112), shiftKey: true }, { ...wheel(0, 120), deltaMode: 1 }]) {
      const swipe = historySwipe();
      expect(swipe(first as WheelEvent, true)).toBeUndefined();
      expect(swipe(wheel(30, 150), true)).toBeUndefined();
    }
    const swipe = historySwipe();
    expect(swipe(wheel(10, -110), false)).toBeUndefined();
    expect(swipe(wheel(50, -130), true)).toBeUndefined();
  });

  it("batches PDF redraws, clamps the final zoom and drops pending work on file changes", () => {
    const commit = vi.fn();
    function Preview({ file }: { file: string }) {
      const ref = useRef<HTMLDivElement>(null);
      usePreviewPinch(ref, file, 1, .4, 3, commit, true);
      return createElement("div", { ref });
    }
    const host = document.createElement("div");
    const root = createRoot(host);
    vi.useFakeTimers();
    try {
      flushSync(() => root.render(createElement(Preview, { file: "a" })));
      const node = host.firstElementChild as HTMLElement;
      Object.defineProperties(node, { scrollWidth: { value: 800 }, scrollHeight: { value: 1200 } });
      const pinch = () => node.dispatchEvent(Object.assign(
        new WheelEvent("wheel", { cancelable: true, deltaY: -50 }), { ctrlKey: true }));
      pinch();
      pinch();
      pinch();
      expect(node.style.getPropertyValue("--pinch-preview")).toBe("3");
      vi.advanceTimersByTime(119);
      expect(commit).not.toHaveBeenCalled();
      vi.advanceTimersByTime(1);
      expect(commit).toHaveBeenCalledWith(3);
      expect(node.style.getPropertyValue("--pinch-preview")).toBe("");
      pinch();
      flushSync(() => root.render(createElement(Preview, { file: "b" })));
      vi.advanceTimersByTime(140);
      expect(commit).toHaveBeenCalledTimes(1);
    } finally {
      root.unmount();
      vi.useRealTimers();
    }
  });

  it("only accelerates inside the edge bands", () => {
    expect(edgeSpeed(99, 100, 500)).toBe(0);
    expect(edgeSpeed(300, 100, 500)).toBe(0);
    expect(edgeSpeed(100, 100, 500)).toBe(-680);
    expect(edgeSpeed(490, 100, 500)).toBeGreaterThan(edgeSpeed(470, 100, 500));
    expect(edgeSpeed(501, 100, 500)).toBe(0);
  });

  it("converts cumulative WebKit scales to factors and leaves normal scroll alone", () => {
    const node = document.createElement("div");
    const change = vi.fn();
    const stop = bindPinch(node, change);
    const gesture = (type: string, scale: number) =>
      node.dispatchEvent(Object.assign(new Event(type, { cancelable: true }), { scale }));
    const zoom = () => node.dispatchEvent(Object.assign(
      new WheelEvent("wheel", { cancelable: true, deltaY: -25 }), { ctrlKey: true }));
    node.dispatchEvent(new WheelEvent("wheel", { cancelable: true, deltaY: 30 }));
    gesture("gesturestart", 1);
    gesture("gesturechange", 1.5);
    zoom();
    gesture("gesturechange", 1.8);
    gesture("gestureend", 1.8);
    expect(change.mock.calls).toEqual([[1.5], [1.2]]);
    expect(zoom()).toBe(false);
    expect(change).toHaveBeenLastCalledWith(Math.exp(.25));
    stop();
    expect(zoom()).toBe(true);
    expect(change).toHaveBeenCalledTimes(3);
  });
});
