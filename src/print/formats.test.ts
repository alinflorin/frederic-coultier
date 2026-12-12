import { describe, expect, it } from "vitest";
import { printerFromToml, readSettingsFile, resinsFromIni } from "./formats";
import { DEFAULT_RESIN, resinMissing } from "./resin";
import sonic from "./presets/phrozen-sonic-mini-8k-s.toml?raw";
import ultra from "./presets/elegoo-mars-5-ultra.toml?raw";

describe("printer files", () => {
  it("reads an Encrust machine profile", () => {
    const p = printerFromToml(sonic, "test");
    expect(p.id).toBe("phrozen-sonic-mini-8k-s");
    expect(p.bed).toEqual([165.792, 71.28, 170]);
    expect(p.plate).toEqual([165.792, 71.28]);
    expect(p.output).toBe("prz");
    expect(p.toml).toContain("[build_volume]");
    expect(printerFromToml(ultra).name).toContain("Mars 5 Ultra");
  });
  it("reads Owl JSON, one object or a bundle, and tells what is wrong", () => {
    const one = readSettingsFile(JSON.stringify({ id: "x", name: "X", bed: [100, 50, 120], plate: [100, 50] }), DEFAULT_RESIN, "file");
    expect(one.printers[0]!.bed).toEqual([100, 50, 120]);
    expect(one.printers[0]!.source).toBe("file");
    const bundle = readSettingsFile(JSON.stringify({ printers: [{ id: "y", name: "Y", bed: [1, 2, 3], plate: [1, 2] }], resins: [{ name: "R", exposure: 3, layerHeight: 0.05 }] }), DEFAULT_RESIN);
    expect(bundle.printers).toHaveLength(1);
    expect(bundle.resins[0]!.name).toBe("R");
    expect(() => readSettingsFile("nonsense: [", DEFAULT_RESIN)).toThrow(/not JSON or TOML/);
    expect(() => readSettingsFile("a = 1", DEFAULT_RESIN)).toThrow(/no name/);
  });
});

describe("resin files", () => {
  it("fills what a file does not say from the base and invents nothing", () => {
    const f = readSettingsFile('name = "Test"\nexposure_s = 2.5\nlayer_height_mm = 0.04', DEFAULT_RESIN);
    expect(f.resins[0]).toMatchObject({ name: "Test", exposure: 2.5, layerHeight: 0.04, bottomExposure: 0, liftDistance: 0 });
    expect(resinMissing(f.resins[0]!)).toEqual(["printing.resin.bottomExposure", "printing.resin.bottomLayers", "printing.resin.liftDistance"]);
    expect(resinMissing(DEFAULT_RESIN)).toContain("printing.resin.name");
  });
  it("reads PrusaSlicer sla_material sections and skips the common ones", () => {
    const ini = ["[sla_material:*common*]", "exposure_time = 9", "[sla_material:Grey]", "inherits = *common*", "layer_height = 0.05", "initial_exposure_time = 30"].join("\n");
    const r = resinsFromIni(ini, DEFAULT_RESIN);
    expect(r).toHaveLength(1);
    expect(r[0]).toMatchObject({ name: "Grey", exposure: 9, bottomExposure: 30, layerHeight: 0.05 });
  });
});
