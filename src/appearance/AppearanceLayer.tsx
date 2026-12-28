import { prepareGlassRaster } from "./prepareGlassRaster";
import { useLayoutEffect, useRef, useState } from "react";
import { defaults, preferenceKey, syncAppearance, useAppearance, type Appearance } from "./preferences";
import { photoKey, readabilityBoost, restorePhoto, usePhoto } from "./wallpaper";
import type { Preset } from "./preferences";

export function wallpaperName(p: Appearance, dark: boolean): Preset | "photo" | "solid" {
  return p.background === "default" ? (dark ? "deep_ocean" : "glacier_dawn") : p.background;
}

// A photo's average color cannot predict the pixels under a particular label.
export function surfaceFloor(name: ReturnType<typeof wallpaperName>, dark: boolean, color: string) {
  if (name === "photo") return .8;
  if (name === "solid") return Math.min(.8, .26 + 1.9 * readabilityBoost(color, dark));
  if (name === "glacier_dawn" || name === "silver_mist") return dark ? .8 : 0;
  if (name === "deep_ocean" || name === "midnight_aurora" || name === "graphite_studio") return dark ? 0 : .8;
  return .68;
}

// Sharp local photos can put fine edges directly behind labels. Protect the
// reading panes without blurring the photo or adding live backdrop filters.
export function readingFloor(p: Appearance, floor: number) {
  if (p.style !== "liquid" || p.background !== "photo") return floor;
  const sharpness = Math.max(0, 1 - p.photoBlur / 8);
  return floor + (.98 - floor) * .6 * sharpness;
}

// Preserve the existing materials through the default setting. Above it the
// user can fade the entire fill, including contrast floors, down to zero.
export function panelStrength(clarity: number, solid: boolean) {
  if (solid || clarity <= defaults.clarity) return 1;
  return Math.max(0, (100 - clarity) / (100 - defaults.clarity));
}

/** Choose foreground contrast independently of the theme once the panel is clear. */
export function darkWallpaper(name: ReturnType<typeof wallpaperName>, color: string) {
  if (name === "photo" || name === "solid") return readabilityBoost(color, false) > .19;
  return name === "deep_ocean" || name === "midnight_aurora" || name === "graphite_studio" || name === "nebula_dusk";
}

export function AppearanceLayer({ dark, prepareRaster }: { dark: boolean; prepareRaster?: boolean }) {
  const wallpaper = useRef<HTMLDivElement>(null);
  const firstShellPaint = useRef(true);
  const p = useAppearance(s => s.value);
  const [transparencyQuery] = useState(() => globalThis.matchMedia?.("(prefers-reduced-transparency: reduce)"));
  const [systemSolid, setSystemSolid] = useState(transparencyQuery?.matches ?? false);
  const solid = p.reduceTransparency || systemSolid;
  useLayoutEffect(() => {
    if (!transparencyQuery) return;
    const sync = () => setSystemSolid(transparencyQuery.matches);
    sync();
    transparencyQuery.addEventListener?.("change", sync);
    return () => transparencyQuery.removeEventListener?.("change", sync);
  }, [transparencyQuery]);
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
    root.toggleAttribute("data-solid-glass", solid);
    const strength = panelStrength(p.clarity, solid);
    root.toggleAttribute("data-clear-glass", strength === 0);
    root.toggleAttribute("data-wallpaper-ink", strength < .4);
    root.toggleAttribute("data-dark-wallpaper", darkWallpaper(name, name === "photo" ? tint : p.color));
    root.style.setProperty("--glass-strength", String(strength));
    root.toggleAttribute("data-custom-glass", p.clarity !== defaults.clarity || p.background !== "default");
    root.style.setProperty("--glass-adjust", String((defaults.clarity - p.clarity) * 0.0024));
    const boost = name === "photo" || name === "solid"
      ? readabilityBoost(name === "photo" ? tint : p.color, dark) : 0;
    root.style.setProperty("--glass-protection", String(boost));
    // Keep the clarity slider responsive even when contrast protection is active.
    const floor = surfaceFloor(name, dark, p.color) * (1 + (100 - p.clarity) * .002);
    root.style.setProperty("--glass-floor", String(floor));
    root.style.setProperty("--reading-floor", String(readingFloor(p, floor)));
    root.style.setProperty("--ambient-photo", name === "photo" && p.tint === "auto" && tint ? tint : "transparent");
  }, [p, name, tint, dark, solid]);

  useLayoutEffect(() => {
    const media = window.matchMedia?.("(prefers-reduced-motion: reduce)");
    const settle = () => {
      if (p.motion === "full" && !media?.matches) return;
      document.getAnimations?.().forEach(animation => {
        if (animation.id.startsWith("zc-")) animation.cancel();
      });
    };
    settle();
    media?.addEventListener?.("change", settle);
    return () => media?.removeEventListener?.("change", settle);
  }, [p.motion]);

  useLayoutEffect(() => {
    if (p.style !== "liquid" || p.motion !== "full") return;
    const media = window.matchMedia?.("(prefers-reduced-motion: reduce)");
    let pending = 0;
    let latest: PointerEvent;
    const paint = () => {
      pending = 0;
      const { target, clientX, clientY } = latest;
      if (!(target instanceof Element)) return;
      const node = target.closest<HTMLElement>(".zc-titlebar-search, .ap-trigger, .zc-nav-item");
      if (!node?.isConnected || node.closest('[data-sidebar-mode="rail"]')) return;
      const rect = node.getBoundingClientRect();
      node.style.setProperty("--glint-x", Math.round(clientX - rect.left) + "px");
      node.style.setProperty("--glint-y", Math.round(clientY - rect.top) + "px");
    };
    const move = (event: PointerEvent) => {
      if (media?.matches) return;
      latest = event;
      if (!pending) pending = requestAnimationFrame(paint);
    };
    document.addEventListener("pointermove", move, { passive: true });
    return () => {
      document.removeEventListener("pointermove", move);
      cancelAnimationFrame(pending);
    };
  }, [p.style, p.motion]);

  useLayoutEffect(() => {
    const initial = firstShellPaint.current;
    firstShellPaint.current = false;
    if (prepareRaster && p.style === "liquid" && !solid && wallpaper.current) {
      return prepareGlassRaster(wallpaper.current, initial);
    }
  }, [prepareRaster, p.style, solid]);

  if (!visible) return null;
  return <div ref={wallpaper} aria-hidden="true" className="appearance-layer">
    <WallpaperImage p={p} dark={dark} photo={photo} />
  </div>;
}

export function WallpaperImage({ p, dark, photo }: { p: Appearance; dark: boolean; photo: string }) {
  const name = wallpaperName(p, dark);
  const blur = name === "photo" ? p.photoBlur : name === "solid" ? 0 : p.blur;
  const sharedBlur = p.style === "liquid" && name !== "photo" && name !== "solid" && blur > 0;
  const background = name === "photo" && !photo ? (dark ? "deep_ocean" : "glacier_dawn") : name;
  return (
    <div data-wallpaper={background} style={{
      // Give the blur enough pixels outside the clip to avoid a bright rim.
      inset: p.fit === "cover" && blur > 0 ? -blur * 3 : undefined,
      backgroundImage: background === "photo" ? `url("${photo}")` : undefined,
      backgroundColor: background === "solid" ? p.color : undefined,
      backgroundSize: p.fit === "center" ? "auto" : p.fit,
      backgroundPosition: `${p.x}% ${p.y}%`,
      transformOrigin: `${p.x}% ${p.y}%`,
      transform: `scale(${p.zoom / 100})`,
      filter: sharedBlur ? `blur(${blur}px) saturate(1.15)` : blur ? `blur(${blur}px)` : undefined
    }} />
  );
}
