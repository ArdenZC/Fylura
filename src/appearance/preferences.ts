import { create } from "zustand";

export const presets = [
  "glacier_dawn", "aurora_bay", "nebula_dusk", "sunset_ridge",
  "deep_ocean", "midnight_aurora", "silver_mist", "graphite_studio"
] as const;
export type Preset = typeof presets[number];
export type Appearance = {
  style: "classic" | "liquid";
  background: Preset | "default" | "photo" | "solid";
  color: string;
  fit: "cover" | "contain" | "center";
  zoom: number;
  x: number;
  y: number;
  clarity: number;
  blur: number;
  photoBlur: number;
  tint: "auto" | "fixed";
  motion: "full" | "light" | "off";
  reduceTransparency: boolean;
};

export const preferenceKey = "zc-appearance-v1";
export const defaults: Appearance = {
  style: "liquid", background: "default", color: "#85b7dd", fit: "cover",
  zoom: 100, x: 50, y: 50, clarity: 55, blur: 8, photoBlur: 0,
  tint: "auto", motion: "full", reduceTransparency: false
};

function limit(value: unknown, fallback: number, low = 0, high = 100) {
  return typeof value === "number" && Number.isFinite(value)
    ? Math.max(low, Math.min(high, value)) : fallback;
}

export function readAppearance(storage: Pick<Storage, "getItem" | "length">): Appearance {
  const fallback: Appearance = { ...defaults, style: "classic" };
  try {
    const raw = storage.getItem(preferenceKey);
    if (!raw) return storage.length === 0 ? defaults : fallback;
    const p = JSON.parse(raw);
    return {
      style: p.style === "liquid" ? "liquid" : "classic",
      background: [...presets, "solid", "photo"].includes(p.background) ? p.background : "default",
      color: typeof p.color === "string" && /^#[a-f0-9]{6}$/i.test(p.color) ? p.color : defaults.color,
      fit: ["contain", "center"].includes(p.fit) ? p.fit : "cover",
      zoom: limit(p.zoom, 100, 100, 180),
      x: limit(p.x, 50), y: limit(p.y, 50),
      clarity: limit(p.clarity, 55), blur: limit(p.blur, 8, 0, 32),
      photoBlur: limit(p.photoBlur, p.background === "photo" ? limit(p.blur, 0, 0, 32) : 0, 0, 32),
      tint: p.tint === "fixed" ? "fixed" : "auto",
      motion: ["off", "light"].includes(p.motion) ? p.motion : "full",
      reduceTransparency: p.reduceTransparency === true
    };
  } catch { return fallback; }
}

function initial(): Appearance {
  try { return readAppearance(window.localStorage); }
  catch { return { ...defaults, style: "classic" }; }
}

type Model = {
  value: Appearance;
  unsaved: boolean;
  update: (change: Partial<Appearance>) => void;
};

export const useAppearance = create<Model>((set, get) => ({
  value: initial(),
  unsaved: false,
  update(change) {
    const value = { ...get().value, ...change };
    try {
      localStorage.setItem(preferenceKey, JSON.stringify(value));
      set({ value, unsaved: false });
    } catch { set({ value, unsaved: true }); }
  }
}));

export function syncAppearance() {
  useAppearance.setState({ value: initial(), unsaved: false });
}
