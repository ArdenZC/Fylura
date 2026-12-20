// Cold WebView2 Graphite compiles separate pipelines for rounded shadows and
// shadowed children inside a clip. Exercise both behind the opaque wallpaper.
// Smaller, pill-sized clips only exercise the first pipeline at 2x scaling.
const prepared = new WeakSet<HTMLElement>();

export function prepareGlassRaster(wallpaper: HTMLElement) {
  if (prepared.has(wallpaper) || !window.requestIdleCallback) return;
  let idle: number | undefined;
  let surface: HTMLDivElement | undefined;
  let releaseLens: (() => void) | undefined;
  let retries = 6;
  let timer: number | undefined;
  // Start after the initial paint. Timers scheduled during WebView2 startup
  // can be delivered in the same frame as the first navigation gesture.
  let frame = window.requestAnimationFrame(() => {
    timer = window.setTimeout(schedule, 350);
  });

  // Once input starts the gesture owns the frame. Do not compete with it
  // or prepare the same effect after the user has already navigated.
  document.addEventListener("pointerdown", cancel, true);
  document.addEventListener("keydown", cancel, true);

  function schedule() {
    idle = window.requestIdleCallback(deadline => {
      if (document.hidden) {
        document.addEventListener("visibilitychange", schedule, { once: true });
        return;
      }
      if (!wallpaper.isConnected || window.matchMedia("(forced-colors: active)").matches) return cancel();
      if (deadline.timeRemaining() < 6) {
        if (retries-- > 0) frame = window.requestAnimationFrame(schedule);
        else cancel();
        return;
      }

      surface = document.createElement("div");
      surface.inert = true;
      surface.setAttribute("aria-hidden", "true");
      surface.style.cssText = `
        position:fixed; top:0; left:0; width:392px; height:332px; pointer-events:none;
        overflow:hidden; transform:translateZ(0); z-index:0; border-radius:18px;
      `;
      const panel = document.createElement("div");
      panel.style.cssText = `
        position:relative; overflow:hidden; margin:14px; width:360px; height:300px;
        border-radius:18px; background:rgb(var(--glass-rgb) / .64); box-shadow:var(--glass-panel);
      `;
      const card = document.createElement("div");
      card.style.cssText = `
        margin:4px; width:88%; height:74%; border-radius:16px;
        background:rgb(var(--glass-rgb) / .2); box-shadow:var(--glass-panel);
      `;
      panel.append(card);
      surface.append(panel);
      wallpaper.before(surface);
      prepared.add(wallpaper);
      releaseLens = prepareRailLens(wallpaper);
      timer = window.setTimeout(cancel, 180);
    });
  }

  function cancel() {
    document.removeEventListener("pointerdown", cancel, true);
    document.removeEventListener("keydown", cancel, true);
    releaseLens?.();
    releaseLens = undefined;
    document.removeEventListener("visibilitychange", schedule);
    window.cancelAnimationFrame(frame);
    window.clearTimeout(timer);
    if (idle !== undefined) window.cancelIdleCallback(idle);
    surface?.remove();
    surface = undefined;
  }
  return cancel;
}

// WebView2 chooses the raster scale from the largest keyframe. Hold the
// identity pose during preparation and discard the effect before playback.
function prepareRailLens(wallpaper: HTMLElement) {
  const lens = wallpaper.parentElement?.querySelector<HTMLElement>(".ap-rail-lens");
  const nav = lens?.parentElement;
  if (!lens?.animate || !nav || !lens.firstElementChild || lens.hidden || document.documentElement.dataset.glassMotion === "light"
    || window.matchMedia("(prefers-reduced-motion: reduce)").matches
    || lens.getAnimations({ subtree: true }).length) return;

  // Promoting the real selection beneath the icons changes their antialiasing.
  // Raster a transparent copy above them, leaving the live layers untouched.
  const sample = lens.cloneNode(true) as HTMLElement;
  sample.inert = true;
  sample.style.background = "transparent";
  sample.style.zIndex = "1";
  nav.append(sample);
  const scale = sample.animate([{ transform: "scale(1)" }, { transform: "scale(1.1,1.3)" },
    { transform: "scale(1)" }], { duration: 1, delay: 60000, fill: "backwards" });
  // Zero opacity skips raster entirely. Stay below one 8-bit alpha step.
  const reflection = sample.firstElementChild!.animate([{ opacity: .0001 }, { opacity: .0001 }], 170);
  return () => {
    sample.remove();
    scale.cancel();
    reflection.cancel();
  };
}
