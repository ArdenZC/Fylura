import { useLayoutEffect } from "react";
import { defaults, preferenceKey, syncAppearance, useAppearance, type Appearance } from "./preferences";
import { photoKey, readabilityBoost, restorePhoto, usePhoto } from "./wallpaper";
import type { Preset } from "./preferences";

export function wallpaperName(p: Appearance, dark: boolean): Preset | "photo" | "solid" {
  return p.background === "default" ? (dark ? "deep_ocean" : "glacier_dawn") : p.background;
}

export function AppearanceLayer({ dark }: { dark: boolean }) {
  const p = useAppearance(s => s.value);
  const photo = usePhoto(s => s.url);
  const tint = usePhoto(s => s.tint);
  const name = wallpaperName(p, dark);
  const visible = p.background !== "default" || p.style === "liquid";

  useLayoutEffect(() => {
    restorePhoto();
    // Choose the fresh-profile default once, before other startup preferences are saved.
    try {
      if (localStorage.getItem(preferenceKey) === null) useAppearance.getState().update({});
    } catch { /* optional UI preferences */ }
    const sync = (e: StorageEvent) => {
      if (e.key === null || e.key === preferenceKey) syncAppearance();
      if (e.key === null || e.key === photoKey) restorePhoto(true);
    };
    window.addEventListener("storage", sync);
    return () => window.removeEventListener("storage", sync);
  }, []);

  useLayoutEffect(() => {
    const root = document.documentElement;
    root.dataset.appearance = p.style;
    root.dataset.glassMotion = p.motion;
    root.dataset.glassTint = p.tint;
    root.toggleAttribute("data-solid-glass", p.reduceTransparency);
    root.toggleAttribute("data-custom-glass", p.clarity !== defaults.clarity || p.background !== "default");
    root.style.setProperty("--glass-adjust", String((defaults.clarity - p.clarity) * 0.0024));
    const boost = name === "photo" || name === "solid"
      ? readabilityBoost(name === "photo" ? tint : p.color, dark) : 0;
    root.style.setProperty("--glass-protection", String(boost));
    root.style.setProperty("--ambient-photo", name === "photo" && p.tint === "auto" && tint ? tint : "transparent");
  }, [p, name, tint, dark]);

  useLayoutEffect(() => {
    if (p.style !== "liquid" || p.motion !== "full" || window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
    const move = (e: PointerEvent) => {
      if (!(e.target instanceof Element)) return;
      const node = e.target.closest<HTMLElement>(".zc-titlebar-search, .ap-trigger, .zc-nav-item");
      if (!node) return;
      const rect = node.getBoundingClientRect();
      node.style.setProperty("--glint-x", (e.clientX - rect.left) + "px");
      node.style.setProperty("--glint-y", (e.clientY - rect.top) + "px");
    };
    document.addEventListener("pointermove", move, { passive: true });
    return () => document.removeEventListener("pointermove", move);
  }, [p.style, p.motion]);

  if (!visible) return null;
  return <div aria-hidden="true" className="appearance-layer">
    <WallpaperImage p={p} dark={dark} photo={photo} />
  </div>;
}

export function WallpaperImage({ p, dark, photo }: { p: Appearance; dark: boolean; photo: string }) {
  const name = wallpaperName(p, dark);
  const background = name === "photo" && !photo ? (dark ? "deep_ocean" : "glacier_dawn") : name;
  return (
    <div data-wallpaper={background} style={{
      backgroundImage: background === "photo" ? `url("${photo}")` : undefined,
      backgroundColor: background === "solid" ? p.color : undefined,
      backgroundSize: p.fit === "center" ? "auto" : p.fit,
      backgroundPosition: `${p.x}% ${p.y}%`,
      transformOrigin: `${p.x}% ${p.y}%`,
      transform: `scale(${p.zoom / 100})`,
      filter: p.blur ? `blur(${p.blur}px)` : undefined
    }} />
  );
}
