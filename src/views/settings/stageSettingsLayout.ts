// On short WebView2 windows Chromium lays out the offscreen shortcut table
// within the first viewport's prefetch margin. Keep all search targets in
// the DOM and let the visible controls paint before that second layout.
export function stageSettingsLayout(owner: HTMLElement | null) {
  if (!owner || document.documentElement.dataset.appearance !== "liquid"
    || window.innerHeight > 900 || !window.requestIdleCallback) return;
  const events = ["keydown", "pointerdown", "wheel", "focusin", "scroll"];
  let idle: number | undefined;
  const release = () => {
    owner.removeAttribute("data-settings-first-frame");
    window.cancelAnimationFrame(frame);
    if (idle !== undefined) window.cancelIdleCallback(idle);
    for (const event of events) document.removeEventListener(event, release, true);
  };
  owner.setAttribute("data-settings-first-frame", "");
  for (const event of events) document.addEventListener(event, release, { capture: true, passive: true });
  const frame = window.requestAnimationFrame(() => {
    idle = window.requestIdleCallback(release, { timeout: 40 });
  });
  return release;
}
