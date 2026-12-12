import { portableBook, readBook } from "./chat/book";
import { readHistory } from "./history";
import { getPref, setPref } from "./prefs";
import { normalizeSettings } from "./settingsNorm";
import type { FcProject, SourceFile, Support, SupportsData } from "./types";

/** What the Rust side reads from and writes to a .fc file. */
export interface WireProject {
  files: SourceFile[];
  settings: unknown;
  chat: unknown;
  supports: unknown;
  history: unknown;
}

const isObject = (v: unknown): v is Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v);

const num = (v: unknown) => typeof v === "number" && Number.isFinite(v);

function readSupports(raw: unknown): SupportsData {
  if (!isObject(raw) || !Array.isArray(raw.list)) return { list: [], nextId: 1 };
  const list = raw.list.filter(
    (s): s is Support => isObject(s) && num(s.id) && num(s.x) && num(s.y) && num(s.z),
  ).map((s) => ({ ...s, source: s.source === "manual" ? "manual" as const : "auto" as const }));
  const nextId = Math.max(num(raw.nextId) ? (raw.nextId as number) : 1, ...list.map((s) => s.id + 1));
  return { list, nextId };
}

export function fromWire(w: WireProject): FcProject {
  return {
    formatVersion: 1,
    files: w.files,
    settings: normalizeSettings(w.settings),
    supports: readSupports(w.supports),
    chats: readBook(w.chat),
    history: readHistory(w.history),
  };
}

export function toWire(p: FcProject): WireProject {
  return { files: p.files, settings: p.settings, chat: { version: 1, ...portableBook(p.chats) }, supports: p.supports, history: p.history };
}

export const baseName = (path: string) => path.split(/[\\/]/).pop() ?? path;

/** A file name that is safe on every OS. */
export const safeName = (name: string) => name.replace(/[\\/:*?"<>|]+/g, "-").trim() || "Untitled";

// --- recent files (per-device convenience, kept in the app preferences) ---

export interface Recent {
  path: string;
  name: string;
}
const RECENT_KEY = "recentProjects";

export function getRecents(): Recent[] {
  const raw = getPref<unknown>(RECENT_KEY);
  return Array.isArray(raw) ? raw.filter((r) => typeof r?.path === "string") : [];
}

function setRecents(list: Recent[]) {
  setPref(RECENT_KEY, list.slice(0, 8));
}

export function addRecent(path: string) {
  setRecents([{ path, name: baseName(path) }, ...getRecents().filter((r) => r.path !== path)]);
}

export function removeRecent(path: string) {
  setRecents(getRecents().filter((r) => r.path !== path));
}
