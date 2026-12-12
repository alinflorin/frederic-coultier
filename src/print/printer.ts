import { z } from "zod";

/**
 * A resin printer as data: its build volume decides what fits, and a slicer machine profile (Encrust TOML) makes it
 * sliceable. Definitions come from the library (`library.ts`: built-in presets, imported files, online profiles);
 * the project keeps a copy of the one it uses, so it opens the same anywhere. Exporting an STL needs none.
 */
export const printerDefSchema = z.object({
  id: z.string().min(1),
  name: z.string().min(1),
  /** Build volume x, y, z in mm. */
  bed: z.tuple([z.number().positive(), z.number().positive(), z.number().positive()]),
  /** The lit screen area x, y in mm (what a sliced layer is centred on). */
  plate: z.tuple([z.number().positive(), z.number().positive()]),
  /** Encrust machine profile (TOML); without it the printer is good for fit checks but cannot be sliced for. */
  toml: z.string().optional(),
  /** File extension of the sliced file (`prz`, `goo`, `ctb`, ...). */
  output: z.string().optional(),
  /** Where the definition came from (a file name or URL). */
  source: z.string().optional(),
});
export type PrinterDef = z.infer<typeof printerDefSchema>;

export const bedOf = (p: Pick<PrinterDef, "bed">): [number, number, number] => [...p.bed];
