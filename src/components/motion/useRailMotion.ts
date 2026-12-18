import { useLayoutEffect, useRef } from "react";
import { playMotion } from "../../utils/motion";

/** One non-interactive selection surface in the nav's scroll coordinates. */
export function useRailMotion(enabled: boolean, view: string) {
  const ref = useRef<HTMLSpanElement>(null);
  useLayoutEffect(() => {
    const lens = ref.current;
    const nav = lens?.parentElement;
    if (!enabled || !lens || !nav) return;
    const item = nav.querySelector<HTMLElement>('.zc-nav-item[aria-current="page"]');
    if (!item) {
      lens.hidden = true;
      return;
    }

    function align(slide: boolean) {
      if (!item || !nav || !lens) return;
      const target = item.getBoundingClientRect();
      const top = target.top - nav.getBoundingClientRect().top - nav.clientTop + nav.scrollTop;
      if (!target.height) return;
      if (!lens.hidden && lens.style.top === top + "px" && lens.style.height === target.height + "px") return;
      // Sample the live position before cancelling, including during a fast reversal.
      const delta = slide && !lens.hidden && lens.style.top
        ? lens.getBoundingClientRect().top - target.top : 0;
      lens.getAnimations?.().forEach(animation => animation.cancel());
      lens.hidden = false;
      lens.style.top = top + "px";
      lens.style.height = target.height + "px";
      if (Math.abs(delta) < 1) return;
      const stretch = Math.min(.22, Math.abs(delta) / 560 + .06);
      playMotion(lens, "zc-rail-slide", [
        { transform: `translateY(${delta}px)`, easing: "cubic-bezier(.32,0,.62,1)" },
        { offset: .42, transform: `translateY(${delta * .34}px) scale(.94,${1 + stretch})`, easing: "cubic-bezier(.18,.66,.28,1)" },
        { offset: .78, transform: `translateY(${-Math.sign(delta)}px) scale(1.035,.96)`, easing: "ease-out" },
        { transform: "none" }
      ], { duration: 270 + Math.min(100, Math.abs(delta) * .42) });
    }

    align(true);
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => align(false));
    observer.observe(nav);
    observer.observe(item);
    return () => observer.disconnect();
  }, [enabled, view]);
  return ref;
}
