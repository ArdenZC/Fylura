// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";
import { railGlide, railInkClip, sameRailSlot } from "../src/components/motion/useRailMotion";
import { playBadgePop, playMotion, playPageEnter } from "../src/utils/motion";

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
    expect(frames[16].position / distance).toBeCloseTo(.3125);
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
