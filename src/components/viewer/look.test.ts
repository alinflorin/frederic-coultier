import { describe, expect, it } from "vitest";
import { DEFAULT_LOOK, LIGHT_PRESETS, LIGHT_SPECS, matcapPixels, normalizeLook, rigDirections } from "./look";

describe("look", () => {
  it("has a spec for every preset", () => {
    for (const p of LIGHT_PRESETS) expect(LIGHT_SPECS[p]).toBeDefined();
    expect(LIGHT_PRESETS).toContain(DEFAULT_LOOK.light);
  });

  it("falls back to the default for junk", () => {
    expect(normalizeLook(null)).toEqual(DEFAULT_LOOK);
    expect(normalizeLook({ light: "disco", brightness: "x", ao: 3, surface: "gold" })).toEqual(DEFAULT_LOOK);
  });

  it("clamps numbers and keeps valid values", () => {
    const l = normalizeLook({ light: "soft", brightness: 99, angle: -500, aoStrength: 0, ao: false, surface: "plastic" });
    expect(l).toEqual({ light: "soft", brightness: 2.5, angle: -180, ao: false, aoStrength: 0.2, surface: "plastic" });
  });

  it("puts the key light up and to the left, in front, and the rim behind", () => {
    const { key, fill, rim } = rigDirections(0);
    expect(key.x).toBeLessThan(0);
    expect(key.y).toBeGreaterThan(0);
    expect(key.z).toBeGreaterThan(0);
    expect(fill.x).toBeGreaterThan(0);
    expect(rim.z).toBeLessThan(0);
    expect(key.length()).toBeCloseTo(1);
  });

  it("turns the rig about the view axis only", () => {
    const a = rigDirections(0).key;
    const b = rigDirections(90).key;
    expect(b.z).toBeCloseTo(a.z);
    expect(b.angleTo(a)).toBeGreaterThan(0.5);
  });

  it("draws a lit sphere: brighter towards the light, opaque everywhere", () => {
    const n = 32;
    const px = matcapPixels(n);
    const at = (x: number, y: number) => px[(y * n + x) * 4];
    expect(at(10, 9)).toBeGreaterThan(at(24, 26)); // upper left beats lower right
    for (let i = 3; i < px.length; i += 4) expect(px[i]).toBe(255);
  });
});
