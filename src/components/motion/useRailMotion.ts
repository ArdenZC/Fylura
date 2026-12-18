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

export function sameRailSlot(style: Pick<CSSStyleDeclaration, "top" | "height">, top: number, height: number) {
  return Math.abs(parseFloat(style.top) - top) < .02 && Math.abs(parseFloat(style.height) - height) < .02;
}

// Reveal the selected ink only where the moving lens covers a symbol.
// Both SVG layers stay in the same grid cell, so badges and hit targets never move.
export function railInkClip(offset: number, height: number, iconSize: number) {
  const gap = (height - iconSize) / 2;
  const inset = (value: number) => Math.min(iconSize, Math.max(0, value - gap));
  return `inset(${inset(offset)}px 0px ${inset(-offset)}px 0px)`;
}

function animateSelection(nav: HTMLElement, lens: HTMLElement, target: DOMRect, glide: ReturnType<typeof railGlide>) {
  const options = { duration: glide.duration, easing: "linear" };
  const center = target.top + target.height / 2;
  const distance = glide.frames[0].position;
  const travel = Math.min(1, Math.abs(distance) / (target.height * 3));
  // Adjacent taps round out. Longer flights develop a longer leading edge.
  const poses = glide.frames.map(({ position, stretch }, i) => {
    const t = i / (glide.frames.length - 1);
    const lift = Math.sin(Math.PI * t) ** 2;
    const length = 1 + stretch * (1 + travel) + lift * (.04 + .09 * travel);
    const width = 1 + lift * .075 - stretch * travel * .77;
    return { position, width, length };
  });
  const icons = Array.from(nav.querySelectorAll<SVGElement>(".ap-rail-ink"), icon => {
    const rect = icon.getBoundingClientRect();
    return { icon, offset: rect.top + rect.height / 2 - center, size: rect.height };
  });
  const animation = playMotion(lens, "zc-rail-slide", poses.map(({ position, width, length }) => ({
    transform: `translate3d(0,${position}px,0) scale(${width},${length})`
  })), options);
  if (!animation) return null;
  const effects: Animation[] = [animation];
  const highlight = playMotion(lens.firstElementChild, "zc-rail-light", [
    { opacity: .66 }, { opacity: 1, offset: .25 }, { opacity: .86, offset: .52 }, { opacity: 0 }
  ], options);
  if (highlight) effects.push(highlight);
  for (const { icon, offset, size } of icons) {
    if (!size || offset < Math.min(distance, 0) - target.height || offset > Math.max(distance, 0) + target.height) continue;
    const ink = playMotion(icon, "zc-rail-ink", poses.map(({ position, length }) => ({
      clipPath: railInkClip(position - offset, length * target.height, size)
    })), options);
    if (ink) effects.push(ink);
  }
  return { animation, glide, effects };
}

/** One non-interactive selection surface in the nav's scroll coordinates. */
export function useRailMotion(enabled: boolean, view: string) {
  const ref = useRef<HTMLSpanElement>(null);
  const flight = useRef<ReturnType<typeof animateSelection>>(null);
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
      // CSS serializes subpixel positions at lower precision than DOMRect.
      // ResizeObserver also runs on initial observation, during the slide.
      if (!lens.hidden && sameRailSlot(lens.style, top, target.height)) return;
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
      previous?.effects.forEach(effect => effect.cancel());
      flight.current = null;
      lens.hidden = false;
      lens.style.top = top + "px";
      lens.style.height = target.height + "px";
      if (Math.abs(delta) < .5 || prefersReducedMotion() || document.documentElement.dataset.glassMotion === "light") return;
      const glide = railGlide(delta, sample?.speed, sample?.stretch);
      flight.current = animateSelection(nav, lens, target, glide);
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
