import type { FcProject } from "./types";

export interface ExportPick {
  supports: boolean;
  simplify: boolean;
  sprue: boolean;
  hollow: boolean;
}

export type ExportPresetId = "printer" | "custom";

/**
 * The steps each way of exporting starts with. "For the printer" is exact geometry (no simplifying: the screen resolves the
 * detail): a casting master is burned out, so it stays solid; a piece printed directly is hollowed when the project asks for
 * it; the supports (when there are some) and the sprue the project has switched on go along. "Custom" starts from the
 * project's own optimization, hollow and sprue settings.
 */
export function exportPick(project: FcProject, preset: ExportPresetId, canSupports: boolean): ExportPick {
  const { printing, optimization, material } = project.settings;
  return preset === "printer"
    ? { supports: canSupports, simplify: false, sprue: printing.sprue, hollow: material.process !== "casting" && printing.hollow.enabled }
    : { supports: canSupports, simplify: optimization.simplify, sprue: printing.sprue, hollow: printing.hollow.enabled };
}
