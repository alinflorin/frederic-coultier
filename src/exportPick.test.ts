import { describe, expect, it } from "vitest";
import { DEFAULT_SETTINGS } from "./defaults";
import { exportPick } from "./exportPick";
import type { FcProject } from "./types";

const project = (over: (s: FcProject["settings"]) => FcProject["settings"]) => ({ settings: over(structuredClone(DEFAULT_SETTINGS)) }) as FcProject;

describe("export presets", () => {
  it("for the printer: exact, the project's sprue, a casting master stays solid", () => {
    const p = project((s) => ({ ...s, material: { ...s.material, process: "casting" }, printing: { ...s.printing, sprue: true, hollow: { ...s.printing.hollow, enabled: true } }, optimization: { ...s.optimization, simplify: true } }));
    expect(exportPick(p, "printer", true)).toEqual({ supports: true, simplify: false, sprue: true, hollow: false });
  });
  it("for the printer: a piece printed directly is hollowed when the project asks", () => {
    const p = project((s) => ({ ...s, material: { ...s.material, process: "direct" }, printing: { ...s.printing, hollow: { ...s.printing.hollow, enabled: true } } }));
    expect(exportPick(p, "printer", false)).toEqual({ supports: false, simplify: false, sprue: false, hollow: true });
  });
  it("custom starts from the project's own steps", () => {
    const p = project((s) => ({ ...s, optimization: { ...s.optimization, simplify: true }, printing: { ...s.printing, hollow: { ...s.printing.hollow, enabled: true } } }));
    expect(exportPick(p, "custom", true)).toEqual({ supports: true, simplify: true, sprue: false, hollow: true });
  });
});
