import type { SourceFile } from "./types";

/** The engines that turn a source file into geometry, told apart by the ending of the file name. */
export interface SourceEngine {
  id: "scad" | "manifold" | "occt" | "truck" | "brepkit";
  /** File name ending, with the dot. */
  ext: string;
  label: string;
  /** What a new file of this kind starts with. */
  starter: string;
}

export const ENGINES: SourceEngine[] = [
  { id: "scad", ext: ".scad", label: "OpenSCAD", starter: "// New OpenSCAD file\n$fn = 64;\n" },
  {
    id: "manifold",
    ext: ".manifold.js",
    label: "Manifold (JavaScript)",
    starter: "// Manifold: the manifold-3d API. Return a Manifold or an array of them.\nreturn Manifold.cube([10, 10, 10], true);\n",
  },
  {
    id: "occt",
    ext: ".occt.js",
    label: "OpenCASCADE (JavaScript)",
    starter: "// OpenCASCADE B-rep: Shape and Wire. Return a Shape or an array of them.\nreturn Shape.box([10, 10, 10], true).fillet(1);\n",
  },
  {
    id: "truck",
    ext: ".truck.js",
    label: "monstertruck (JavaScript)",
    starter: "// monstertruck, a B-rep kernel in pure Rust: Solid and Profile. Return a Solid or an array of them.\nreturn Solid.box([10, 10, 10], true);\n",
  },
  {
    id: "brepkit",
    ext: ".brepkit.js",
    label: "brepkit (JavaScript)",
    starter: "// brepkit B-rep: Solid and Profile. Return a Solid or an array of them.\nreturn Solid.box([10, 10, 10]);\n",
  },
];

export function engineOf(name: string): SourceEngine | undefined {
  const lower = name.toLowerCase();
  return ENGINES.filter((e) => lower.endsWith(e.ext) && lower.length > e.ext.length).sort((a, b) => b.ext.length - a.ext.length)[0];
}

/** The editor language of a file: `scad`, `js` or plain text. */
export function languageOf(name: string): "scad" | "js" | "text" {
  const e = engineOf(name);
  if (e) return e.id === "scad" ? "scad" : "js";
  return /\.(c|m)?js$/i.test(name) ? "js" : "text";
}

/** Why `name` cannot be used for a file, or null. */
export function nameProblem(files: readonly SourceFile[], name: string, except?: string): string | null {
  const n = name.trim();
  if (!n) return "empty";
  if (n.length > 80 || /[\\/:*?"<>|]/.test(n) || n.startsWith(".")) return "invalid";
  if (files.some((f) => f.name.toLowerCase() === n.toLowerCase() && f.name !== except)) return "exists";
  return null;
}

/** A name that is free: `base` itself or `base-2`... keeping the ending. */
export function uniqueName(files: readonly SourceFile[], base: string): string {
  if (!files.some((f) => f.name === base)) return base;
  const e = engineOf(base);
  const ext = e ? e.ext : base.includes(".") ? base.slice(base.lastIndexOf(".")) : "";
  const stem = base.slice(0, base.length - ext.length);
  for (let i = 2; ; i++) if (!files.some((f) => f.name === `${stem}-${i}${ext}`)) return `${stem}-${i}${ext}`;
}

export const fileText = (files: readonly SourceFile[], name: string) => files.find((f) => f.name === name)?.text;

export function withText(files: SourceFile[], name: string, text: string): SourceFile[] {
  return files.map((f) => (f.name === name ? (f.text === text ? f : { ...f, text }) : f));
}

/** The first file that has an engine: where imports are appended and what a single-file view shows. */
export const mainFile = (files: readonly SourceFile[]) => files.find((f) => engineOf(f.name))?.name ?? files[0]?.name;

/** The OpenSCAD file new OpenSCAD code goes into (made if the project has none). */
export function withScad(files: SourceFile[], change: (text: string) => string): SourceFile[] {
  const target = files.find((f) => engineOf(f.name)?.id === "scad");
  if (target) return withText(files, target.name, change(target.text));
  return [...files, { name: uniqueName(files, "model.scad"), text: change("") }];
}

const keys = new WeakMap<readonly SourceFile[], string>();
/** One string that is equal for equal sets of files (used to tell a fresh render from a stale one). */
export function filesKey(files: readonly SourceFile[]): string {
  let k = keys.get(files);
  if (k === undefined) {
    k = files.map((f) => `${f.name}\0${f.text}`).join("\0\0");
    keys.set(files, k);
  }
  return k;
}

/** All the files as one text (headers between them when there are several), for diffs and line counts. */
export function bundleText(files: readonly SourceFile[]): string {
  if (files.length === 1) return files[0].text;
  return files.map((f) => `// ---- ${f.name} ----\n${f.text}`).join("\n");
}

export const lineCount = (text: string) => (text === "" ? 0 : text.replace(/\n$/, "").split("\n").length);

/** Do the two sets hold the same files (names and text)? */
export const sameFiles = (a?: readonly SourceFile[], b?: readonly SourceFile[]) => !!a && !!b && (a === b || filesKey(a) === filesKey(b));
