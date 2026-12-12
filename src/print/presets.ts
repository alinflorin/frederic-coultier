import { printerFromToml } from "./formats";
import { printerDefSchema, type PrinterDef } from "./printer";
import blueCast from "./presets/blue-cast-x-one.json";
import elegoo5 from "./presets/elegoo-mars-5.json";
import marsUltra from "./presets/elegoo-mars-5-ultra.toml?raw";
import sonic from "./presets/phrozen-sonic-mini-8k-s.toml?raw";
import type { Resin } from "./resin";

export interface Library {
  printers: PrinterDef[];
  resins: Resin[];
}

export const PRESET_SONIC = printerFromToml(sonic, "built in");
export const PRESET_MARS_ULTRA = printerFromToml(marsUltra, "built in");
/** Castable resin, data-sheet numbers for the Sonic Mini 8K; other printers vary (up to ~30%): test the exposure. */
export const PRESET_BLUE_CAST_X_ONE: Resin = blueCast;
/** The printer a new project starts with. */
export const DEFAULT_PRINTER_DEF: PrinterDef = PRESET_SONIC;

export const presets = (): Library => ({
  printers: [PRESET_SONIC, PRESET_MARS_ULTRA, printerDefSchema.parse({ ...elegoo5, source: "built in" })],
  resins: [PRESET_BLUE_CAST_X_ONE],
});
