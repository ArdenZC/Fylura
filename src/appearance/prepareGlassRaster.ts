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
  let timer = window.setTimeout(schedule, 450);

  function schedule() {
    idle = window.requestIdleCallback(deadline => {
      if (!wallpaper.isConnected || document.hidden || window.matchMedia("(forced-colors: active)").matches) return;
      if (deadline.timeRemaining() < 22) {
        if (retries-- > 0) timer = window.setTimeout(schedule, 120);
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
      timer = window.setTimeout(() => {
        releaseLens?.();
        releaseLens = undefined;
        surface?.remove();
        surface = undefined;
      }, 180);
    });
  }

  return () => {
    releaseLens?.();
    window.clearTimeout(timer);
    if (idle !== undefined) window.cancelIdleCallback(idle);
    surface?.remove();
  };
}

// WebView2 chooses the raster scale from the largest keyframe. Hold the
// identity pose during preparation and discard the effect before playback.
function prepareRailLens(wallpaper: HTMLElement) {
  const lens = wallpaper.parentElement?.querySelector<HTMLElement>(".ap-rail-lens");
  const light = lens?.firstElementChild;
  if (!lens?.animate || !light || lens.hidden || document.documentElement.dataset.glassMotion === "light"
    || window.matchMedia("(prefers-reduced-motion: reduce)").matches
    || lens.getAnimations({ subtree: true }).length) return;

  const scale = lens.animate([{ transform: "scale(1)" }, { transform: "scale(1.1,1.3)" },
    { transform: "scale(1)" }], { duration: 1, delay: 60000, fill: "backwards" });
  // Zero opacity skips raster entirely. Stay below one 8-bit alpha step.
  const reflection = light.animate([{ opacity: .0001 }, { opacity: .0001 }], 170);
  function release() {
    scale.cancel();
    reflection.cancel();
    document.removeEventListener("pointerdown", release, true);
    document.removeEventListener("keydown", release, true);
  }
  document.addEventListener("pointerdown", release, true);
  document.addEventListener("keydown", release, true);
  return release;
}
