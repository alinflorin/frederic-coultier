import { sliceModel, printParams, type SliceOptions, type SliceReport } from "./api";
import type { FcProject } from "./types";

/** What slicing the project asks of the engine: the print setup as stored, with the stored supports unless switched off. */
export function sliceOptions(p: FcProject, pick: { supports: boolean; hollow: boolean }): SliceOptions {
  const pr = p.settings.printing;
  const on = pr.supports.enabled;
  // supports off: the piece lies on the plate as modelled, no lift
  const params = on ? printParams(pr) : { ...printParams(pr, false), lift: 0, raft: 0 };
  return {
    print: { params, supports: on && pick.supports ? p.supports.list : [] },
    sprue: pr.sprue ? { diameter: pr.sprueDiameter, length: pr.sprueLength, at: pr.sprueAt } : undefined,
    hollow: pick.hollow ? { wall: pr.hollow.wall, drain: pr.hollow.drain } : undefined,
    printer: pr.printerDef,
    resin: pr.resin,
  };
}

/** Slices the project into `path` (its extension becomes the printer's). Runs in a blocking task of the backend. */
export function sliceProject(
  p: FcProject,
  path: string,
  pick: { supports: boolean; hollow: boolean },
  overwrite = true,
): Promise<SliceReport> {
  return sliceModel(p.files, path, { ...sliceOptions(p, pick), overwrite });
}
