import type { SourceFile } from "./types";

/** The engines that turn a source file into geometry, told apart by the ending of the file name. */
export interface SourceEngine {
  id: "scad" | "manifold" | "occt" | "truck" | "sculta" | "brepkit" | "freecad" | "blender" | "rhino";
  /** File name ending, with the dot. */
  ext: string;
  label: string;
}

export const ENGINES: SourceEngine[] = [
  { id: "scad", ext: ".scad", label: "OpenSCAD" },
  {
    id: "manifold",
    ext: ".manifold.js",
    label: "Manifold (JavaScript)"
  },
  {
    id: "occt",
    ext: ".occt.js",
    label: "OpenCASCADE (JavaScript)"
  },
  {
    id: "truck",
    ext: ".truck.js",
    label: "monstertruck (JavaScript)"
  },
  {
    id: "sculta",
    ext: ".sculta",
    label: "Sculta (Sculta-Pipe)"
  },
  {
    id: "brepkit",
    ext: ".brepkit.js",
    label: "brepkit (JavaScript)"
  },
  {
    id: "freecad",
    ext: ".freecad.py",
    label: "FreeCAD (Python)"
  },
  {
    id: "blender",
    ext: ".blender.py",
    label: "Blender (Python)"
  },
  {
    id: "rhino",
    ext: ".rhino.py",
    label: "Rhino (Python)"
  },
];

export function engineOf(name: string): SourceEngine | undefined {
  const lower = name.toLowerCase();
  return ENGINES.filter((e) => lower.endsWith(e.ext) && lower.length > e.ext.length).sort((a, b) => b.ext.length - a.ext.length)[0];
}

const TEST_MARK = ".test";

/** Is it a unit test of a part (`ring.test.manifold.js` tests `ring.manifold.js`)? A test file makes no part: it only runs in the Tests tab. */
export function isTestFile(name: string): boolean {
  return testSubject(name) !== undefined;
}

/** The file a test file tests (`ring.test.scad` -> `ring.scad`), or undefined when it is not a test file. */
export function testSubject(name: string): string | undefined {
  const e = engineOf(name);
  if (!e) return undefined;
  const cut = name.length - e.ext.length;
  if (cut <= TEST_MARK.length || name.slice(cut - TEST_MARK.length, cut).toLowerCase() !== TEST_MARK) return undefined;
  return name.slice(0, cut - TEST_MARK.length) + name.slice(cut);
}

/** The name a test of `name` gets (`ring.scad` -> `ring.test.scad`). */
export function testNameOf(name: string): string | undefined {
  const e = engineOf(name);
  if (!e || isTestFile(name)) return undefined;
  const cut = name.length - e.ext.length;
  return `${name.slice(0, cut)}${TEST_MARK}${name.slice(cut)}`;
}

/** The text a new test of `subject` starts with. */
export function testTemplate(subject: string): string {
  if (engineOf(subject)?.id === "scad") {
    return `include <${subject}>\n\n// Every assert() must hold. Variables of ${subject} can be checked here.\nassert(true, "replace this with a check");\n`;
  }
  return `test("is a closed solid", () => {\n  const m = build(); // measures ${subject}: volume, area, size, min, max, shells, genus, watertight...\n  expect(m.watertight).toBe(true);\n  expect(m.shells).toBe(1);\n});\n`;
}

/** The files that make the model: an engine, not a test. */
export const modelFiles = (files: readonly SourceFile[]) => files.filter((f) => engineOf(f.name) && !isTestFile(f.name));

export const testFiles = (files: readonly SourceFile[]) => files.filter((f) => isTestFile(f.name));

/** The editor language of a file: `scad`, `js`, `py`, `sculta` or plain text. */
export function languageOf(name: string): "scad" | "js" | "py" | "sculta" | "text" {
  const e = engineOf(name);
  if (e && e.ext.endsWith(".py")) return "py";
  if (e && e.id === "sculta") return "sculta";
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
export const mainFile = (files: readonly SourceFile[]) => files.find((f) => engineOf(f.name) && !isTestFile(f.name))?.name ?? files[0]?.name;

/** The OpenSCAD file new OpenSCAD code goes into (made if the project has none). */
export function withScad(files: SourceFile[], change: (text: string) => string): SourceFile[] {
  const target = files.find((f) => engineOf(f.name)?.id === "scad" && !isTestFile(f.name));
  if (target) return withText(files, target.name, change(target.text));
  return [...files, { name: uniqueName(files, "model.scad"), text: change("") }];
}

const keys = new WeakMap<readonly SourceFile[], string>();
const fullKeys = new WeakMap<readonly SourceFile[], string>();
/** One string that is equal for equal models (used to tell a fresh render from a stale one): test files are left out, editing one never rebuilds the model. */
export function filesKey(files: readonly SourceFile[]): string {
  let k = keys.get(files);
  if (k === undefined) {
    k = files.filter((f) => !isTestFile(f.name)).map((f) => `${f.name}\0${f.text}`).join("\0\0");
    keys.set(files, k);
  }
  return k;
}

/** Like [`filesKey`] but with the test files too: equal only when nothing at all differs (history, unsaved changes). */
export function fullKey(files: readonly SourceFile[]): string {
  let k = fullKeys.get(files);
  if (k === undefined) {
    k = files.map((f) => `${f.name}\0${f.text}`).join("\0\0");
    fullKeys.set(files, k);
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

/** Whether the source names the asset in quotes: that is what makes a file use it (`import("a.stl")`, `importStl('a.stl')`). */
export const mentionsAsset = (source: string, asset: string) => ['"', "'", "`"].some((q) => source.includes(`${q}${asset}${q}`));

/** Can a file of this name use imported meshes? OpenSCAD can (`import`), so can Manifold (`importStl`); the B-rep kernels cannot sew a mesh into a solid. */
export function canUseAssets(name: string): boolean {
  const id = engineOf(name)?.id;
  return (id === "scad" || id === "manifold") && !isTestFile(name);
}

const meshVar = (asset: string) => {
  const base = asset.replace(/\.stl$/i, "").replace(/[^A-Za-z0-9_$]+/g, "_");
  return `${/^\d/.test(base) ? "_" : ""}${base}_mesh`;
};

/**
 * The source with the line that brings the asset in added at the top (once) or removed. OpenSCAD gets `import(...)`;
 * a JavaScript file gets `return importStl(...)` when it has no code yet, else `const x_mesh = importStl(...)` to combine
 * (a `return` at the top would cut the rest off).
 */
export function withAssetLine(source: string, file: string, asset: string, on: boolean): string {
  const scad = `import("${asset}");`;
  const ret = `return importStl('${asset}');`;
  const decl = `const ${meshVar(asset)} = importStl('${asset}');`;
  const lines = source.split("\n");
  const at = lines.findIndex((x) => [scad, ret, decl].includes(x.trim()));
  if (!on) {
    if (at < 0) return source;
    lines.splice(at, 1);
    return lines.join("\n");
  }
  if (mentionsAsset(source, asset)) return source;
  const line = engineOf(file)?.id === "scad" ? scad : source.trim() ? decl : ret;
  return source.trim() ? `${line}\n${source}` : `${line}\n`;
}

/** Colours of the parts after the first (which takes the metal colour), in file order. */
export const PART_COLORS = ["#c8ccd2", "#d99a82", "#5ec4d4", "#c45ed4", "#7ed45e", "#e0c35a"];

/** The colour of the part a file makes: the files that have an engine and some code count, the first is the metal. */
export function partColor(files: readonly SourceFile[], name: string, metalColor: string): string | null {
  const parts = files.filter((f) => engineOf(f.name) && !isTestFile(f.name) && f.text.trim());
  const i = parts.findIndex((f) => f.name === name);
  if (i < 0) return null;
  return i === 0 ? metalColor : PART_COLORS[(i - 1) % PART_COLORS.length];
}
