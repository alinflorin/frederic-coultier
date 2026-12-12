import type { ExportPick } from "./components/ExportDialog";
import type { ExportFormat, FcProject } from "./types";

/** A one-click way to export for the project's resin printer: format, which steps run, and what to tell the user. */
export interface ExportPreset {
  id: string;
  format: ExportFormat;
  /** Build plate in mm (x, y, z) of the project's printer, for the fit check. */
  bed: (p: FcProject) => [number, number, number];
  /** Which export steps to switch on for this project. */
  pick: (p: FcProject, canSupports: boolean) => ExportPick;
  /** Slicer settings worth setting, shown as hints (translation keys under `export.preset.<id>.`). */
  hints: string[];
}

const casting = (p: FcProject) => p.settings.material.process === "casting";

export const EXPORT_PRESETS: ExportPreset[] = [
  {
    id: "resin",
    format: "stl-bin",
    // the printer comes from the project (a copy of the library entry), not from here
    bed: (p) => p.settings.printing.printerDef.bed,
    // Exact geometry (no simplifying: the screen resolves ~0.05 mm), supports and sprue baked in when they
    // exist. Casting masters are burned out, so they stay solid; a directly printed piece may be hollowed if
    // the project asks for it.
    pick: (p, canSupports) => ({
      supports: canSupports,
      simplify: false,
      sprue: casting(p),
      hollow: !casting(p) && p.settings.printing.hollow.enabled,
    }),
    hints: ["layer", "orientation", "slicer"],
  },
];

// "mars5" was the id when the app knew one printer only
export const presetById = (id: string | null | undefined) => EXPORT_PRESETS.find((x) => x.id === (id === "mars5" ? "resin" : id)) ?? null;
