// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DelayedProgress, DelayedStatus } from "../src/views/shared/DelayedStatus";

describe("page read feedback", () => {
  let host: HTMLDivElement;
  let root: Root;
  beforeEach(() => {
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    vi.useFakeTimers();
    host = document.createElement("div");
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it("never inserts a progress card after a fast read or a route change", () => {
    act(() => root.render(<DelayedProgress><p role="status">Reading</p></DelayedProgress>));
    act(() => { vi.advanceTimersByTime(100); });
    expect(host.childElementCount).toBe(0);
    act(() => root.render(<p role="alert">Read failed</p>));
    expect(host.textContent).toBe("Read failed");
    act(() => { vi.advanceTimersByTime(500); });
    expect(host.textContent).toBe("Read failed");
  });

  it("reserves the status area and announces slow reads without a fade", () => {
    act(() => root.render(<>
      <DelayedStatus>Loading</DelayedStatus>
      <DelayedProgress><p role="status">Reading</p></DelayedProgress>
    </>));
    const status = host.querySelector<HTMLElement>('[role="status"]')!;
    expect(status.style.visibility).toBe("hidden");
    act(() => { vi.advanceTimersByTime(150); });
    expect(status.style.visibility).toBe("");
    expect(host.querySelectorAll('[role="status"]')).toHaveLength(2);
  });
});
