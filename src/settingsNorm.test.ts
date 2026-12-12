import { describe, expect, it } from "vitest";
import { DEFAULT_SETTINGS } from "./defaults";
import { applyPatch } from "./agent/settingsPatch";
import { DENSITY } from "./materials";
import { normalizeSettings } from "./settingsNorm";

describe("opening project settings", () => {
  it("starts new projects on the Sonic Mini 8K S with Blue Cast X-One", () => {
    const p = DEFAULT_SETTINGS.printing;
    expect(p.printer).toBe("phrozen-sonic-mini-8k-s");
    expect(p.printerDef.bed).toEqual([165.792, 71.28, 170]);
    expect(p.resin).toMatchObject({ name: "Blue Cast X-One", exposure: 8 });
    expect(p.cut).toBeNull();
    expect(p).toMatchObject({ spin: 0, scale: 1, mirror: false, place: { x: 0, y: 0 } });
  });
  it("opens a file from before the library: the printer is looked up by name, the new parameters have defaults", () => {
    const old = { ...DEFAULT_SETTINGS, printing: { printer: "Elegoo Mars 5", minWall: 0.7, tilt: 20, supports: DEFAULT_SETTINGS.printing.supports } };
    const s = normalizeSettings(old);
    expect(s.printing.printer).toBe("elegoo-mars-5");
    expect(s.printing.printerDef.bed).toEqual([153.4, 77, 150]);
    expect(s.printing.tilt).toBe(20);
    expect(s.printing.spin).toBe(0);
    expect(s.printing.hollow).toEqual(DEFAULT_SETTINGS.printing.hollow);
  });
  it("keeps the printer and resin copy a project carries, even if the library lacks them", () => {
    const own = { id: "mine", name: "Mine", bed: [10, 20, 30], plate: [10, 20], toml: "x = 1" };
    const resin = { ...DEFAULT_SETTINGS.printing.resin, name: "Own", exposure: 5 };
    const s = normalizeSettings({ ...DEFAULT_SETTINGS, printing: { ...DEFAULT_SETTINGS.printing, printer: "mine", printerDef: own, resin } });
    expect(s.printing.printerDef).toEqual(own);
    expect(s.printing.resin.exposure).toBe(5);
  });
});

describe("set", () => {
  it("picks a printer and a resin from the library and copies them into the project", () => {
    const a = applyPatch(DEFAULT_SETTINGS, { printing: { printer: "elegoo-mars-5-ultra", resin: { preset: "Blue Cast X-One", exposure: 9 } } });
    expect(a.next.printing.resin.exposure).toBe(9);
    expect(a.next.printing.printerDef.id).toBe("elegoo-mars-5-ultra");
    expect(a.next.printing.resin).toMatchObject({ name: "Blue Cast X-One", exposure: 9, bottomLayers: 25 });
    expect(a.changed).toEqual(expect.arrayContaining(["printing.printer", "printing.resin.exposure"]));
    expect(() => applyPatch(DEFAULT_SETTINGS, { printing: { printer: "nope" } })).toThrow(/no printer/);
    expect(() => applyPatch(DEFAULT_SETTINGS, { printing: { resin: { preset: "nope" } } })).toThrow(/no resin/);
    expect(() => applyPatch(DEFAULT_SETTINGS, { printing: { printerDef: {} } })).toThrow(/cannot be set/);
  });
  it("validates the orientation", () => {
    expect(applyPatch(DEFAULT_SETTINGS, { printing: { spin: 45, scale: 1.5, mirror: true, place: { x: 3 } } }).next.printing).toMatchObject({ spin: 45, scale: 1.5, mirror: true, place: { x: 3, y: 0 } });
    expect(() => applyPatch(DEFAULT_SETTINGS, { printing: { scale: 0 } })).toThrow(/between/);
    expect(() => applyPatch(DEFAULT_SETTINGS, { printing: { cut: null } })).toThrow(/cut/);
  });
  it("units: new projects use mm, the agent may set in, a made-up value falls back", () => {
    expect(DEFAULT_SETTINGS.general.units).toBe("mm");
    expect(applyPatch(DEFAULT_SETTINGS, { general: { units: "in" } }).next.general.units).toBe("in");
    expect(() => applyPatch(DEFAULT_SETTINGS, { general: { units: "yd" } })).toThrow(/mm, in/);
    const old = { ...DEFAULT_SETTINGS, general: { name: "x", notes: "" } };
    expect(normalizeSettings(old).general.units).toBe("mm");
    expect(normalizeSettings({ ...DEFAULT_SETTINGS, general: { ...DEFAULT_SETTINGS.general, units: "yd" } }).general.units).toBe("mm");
  });
  it("14k gold: density 13.07, settable by the agent", () => {
    expect(DENSITY.gold14).toBe(13.07);
    expect(applyPatch(DEFAULT_SETTINGS, { material: { metal: "gold14" } }).next.material.metal).toBe("gold14");
    expect(normalizeSettings({ ...DEFAULT_SETTINGS, material: { metal: "unobtainium", process: "casting" } }).material.metal).toBe("silver925");
  });
});
