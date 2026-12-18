// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";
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
