// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";
import { createElement } from "react";
import { createRoot } from "react-dom/client";
import { flushSync } from "react-dom";
import { useRailMotion, railGlide, railPoses, railPoseAt, railInkClip, sameRailSlot } from "../src/components/motion/useRailMotion";
import { playBadgePop, playLibraryEnter, playMotion, playPageEnter } from "../src/utils/motion";

function surface() {
  const cancel = vi.fn();
  const animate = vi.fn();
  const element = Object.assign(document.createElement("div"), {
    animate, getAnimations: () => [{ id: "zc-rail-slide", cancel }]
  });
  return { element, animate, cancel };
}

afterEach(() => {
  delete document.documentElement.dataset.glassMotion;
  vi.restoreAllMocks();
});

describe("glass motion profiles", () => {
  it("replaces an interrupted rail slide without retaining its transform", () => {
    const { element, animate, cancel } = surface();
    playMotion(element, "zc-rail-slide", [{ transform: "none" }], { duration: 300 });
    expect(cancel).toHaveBeenCalledOnce();
    expect(animate).toHaveBeenCalledWith(expect.any(Array), expect.objectContaining({ id: "zc-rail-slide", fill: "none" }));
  });

  it("replaces the page animation without asking the incoming layout for styles or animations", () => {
    const { element, animate } = surface();
    const cancel = vi.fn();
    animate.mockReturnValue({ cancel });
    const styles = vi.spyOn(window, "getComputedStyle");
    const animations = vi.spyOn(element, "getAnimations");
    playPageEnter(element);
    playPageEnter(element);
    expect(styles).not.toHaveBeenCalled();
    expect(animations).not.toHaveBeenCalled();
    expect(cancel).toHaveBeenCalledOnce();
    expect(animate).toHaveBeenLastCalledWith(expect.any(Array), expect.objectContaining({
      duration: 220, easing: "cubic-bezier(0.32, 0.72, 0, 1)"
    }));
  });

  it("limits light mode to short fades", () => {
    document.documentElement.dataset.glassMotion = "light";
    const { element, animate } = surface();
    playBadgePop(element);
    playPageEnter(element);
    expect(animate).toHaveBeenCalledOnce();
    expect(animate).toHaveBeenCalledWith([{ opacity: 0 }, { opacity: 1 }], expect.objectContaining({ duration: 105 }));
  });

  it("respects either the application or system switch", () => {
    const { element, animate } = surface();
    document.documentElement.dataset.glassMotion = "off";
    playPageEnter(element);
    document.documentElement.dataset.glassMotion = "full";
    vi.spyOn(window, "matchMedia").mockReturnValue({ matches: true } as MediaQueryList);
    playPageEnter(element);
    expect(animate).not.toHaveBeenCalled();
  });
});

describe("vertical selection glide", () => {
  it.each([60, 90, 120, 144])("keeps the lens shape and position continuous on a %i Hz reversal", hz => {
    const glide = railGlide(-258);
    const poses = railPoses(glide, 42);
    const sample = railPoseAt(poses, (1000 / hz * 7) / glide.duration);
    const next = railPoses(railGlide(sample.position + 258, sample.speed), 42, sample);
    expect(next[0].position - 258).toBeCloseTo(sample.position);
    expect(next[0].length).toBeCloseTo(sample.length);
    expect(next[0].width).toBeCloseTo(sample.width);
    expect(next.at(-1)).toMatchObject({ width: 1, length: 1 });
    expect(Math.abs(next.at(-1)!.position)).toBe(0);
  });

  it("ignores the first observer callback even with fractional CSS coordinates", () => {
    const style = { top: "57.4727px", height: "51.0545px" };
    expect(sameRailSlot(style, 57.472747802734375, 51.05450439453125)).toBe(true);
    expect(sameRailSlot(style, 57, 52)).toBe(false);
    expect(sameRailSlot({ top: "", height: "" }, 0, 52)).toBe(false);
  });

  it("reveals the ink from the leading edge instead of a timer", () => {
    expect(railInkClip(-54, 52, 23)).toBe("inset(0px 0px 23px 0px)");
    expect(railInkClip(-26, 52, 23)).toBe("inset(0px 0px 11.5px 0px)");
    expect(railInkClip(0, 52, 23)).toBe("inset(0px 0px 0px 0px)");
    expect(railInkClip(26, 52, 23)).toBe("inset(11.5px 0px 0px 0px)");
  });

  it.each([54, -54, 378, -378])("slides %i pixels without going past the target", distance => {
    const { frames } = railGlide(distance);
    expect(frames[0].position).toBe(distance);
    // Motion is already visible on the first display refresh at 60 Hz.
    expect(Math.abs(distance - frames[1].position)).toBeGreaterThan(2);
    expect(frames[16].position / distance).toBeGreaterThan(.2);
    expect(frames[16].position / distance).toBeLessThan(.31);
    expect(Math.abs(frames[32].position)).toBe(0);
    frames.slice(1).forEach((frame, i) => {
      expect(Math.abs(frame.position)).toBeLessThanOrEqual(Math.abs(frames[i].position));
      expect(frame.stretch).toBeLessThanOrEqual(.14);
    });
  });

  it("carries motion into a new selection and reverses without overshooting", () => {
    const middle = railGlide(-216).frames[11];
    const forward = railGlide(middle.position - 108, middle.speed, middle.stretch);
    const reverse = railGlide(middle.position + 216, middle.speed, middle.stretch);
    expect(forward.frames[0].speed).toBeCloseTo(middle.speed);
    expect(reverse.frames[0].stretch).toBeCloseTo(middle.stretch);
    expect(reverse.frames[1].position).toBeLessThan(reverse.frames[0].position);
  });
});

it("clips the rail only when its stationary groups need scrolling", () => {
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const callbacks: Array<() => void> = [];
  vi.stubGlobal("ResizeObserver", class {
    constructor(callback: () => void) { callbacks.push(callback); }
    observe() {}
    disconnect() {}
  });
  function Rail() {
    const ref = useRailMotion(true, "library");
    return createElement("nav", null, createElement("span", { ref }),
      createElement("section", { className: "zc-nav-group" }),
      createElement("section", { className: "zc-nav-group" }));
  }
  try {
    flushSync(() => root.render(createElement(Rail)));
    const nav = host.querySelector("nav")!;
    const [first, last] = host.querySelectorAll("section");
    Object.defineProperty(first, "offsetTop", { value: 3 });
    Object.defineProperties(last, { offsetTop: { value: 303 }, offsetHeight: { value: 130 } });
    // A stretched lens can temporarily enlarge scrollHeight.
    Object.defineProperty(nav, "scrollHeight", { value: 460 });
    for (const height of [436, 300, 500]) {
      Object.defineProperty(nav, "clientHeight", { value: height, configurable: true });
      callbacks.forEach(callback => callback());
      expect(nav.hasAttribute("data-rail-fits")).toBe(height >= 436);
    }
  } finally {
    root.unmount();
    host.remove();
    vi.unstubAllGlobals();
  }
});

it("previews on press and commits only the released rail item", () => {
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const select = vi.fn();
  function Rail() {
    const ref = useRailMotion(true, "library");
    return createElement("nav", null, createElement("span", { ref }),
      ...[0, 1, 2].map(i => createElement("button", {
        key: i, className: "zc-nav-item", "aria-current": i === 0 ? "page" : undefined,
        onClick: () => select(i)
      }, createElement("span", { className: "ap-rail-ink" }))));
  }
  try {
    flushSync(() => root.render(createElement(Rail)));
    const buttons = host.querySelectorAll("button");
    const lens = host.querySelector("span")!;
    const rect = (top: number) => new DOMRect(0, top, 48, 48);
    lens.style.top = "0px";
    lens.style.height = "48px";
    const animate = () => ({ cancel: vi.fn() });
    Object.assign(lens, { animate, getAnimations: () => [] });
    const inkAnimations = Array.from(buttons, (button, index) => {
      button.getBoundingClientRect = () => rect(index * 54);
      const ink = button.querySelector("span")!;
      const play = vi.fn(animate);
      Object.assign(ink, { animate: play, getAnimations: () => [], getBoundingClientRect: button.getBoundingClientRect });
      return play;
    });
    const pointer = (type: string, index: number) => buttons[index].dispatchEvent(
      new PointerEvent(type, { bubbles: true, pointerId: 1, isPrimary: true, pointerType: "mouse", button: 0 })
    );
    pointer("pointerdown", 2);
    expect(inkAnimations[0]).toHaveBeenCalledOnce();
    expect(inkAnimations[1]).not.toHaveBeenCalled();
    expect(inkAnimations[2]).toHaveBeenCalledOnce();
    pointer("pointercancel", 2);
    pointer("pointerdown", 0);
    pointer("pointermove", 1);
    expect(inkAnimations[1]).not.toHaveBeenCalled();
    pointer("pointercancel", 1);
    pointer("pointerdown", 1);
    expect(buttons[1].dataset.railPreview).toBe("press");
    pointer("pointermove", 2);
    expect(buttons[2].dataset.railPreview).toBe("drag");
    expect(buttons[1].hasAttribute("data-rail-preview")).toBe(false);
    expect(select).not.toHaveBeenCalled();
    const measure = vi.spyOn(buttons[2], "getBoundingClientRect");
    pointer("pointerup", 2);
    expect(measure).not.toHaveBeenCalled();
    measure.mockRestore();
    expect(select).toHaveBeenCalledWith(2);
    pointer("pointerdown", 0);
    pointer("pointercancel", 0);
    expect(host.querySelector("[data-rail-preview]")).toBeNull();
    expect(select).toHaveBeenCalledOnce();
  } finally {
    root.unmount();
    host.remove();
  }
});

describe("workbench entrance", () => {
  afterEach(() => { delete document.documentElement.dataset.appearance; });

  function workbench() {
    const root = document.createElement("div");
    root.dataset.workbench = "true";
    const rows = [surface(), surface(), surface()];
    rows[2].element.hidden = true;
    for (const row of rows) {
      row.animate.mockReturnValue({ cancel: row.cancel });
      root.append(row.element);
    }
    return { root, rows };
  }

  it("shares one fade across visible rows without animating the scroll group", () => {
    document.documentElement.dataset.appearance = "liquid";
    const stage = surface();
    const { root, rows } = workbench();
    stage.element.append(root);
    const stop = playLibraryEnter(stage.element);
    expect(stage.animate).not.toHaveBeenCalled();
    for (const row of rows.slice(0, 2)) {
      expect(row.animate).toHaveBeenCalledWith([{ opacity: .74 }, { opacity: 1 }],
        expect.objectContaining({ duration: 220, id: "zc-page-in" }));
    }
    expect(rows[2].animate).not.toHaveBeenCalled();
    stop?.();
    expect(rows[0].cancel).toHaveBeenCalledOnce();
  });

  it("cancels a pending lazy entry and honors disabled motion", async () => {
    document.documentElement.dataset.appearance = "liquid";
    const stage = surface();
    const { root, rows } = workbench();
    playLibraryEnter(stage.element)?.();
    stage.element.append(root);
    await new Promise(resolve => setTimeout(resolve, 0));
    document.documentElement.dataset.glassMotion = "off";
    playLibraryEnter(stage.element);
    expect(rows[0].animate).not.toHaveBeenCalled();
  });
});
