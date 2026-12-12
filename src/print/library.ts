import { useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getPref, setPref } from "../prefs";
import { readSettingsFile, type Found } from "./formats";
import { presets, type Library } from "./presets";
import { printerDefSchema, type PrinterDef } from "./printer";
import { DEFAULT_RESIN, type Resin } from "./resin";

export type { Library } from "./presets";

/**
 * The printers and resins the user can pick from: built-in presets (data files in `presets/`), settings files the
 * user imports (Encrust machine/resin TOML, Owl JSON, PrusaSlicer .ini) and profiles fetched from a URL on request.
 * Kept in the app's settings store on this device; a project copies the printer and resin it uses, so it never
 * depends on the library.
 */
const KEY = "printLibrary";

const read = (): Library => {
  try {
    const j = getPref<Library>(KEY);
    if (j && Array.isArray(j.printers) && Array.isArray(j.resins) && j.printers.length) {
      return { printers: j.printers.map((p) => printerDefSchema.parse(p)), resins: j.resins };
    }
  } catch {
    // damaged: start from the presets
  }
  return presets();
};

let current: Library | null = null;
const listeners = new Set<() => void>();

const save = (next: Library) => {
  current = next;
  setPref(KEY, next);
  for (const l of listeners) l();
};

export const getLibrary = (): Library => (current ??= read());
/** Reads the library again (after the preferences were loaded or changed). */
export const reloadLibrary = () => {
  current = read();
  for (const l of listeners) l();
};
export const useLibrary = (): Library => useSyncExternalStore((l) => (listeners.add(l), () => void listeners.delete(l)), getLibrary, getLibrary);

/** Puts printers and resins in the library (same id/name: replaced). */
export function addToLibrary(found: Found) {
  const lib = getLibrary();
  const printers = [...lib.printers];
  for (const p of found.printers) {
    const i = printers.findIndex((x) => x.id === p.id);
    if (i >= 0) printers[i] = p;
    else printers.push(p);
  }
  const resins = [...lib.resins];
  for (const r of found.resins) {
    const i = resins.findIndex((x) => x.name === r.name);
    if (i >= 0) resins[i] = r;
    else resins.push(r);
  }
  save({ printers, resins });
}

export const removePrinter = (id: string) => save({ ...getLibrary(), printers: getLibrary().printers.filter((p) => p.id !== id) });
export const removeResin = (name: string) => save({ ...getLibrary(), resins: getLibrary().resins.filter((r) => r.name !== name) });
export const resetLibrary = () => save(presets());

/** A printer by id, or by name (the old project files named it). */
export const findPrinter = (id: string): PrinterDef | undefined => {
  const all = getLibrary().printers;
  const low = id.trim().toLowerCase();
  return all.find((p) => p.id === id) ?? all.find((p) => p.id === low || p.name.toLowerCase() === low);
};
export const findResin = (name: string): Resin | undefined => {
  const all = getLibrary().resins;
  return all.find((r) => r.name === name) ?? all.find((r) => r.name.toLowerCase() === name.trim().toLowerCase());
};

const summary = (f: Found) =>
  [
    f.printers.length ? `${f.printers.length} printer(s): ${f.printers.map((p) => p.name).join(", ")}` : "",
    f.resins.length ? `${f.resins.length} resin(s): ${f.resins.map((r) => r.name).join(", ")}` : "",
  ]
    .filter(Boolean)
    .join("; ");

/** Imports the text of a settings file; returns what was added. */
export function importText(text: string, source: string): string {
  const found = readSettingsFile(text, DEFAULT_RESIN, source);
  addToLibrary(found);
  return summary(found);
}

/** Fetches a settings file from the web (https only, in Rust, and only when the user asks) and imports it. */
export async function importUrl(url: string): Promise<string> {
  const text = await invoke<string>("fetch_profile", { url });
  return importText(text, url);
}
