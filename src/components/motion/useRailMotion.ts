import { useLayoutEffect, useRef } from "react";
import { playMotion, prefersReducedMotion } from "../../utils/motion";

// A continuous glide, with no overshoot. Sample once per selection so the
// compositor can run the entire trip even while the destination mounts.
export function railGlide(distance: number, velocity = 0, initialStretch = 0) {
  const duration = 275 + Math.min(118, Math.abs(distance) * .45);
  // Carry forward velocity on a second click. Reverse immediately on a U-turn.
  const carry = Math.sign(velocity) === Math.sign(distance) ? 0 : Math.abs(velocity) * duration;
  // A nonzero starting slope avoids spending the first frames at rest.
  const momentum = -Math.sign(distance) * Math.min(Math.abs(distance) * 2.5,
    Math.max(carry, Math.min(105, Math.abs(distance) * 1.4)));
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

// Read icon geometry before moving the lens to avoid a second layout on pointerdown.
function measureInks(nav: HTMLElement, target: DOMRect) {
  const center = target.top + target.height / 2;
  // Only the current page and a direct press may show selected ink.
  // A drag moves the glass alone until release commits its destination.
  const inks = nav.querySelectorAll<SVGElement>(
    '.zc-nav-item:is([aria-current="page"], [data-rail-preview="press"]) .ap-rail-ink'
  );
  return Array.from(inks, icon => {
    const rect = icon.getBoundingClientRect();
    return { icon, offset: rect.top + rect.height / 2 - center, size: rect.height };
  });
}

type RailPose = { position: number; speed: number; width: number; length: number };

// The compositor interpolates between keyframes. Reuse that exact pose when
// redirecting a running slide, even between two samples at high refresh rates.
export function railPoseAt(poses: RailPose[], progress: number): RailPose {
  const index = Math.max(0, Math.min(1, progress)) * (poses.length - 1);
  const from = poses[Math.floor(index)];
  const to = poses[Math.ceil(index)];
  const mix = (key: keyof RailPose) => from[key] + (to[key] - from[key]) * (index % 1);
  return { position: mix("position"), speed: mix("speed"), width: mix("width"), length: mix("length") };
}

export function railPoses(glide: ReturnType<typeof railGlide>, height: number, start?: RailPose) {
  const travel = Math.min(1, Math.abs(glide.frames[0].position) / (height * 3));
  // Adjacent taps round out. Longer flights develop a longer leading edge.
  return glide.frames.map(({ position, speed, stretch }, i) => {
    const t = i / (glide.frames.length - 1);
    const lift = Math.sin(Math.PI * t) ** 2;
    const length = 1 + stretch * (1 + travel) + lift * (.04 + .09 * travel);
    const width = 1 + lift * .075 - stretch * travel * .77;
    const carry = start ? (1 - t) ** 8 : 0;
    return {
      position, speed,
      width: width + ((start?.width ?? 1) - 1) * carry,
      length: length + ((start?.length ?? 1) - 1) * carry
    };
  });
}

function animateSelection(icons: ReturnType<typeof measureInks>, lens: HTMLElement, target: DOMRect, glide: ReturnType<typeof railGlide>, start?: RailPose) {
  const options = { duration: glide.duration, easing: "linear" };
  const distance = glide.frames[0].position;
  const poses = railPoses(glide, target.height, start);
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
  return { animation, poses, effects };
}

/** One non-interactive selection surface in the nav's scroll coordinates. */
export function useRailMotion(enabled: boolean, view: string) {
  const ref = useRef<HTMLSpanElement>(null);
  const flight = useRef<ReturnType<typeof animateSelection>>(null);
  const alignedItem = useRef<HTMLElement | null>(null);
  useLayoutEffect(() => {
    const nav = ref.current?.parentElement;
    if (!enabled || !nav || typeof ResizeObserver === "undefined") return;
    // A rounded scroll clip is costly when the moving lens reaches either
    // end. Measure only the stationary groups, never the stretched lens.
    const groups = nav.querySelectorAll<HTMLElement>(".zc-nav-group");
    if (!groups.length) return;
    const last = groups[groups.length - 1];
    const observer = new ResizeObserver(() => {
      const required = last.offsetTop + last.offsetHeight + groups[0].offsetTop;
      nav.toggleAttribute("data-rail-fits", required > 0 && required <= nav.clientHeight);
    });
    observer.observe(nav);
    groups.forEach(group => observer.observe(group));
    return () => {
      observer.disconnect();
      nav.removeAttribute("data-rail-fits");
    };
  }, [enabled]);

  useLayoutEffect(() => {
    if (!enabled) {
      alignedItem.current = null;
      flight.current = null;
    }
    const lens = ref.current;
    const nav = lens?.parentElement;
    if (!enabled || !lens || !nav) return;
    const item = nav.querySelector<HTMLElement>('.zc-nav-item[aria-current="page"]');
    if (!item) {
      alignedItem.current = null;
      lens.hidden = true;
      return;
    }

    function align(slide: boolean, destination = item) {
      if (!destination || !nav || !lens) return;
      const target = destination.getBoundingClientRect();
      const top = target.top - nav.getBoundingClientRect().top - nav.clientTop + nav.scrollTop;
      if (!target.height) return;
      alignedItem.current = destination;
      // CSS serializes subpixel positions at lower precision than DOMRect.
      // ResizeObserver also runs on initial observation, during the slide.
      if (!lens.hidden && sameRailSlot(lens.style, top, target.height)) return;
      const previous = flight.current;
      const progress = previous?.animation.effect?.getComputedTiming().progress ?? 1;
      const sample = previous && progress < 1 ? railPoseAt(previous.poses, progress) : undefined;
      const offset = sample?.position ?? 0;
      const delta = slide && !lens.hidden && lens.style.top
        ? parseFloat(lens.style.top) + offset - top : 0;
      const icons = Math.abs(delta) >= .5 && !prefersReducedMotion() && document.documentElement.dataset.glassMotion !== "light"
        ? measureInks(nav, target) : null;
      previous?.effects.forEach(effect => effect.cancel());
      flight.current = null;
      lens.hidden = false;
      lens.style.top = top + "px";
      lens.style.height = target.height + "px";
      if (!icons) return;
      const glide = railGlide(delta, sample?.speed);
      flight.current = animateSelection(icons, lens, target, glide, sample);
    }

    // A pointer preview already measured the destination. Reading it again
    // during the view commit would force layout of the incoming workspace.
    // The initial ResizeObserver delivery still corrects changes before paint.
    if (alignedItem.current !== item || typeof ResizeObserver === "undefined") align(true);
    // Start the compositor before React mounts a different page. The preview
    // never changes aria-current or navigates until the pointer is released.
    let held: { id: number; origin: HTMLElement; preview: HTMLElement } | undefined;
    const buttonAt = (event: PointerEvent) => {
      const button = event.target instanceof Element ? event.target.closest<HTMLElement>(".zc-nav-item") : null;
      return button && nav.contains(button) && !button.matches(":disabled,[data-nav-action]") ? button : null;
    };
    function preview(button: HTMLElement) {
      if (!held) return;
      held.preview.removeAttribute("data-rail-preview");
      held.preview = button;
      button.setAttribute("data-rail-preview", button === held.origin ? "press" : "drag");
      align(true, button);
    }
    let cancelled = false;
    const down = (event: PointerEvent) => {
      cancelled = false;
      const button = buttonAt(event);
      if (!button || held || !event.isPrimary || event.button !== 0 || event.pointerType === "touch"
          || prefersReducedMotion() || document.documentElement.dataset.glassMotion === "light") return;
      held = { id: event.pointerId, origin: button, preview: button };
      preview(button);
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", release, true);
      window.addEventListener("pointercancel", cancel);
      window.addEventListener("blur", cancel);
      window.addEventListener("keydown", escape);
    };
    const move = (event: PointerEvent) => {
      if (cancelled || held?.id !== event.pointerId) return;
      const button = buttonAt(event);
      if (button && button !== held.preview) preview(button);
    };
    const clear = () => {
      held?.preview.removeAttribute("data-rail-preview");
      held = undefined;
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", release, true);
      window.removeEventListener("pointercancel", cancel);
      window.removeEventListener("blur", cancel);
      window.removeEventListener("keydown", escape);
    };
    const cancel = () => { clear(); align(true); };
    const escape = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || !held || !item) return;
      cancelled = true;
      preview(item);
    };
    const suppressCancelledClick = (event: MouseEvent) => {
      if (cancelled && event.detail > 0) event.stopPropagation();
      cancelled = false;
    };
    const release = (event: PointerEvent) => {
      if (!held || held.id !== event.pointerId) return;
      const button = buttonAt(event);
      if (!button || cancelled) return cancel();
      const drag = button !== held.origin;
      clear();
      if (alignedItem.current !== button) align(true, button);
      if (drag) {
        button.focus({ preventScroll: true });
        button.click();
      }
    };
    nav.addEventListener("pointerdown", down);
    nav.addEventListener("click", suppressCancelledClick, true);
    const observer = typeof ResizeObserver === "undefined" ? null
      : new ResizeObserver(() => align(false, held?.preview ?? item));
    observer?.observe(nav);
    observer?.observe(item);
    return () => {
      clear();
      nav.removeEventListener("pointerdown", down);
      nav.removeEventListener("click", suppressCancelledClick, true);
      observer?.disconnect();
    };
  }, [enabled, view]);
  return ref;
}
