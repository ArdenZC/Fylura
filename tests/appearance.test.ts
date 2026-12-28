import { describe, expect, it } from "vitest";
import { defaults, readAppearance } from "../src/appearance/preferences";
import { displaySize, importPhoto, maxPhotoBytes, readabilityBoost, validPhotoSize } from "../src/appearance/wallpaper";
import { darkWallpaper, panelStrength, readingFloor, surfaceFloor, wallpaperName } from "../src/appearance/AppearanceLayer";

describe("appearance compatibility", () => {
  it("adapts the text independently of the app theme when the wallpaper shows through", () => {
    expect(darkWallpaper("deep_ocean", "")).toBe(true);
    expect(darkWallpaper("glacier_dawn", "")).toBe(false);
    expect(darkWallpaper("photo", "#161719")).toBe(true);
    expect(darkWallpaper("solid", "#eff0ff")).toBe(false);
  });
  it("fades the complete panel fill to zero without overriding reduced transparency", () => {
    expect(panelStrength(0, false)).toBe(1);
    expect(panelStrength(defaults.clarity, false)).toBe(1);
    expect(panelStrength(75, false)).toBeLessThan(1);
    expect(panelStrength(99, false)).toBeGreaterThan(0);
    expect(panelStrength(100, false)).toBe(0);
    expect(panelStrength(100, true)).toBe(1);
    for (const style of ["liquid", "classic"]) {
      const value = readAppearance({ length: 1, getItem: () => JSON.stringify({ style, clarity: 100 }) });
      expect(value.clarity).toBe(100);
      expect(value.style).toBe(style);
    }
  });

  it("reserves Liquid Glass for empty profiles and keeps established profiles classic", () => {
    expect(readAppearance({ length: 0, getItem: () => null }).style).toBe("liquid");
    expect(readAppearance({ length: 1, getItem: () => null }).style).toBe("classic");
    expect(readAppearance({ length: 1, getItem: () => "broken" }).style).toBe("classic");
    expect(readAppearance({ length: 1, getItem() { throw Error("unavailable"); } }).style).toBe("classic");
  });

  it("keeps photo blur independent and respects older active photo settings", () => {
    const read = (value: object) => readAppearance({ length: 1, getItem: () => JSON.stringify(value) });
    expect(read({ background: "default", blur: 8 }).photoBlur).toBe(0);
    expect(read({ background: "photo", blur: 5 }).photoBlur).toBe(5);
    expect(read({ background: "photo", blur: 8, photoBlur: 0 }).photoBlur).toBe(0);
  });

  it("accepts known options and rejects invalid URLs, colors and unbounded sizes", () => {
    const value = readAppearance({ length: 1, getItem: () => JSON.stringify({
      style: "liquid", background: "https://example.invalid", color: "url(bad)",
      zoom: 2000, blur: -1, x: "100", motion: "off", reduceTransparency: "true"
    }) });
    expect(value).toEqual({ ...defaults, zoom: 180, blur: 0, motion: "off" });
  });

  it("raises protection for backgrounds opposite to the theme", () => {
    expect(readabilityBoost("#ffffff", true)).toBeGreaterThan(readabilityBoost("#000000", true));
    expect(readabilityBoost("#000000", false)).toBeGreaterThan(readabilityBoost("#ffffff", false));
    expect(readabilityBoost("", false)).toBeGreaterThan(0);
  });

  it("protects opposite backgrounds and local photo regions without flattening matching defaults", () => {
    for (const dark of [true, false]) {
      expect(surfaceFloor(wallpaperName(defaults, dark), dark, defaults.color)).toBe(0);
      expect(surfaceFloor(wallpaperName(defaults, !dark), dark, defaults.color)).toBe(.8);
      expect(surfaceFloor("photo", dark, defaults.color)).toBe(.8);
      expect(surfaceFloor("solid", dark, dark ? "#ffffff" : "#000000")).toBe(.8);
    }
  });

  it("protects sharp photo text while keeping the clarity slider and independent blur responsive", () => {
    const photo = { ...defaults, background: "photo" as const };
    const sharp = readingFloor(photo, .8);
    expect(sharp).toBeGreaterThan(.9);
    expect(readingFloor(photo, .96)).toBeGreaterThan(sharp);
    expect(readingFloor({ ...photo, photoBlur: 4 }, .8)).toBeLessThan(sharp);
    expect(readingFloor({ ...photo, photoBlur: 8 }, .8)).toBe(.8);
    expect(readingFloor({ ...photo, style: "classic" }, .8)).toBe(.8);
    expect(readingFloor(defaults, 0)).toBe(0);
  });

  it("switches the automatic wallpaper only, preserving explicit choices in both modes", () => {
    expect(wallpaperName(defaults, false)).toBe("glacier_dawn");
    expect(wallpaperName(defaults, true)).toBe("deep_ocean");
    for (const background of ["photo", "solid", "silver_mist"] as const) {
      for (const dark of [true, false]) expect(wallpaperName({ ...defaults, background }, dark)).toBe(background);
    }
  });
});

describe("local wallpaper bounds", () => {
  it("accepts high-resolution dimensions within the pixel budget", () => {
    expect(maxPhotoBytes).toBe(100 * 1024 * 1024);
    expect(validPhotoSize(8000, 8000)).toBe(true);
    expect(validPhotoSize(8000, 8001)).toBe(false);
    expect(validPhotoSize(0, 1000)).toBe(false);
  });

  it.each([[3840, 2160], [7680, 4320], [4320, 7680], [8192, 4320], [640, 480]])("preserves %i × %i pixels", (width, height) => {
    expect(displaySize(width, height)).toEqual({ width, height });
  });

  it("bounds the decode surface for oversized panoramas and square photos", () => {
    expect(displaySize(16000, 4000)).toEqual({ width: 8192, height: 2048 });
    expect(displaySize(8000, 8000)).toEqual({ width: 6000, height: 6000 });
  });

  it("rejects oversized files and unsupported formats before loading", async () => {
    expect(await importPhoto({ type: "image/png", size: maxPhotoBytes + 1 } as File)).toBe(false);
    expect(await importPhoto({ type: "image/svg+xml", size: 1024 } as File)).toBe(false);
  });
});
