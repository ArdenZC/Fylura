import { describe, expect, it } from "vitest";
import { defaults, readAppearance } from "../src/appearance/preferences";
import { readabilityBoost } from "../src/appearance/wallpaper";
import { surfaceFloor, wallpaperName } from "../src/appearance/AppearanceLayer";

describe("appearance compatibility", () => {
  it("reserves Liquid Glass for empty profiles and keeps established profiles classic", () => {
    expect(readAppearance({ length: 0, getItem: () => null }).style).toBe("liquid");
    expect(readAppearance({ length: 1, getItem: () => null }).style).toBe("classic");
    expect(readAppearance({ length: 1, getItem: () => "broken" }).style).toBe("classic");
    expect(readAppearance({ length: 1, getItem() { throw Error("unavailable"); } }).style).toBe("classic");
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

  it("switches the automatic wallpaper only, preserving explicit choices in both modes", () => {
    expect(wallpaperName(defaults, false)).toBe("glacier_dawn");
    expect(wallpaperName(defaults, true)).toBe("deep_ocean");
    for (const background of ["photo", "solid", "silver_mist"] as const) {
      for (const dark of [true, false]) expect(wallpaperName({ ...defaults, background }, dark)).toBe(background);
    }
  });
});
