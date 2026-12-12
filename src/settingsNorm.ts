import { DEFAULT_SETTINGS } from "./defaults";
import { findPrinter, findResin } from "./print/library";
import { printerDefSchema, type PrinterDef } from "./print/printer";
import { DEFAULT_RESIN, type Resin } from "./print/resin";
import type { ProjectSettings } from "./types";

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);

/** Fills anything missing or mistyped in `loaded` from `defaults`, so older or hand-edited files still open. */
export function mergeDeep<T>(defaults: T, loaded: unknown): T {
  if (!isObject(defaults) || !isObject(loaded)) {
    return typeof loaded === typeof defaults && loaded !== null ? (loaded as T) : defaults;
  }
  const out: Record<string, unknown> = {};
  for (const key of Object.keys(defaults)) {
    out[key] = mergeDeep(defaults[key], loaded[key]);
  }
  return out as T;
}

const num = (v: unknown) => typeof v === "number" && Number.isFinite(v);

function readResin(raw: unknown): Resin {
  if (!isObject(raw)) return { ...DEFAULT_RESIN };
  const out: Resin = { ...DEFAULT_RESIN };
  if (typeof raw.name === "string") out.name = raw.name;
  for (const k of Object.keys(DEFAULT_RESIN) as (keyof Resin)[]) if (k !== "name" && num(raw[k])) (out[k] as number) = raw[k] as number;
  return out;
}

/**
 * Settings read from a file or a snapshot, whatever version wrote them: missing groups come from the defaults, the printer
 * and resin the project keeps its own copy of are read as they are (a file from before the library only names its printer:
 * that one is looked up in the library).
 */
export function normalizeSettings(raw: unknown): ProjectSettings {
  const base = DEFAULT_SETTINGS;
  const { printerDef: _d, resin: _r, ...rest } = base.printing;
  const merged = mergeDeep({ ...base, printing: rest }, raw) as unknown as ProjectSettings;
  const loaded = isObject(raw) && isObject(raw.printing) ? raw.printing : {};
  const parsed = printerDefSchema.safeParse(loaded.printerDef);
  const named = typeof loaded.printer === "string" ? findPrinter(loaded.printer) : undefined;
  const printerDef: PrinterDef = parsed.success ? parsed.data : (named ?? base.printing.printerDef);
  const resin = isObject(loaded.resin) ? readResin(loaded.resin) : (typeof loaded.resin === "string" && findResin(loaded.resin)) || { ...DEFAULT_RESIN };
  return { ...merged, printing: { ...merged.printing, printer: printerDef.id, printerDef, resin } };
}
