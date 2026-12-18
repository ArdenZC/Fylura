import { useLayoutEffect, useRef } from "react";
import { playMotion, prefersReducedMotion } from "../../utils/motion";

// A continuous glide, with no overshoot. Sample once per selection so the
// compositor can run the entire trip even while the destination mounts.
export function railGlide(distance: number, velocity = 0, initialStretch = 0) {
  const duration = 325 + Math.min(135, Math.abs(distance) * .42);
  // Carry forward velocity on a second click. Reverse immediately on a U-turn.
  const momentum = Math.sign(velocity) === Math.sign(distance) ? 0
    : Math.sign(velocity) * Math.min(Math.abs(distance) * 2.5, Math.abs(velocity) * duration);
  const frames = Array.from({ length: 33 }, (_, index) => {
    const t = index / 32;
    const rest = 1 - t;
    const position = rest ** 3 * (distance * (1 + 3 * t) + momentum * t);
    const speed = rest ** 2 * (-12 * distance * t + momentum * (1 - 4 * t)) / duration;
    const stretch = initialStretch * rest ** 8 + .14 * Math.tanh(Math.abs(speed)) * (1 - rest ** 8);
    return { position, speed, stretch };
  });
  return { duration, frames };
}

/** One non-interactive selection surface in the nav's scroll coordinates. */
export function useRailMotion(enabled: boolean, view: string) {
  const ref = useRef<HTMLSpanElement>(null);
  const flight = useRef<{ animation: Animation; glide: ReturnType<typeof railGlide> } | null>(null);
  useLayoutEffect(() => {
    if (!enabled) flight.current = null;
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
      const previous = flight.current;
      const progress = previous?.animation.effect?.getComputedTiming().progress ?? 1;
      const frames = previous?.glide.frames;
      const index = frames ? progress * (frames.length - 1) : 0;
      const sample = frames?.[Math.floor(index)];
      const next = frames?.[Math.ceil(index)];
      const fraction = index % 1;
      const offset = sample && next ? sample.position + (next.position - sample.position) * fraction : 0;
      const delta = slide && !lens.hidden && lens.style.top
        ? parseFloat(lens.style.top) + offset - top : 0;
      previous?.animation.cancel();
      flight.current = null;
      lens.hidden = false;
      lens.style.top = top + "px";
      lens.style.height = target.height + "px";
      if (Math.abs(delta) < .5 || prefersReducedMotion() || document.documentElement.dataset.glassMotion === "light") return;
      const glide = railGlide(delta, sample?.speed, sample?.stretch);
      item.style.setProperty("--rail-arrival", Math.round(glide.duration * .43) + "ms");
      const animation = playMotion(lens, "zc-rail-slide", glide.frames.map(({ position, stretch }) => ({
        transform: `translate3d(0,${position}px,0) scale(${1 - stretch * .31},${1 + stretch})`
      })), { duration: glide.duration, easing: "linear" });
      if (animation) flight.current = { animation, glide };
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
