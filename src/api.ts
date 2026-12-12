import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import type { ExportFormat, FcProject, PrintCut, SourceFile, Support, Zone } from "./types";
import type { PrinterDef } from "./print/printer";
import type { Resin } from "./print/resin";
import { orientOf } from "./printFrame";
import { MESH_HEADER, type MeshBuf } from "./components/viewer/geometry";
import { safeName, type WireProject } from "./project";

export const inTauri = () => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

const PROJECT_FILTER = [{ name: "Frederic Coultier project", extensions: ["fc"] }];

export async function pickProjectToOpen(): Promise<string | null> {
  const p = await open({ multiple: false, directory: false, filters: PROJECT_FILTER });
  return typeof p === "string" ? p : null;
}

export function pickProjectToSave(name: string): Promise<string | null> {
  return save({ defaultPath: `${safeName(name)}.fc`, filters: PROJECT_FILTER });
}

export const openProject = (path: string) => invoke<WireProject>("open_project", { path });

/** Resolves to the path actually written. */
export const saveProject = (path: string, project: WireProject) =>
  invoke<string>("save_project", { path, project });

// --- rendering ---

export interface Diagnostic {
  severity: "error" | "warning";
  message: string;
  line?: number | null;
  column?: number | null;
  /** The project file the message is about. */
  file?: string;
}

/** The mesh one file made, when the project has several. */
export interface PartMesh {
  file: string;
  mesh: MeshBuf;
}

export interface RenderResult {
  /** Shaded mesh (see `shadedMesh`), or null when the model has no geometry. */
  mesh: MeshBuf | null;
  /** Each file's own mesh, in file order, when more than one made geometry (empty otherwise). */
  parts: PartMesh[];
  echoes: string[];
  diagnostics: Diagnostic[];
  ms: number;
}

export class RenderError extends Error {
  constructor(
    message: string,
    readonly line?: number | null,
    readonly column?: number | null,
    readonly file?: string,
  ) {
    super(message);
  }
}

function toRenderError(e: unknown): RenderError {
  if (e && typeof e === "object" && "message" in e) {
    const o = e as { message: unknown; line?: number | null; column?: number | null; file?: string };
    return new RenderError(String(o.message), o.line, o.column, o.file);
  }
  return new RenderError(String(e));
}

/** Reply layout: u32 LE JSON length | JSON (padded to 4 bytes) | indexed mesh. */
export async function renderProject(files: SourceFile[]): Promise<RenderResult> {
  let buf: ArrayBuffer;
  try {
    buf = await invoke<ArrayBuffer>("render_project", { files });
  } catch (e) {
    throw toRenderError(inTauri() ? e : "Rendering needs the desktop app.");
  }
  const jsonLength = new DataView(buf).getUint32(0, true);
  const info = JSON.parse(new TextDecoder().decode(new Uint8Array(buf, 4, jsonLength))) as {
    echoes: string[];
    diagnostics: Diagnostic[];
    ms: number;
    empty: boolean;
    modelLen: number;
    parts: { file: string; len: number }[];
  };
  let at = 4 + jsonLength + info.modelLen;
  const parts = info.parts.map((p) => {
    const part = { file: p.file, mesh: { buf, offset: at, length: p.len } };
    at += p.len;
    return part;
  });
  return {
    mesh: info.empty ? null : { buf, offset: 4 + jsonLength, length: info.modelLen },
    parts,
    echoes: info.echoes,
    diagnostics: info.diagnostics,
    ms: info.ms,
  };
}

// --- export ---

export const EXPORT_FORMATS: { id: ExportFormat; ext: string; label: string }[] = [
  { id: "stl-bin", ext: "stl", label: "STL" },
  { id: "stl-ascii", ext: "stl", label: "STL" },
  { id: "obj", ext: "obj", label: "OBJ" },
  { id: "3mf", ext: "3mf", label: "3MF" },
];

export function pickExportPath(name: string, format: ExportFormat): Promise<string | null> {
  const f = EXPORT_FORMATS.find((x) => x.id === format)!;
  return save({
    defaultPath: `${safeName(name)}.${f.ext}`,
    filters: [{ name: f.label, extensions: [f.ext] }],
  });
}

/** Where a sliced file may go: the printer's own extension (`prz`, `goo`, ...). */
export const sliceExtension = (p: PrinterDef) => p.output || "goo";

/** Asks where to save the chat's raw log (JSON) and writes it there; false when the dialog was cancelled. */
export async function saveRawLog(fileName: string, text: string): Promise<boolean> {
  const path = await save({ defaultPath: fileName, filters: [{ name: "JSON", extensions: ["json"] }] });
  if (!path) return false;
  await invoke<void>("write_text_file", { path, text });
  return true;
}

/** Asks where to save a picture of the viewer (base64 PNG) and writes it there; false when the dialog was cancelled. */
export async function savePicture(fileName: string, png: string): Promise<boolean> {
  const path = await save({ defaultPath: fileName, filters: [{ name: "PNG", extensions: ["png"] }] });
  if (!path) return false;
  await invoke<void>("write_base64_file", { path, data: png });
  return true;
}

export function pickSlicePath(name: string, printer: PrinterDef): Promise<string | null> {
  const ext = sliceExtension(printer);
  return save({ defaultPath: `${safeName(name)}.${ext}`, filters: [{ name: printer.name, extensions: [ext] }] });
}

export interface SprueOpts {
  diameter: number;
  length: number;
  at?: [number, number, number] | null;
}

export interface ExportOptions {
  print?: PrintSpec;
  simplify?: { keepPercent: number; maxVolumeChange: number };
  sprue?: SprueOpts;
  hollow?: { wall: number; drain: number; tilt: number; spin: number; scale: number; mirror: boolean };
  /** Plane cut: one side of the piece is left out. */
  cut?: PrintCut | null;
}

export const exportModel = (files: SourceFile[], path: string, format: ExportFormat, o: ExportOptions = {}) =>
  invoke<void>("export_model", {
    files,
    path,
    format,
    print: o.print ?? null,
    simplify: o.simplify ?? null,
    sprue: o.sprue ?? null,
    hollow: o.hollow ?? null,
    cut: o.cut ?? null,
  });

export interface SliceOptions {
  print: PrintSpec;
  sprue?: SprueOpts;
  hollow?: { wall: number; drain: number };
  printer: PrinterDef;
  resin: Resin;
  overwrite?: boolean;
}

export interface SliceReport {
  path: string;
  extension: string;
  bytes: number;
  contacts: number;
  sprue: boolean;
  hollowed: boolean;
  size: [number, number, number];
  ms: number;
  notes: string[];
}

/** Slices the model with the slicer engine (Encrust) into the printer's file, off the UI thread. */
export const sliceModel = (files: SourceFile[], path: string, o: SliceOptions) =>
  invoke<SliceReport>("slice_model", {
    files,
    path,
    print: o.print,
    sprue: o.sprue ?? null,
    hollow: o.hollow ?? null,
    printer: printerSpec(o.printer),
    resin: o.resin,
    overwrite: o.overwrite ?? true,
  });

// --- analysis ---

export interface MeshStats {
  triangles: number;
  vertices: number;
  volume: number;
  area: number;
  size: [number, number, number];
  shells: number;
  openEdges: number;
  nonManifoldEdges: number;
  windingEdges: number;
  degenerate: number;
}

export interface Finding {
  level: "pass" | "warn" | "fail" | "info";
  code: string;
  detail: string;
  /** Where the problem is, in model coordinates. */
  at?: [number, number, number][];
  /** What was measured at each place in `at` (mm; mm³ for cavities). */
  vals?: number[];
  /** Everything measured, as numbers rather than a sentence. */
  data?: Record<string, unknown>;
}

export interface SimplifyReport {
  before: number;
  after: number;
  accepted: boolean;
  reason: string | null;
  volumeChange: number;
  /** The mesh was open or non-manifold, so it was repaired before being simplified. */
  repaired?: boolean;
}

export interface MeshReport {
  stats: MeshStats;
  findings: Finding[];
  simplify: SimplifyReport | null;
}

/** What the extra checks (ring fit, overhang, sprue) need besides the geometry. */
export interface ExtraChecks {
  notes: string;
  tilt: number;
  spin: number;
  scale: number;
  mirror: boolean;
  cut: PrintCut | null;
  overhangAngle: number;
  sprue?: SprueOpts;
}

/** The extra checks for a project, with the print settings it has now. */
export function extraChecks(p: FcProject): ExtraChecks {
  const pr = p.settings.printing;
  return {
    notes: p.settings.general.notes,
    ...(({ tilt, spin, scale, mirror }) => ({ tilt, spin, scale, mirror }))(orientOf(pr)),
    cut: pr.cut,
    overhangAngle: pr.supports.overhangAngle,
    sprue: pr.sprue ? { diameter: pr.sprueDiameter, length: pr.sprueLength, at: pr.sprueAt } : undefined,
  };
}

export const meshReport = (
  files: SourceFile[],
  simplify?: { keepPercent: number; maxVolumeChange: number },
  checks?: { minWall: number; minGap: number; casting?: boolean },
  extra?: ExtraChecks,
  bed?: [number, number, number],
) => invoke<MeshReport>("mesh_report", { files, simplify: simplify ?? null, checks: checks ?? null, extra: extra ? { ...extra, sprue: extra.sprue ?? null } : null, bed: bed ?? null });

/** Where the mesh is broken, in model coordinates, to draw over it. */
export interface Health {
  open: [[number, number, number], [number, number, number]][];
  nonManifold: [[number, number, number], [number, number, number]][];
  winding: [[number, number, number], [number, number, number]][];
  degenerate: [number, number, number][];
  truncated: boolean;
}

/** What the surface is like at the point of it nearest to `point` (model coordinates). */
export interface SpotProbe {
  surface: [number, number, number];
  offBy: number;
  normal: [number, number, number];
  thickness: number | null;
  incline: number;
}

export const probePoint = (files: SourceFile[], point: [number, number, number], o: { tilt: number; spin: number; mirror: boolean }) =>
  invoke<SpotProbe>("probe_point", { files, point, tilt: o.tilt, xf: { spin: o.spin, mirror: o.mirror } });

export const meshHealth = (files: SourceFile[]) => invoke<Health>("mesh_health", { files });

/** A statement of the source that has a spot on its surface. */
export interface SourceHit {
  /** The project file the statement is in. */
  file: string;
  /** Range in the source, in editor (UTF-16) units. */
  from: number;
  to: number;
  line: number;
  column: number;
  endLine: number;
  text: string;
  depth: number;
  /** Nothing inside it has the spot too: this is where the spot comes from. */
  leaf: boolean;
}

export const locateSource = (files: SourceFile[], point: [number, number, number], tol?: number) =>
  invoke<{ hits: SourceHit[]; truncated: boolean }>("locate_source", { files, point, tol: tol ?? null });

// --- supports ---

export interface PrintParams {
  tilt: number;
  /** Turn about Z, degrees, before the tilt. */
  spin: number;
  scale: number;
  mirror: boolean;
  /** Offset on the plate, mm. */
  place: [number, number];
  /** Build volume of the printer, mm. */
  bed: [number, number, number];
  cut: PrintCut | null;
  lift: number;
  tip: number;
  base: number;
  raft: number;
  raftRadius: number;
  braceGap: number;
  braceRadius: number;
  towerSpan: number;
}

export interface PrintSpec {
  params: PrintParams;
  supports: Support[];
}

/**
 * What the Rust side needs of a project's print settings. With `oriented` false the piece stays as modelled (no tilt, turn,
 * scale, mirror or offset): the layout then only adds the sprue. The cut applies either way.
 */
export function printParams(pr: FcProject["settings"]["printing"], oriented = true): PrintParams {
  const s = pr.supports;
  const o = orientOf(pr, oriented);
  return {
    tilt: o.tilt,
    spin: o.spin,
    scale: o.scale,
    mirror: o.mirror,
    place: [o.place.x, o.place.y],
    bed: pr.printerDef.bed,
    cut: pr.cut,
    lift: s.lift,
    tip: s.tipRadius,
    base: s.baseRadius,
    raft: s.raftThickness,
    raftRadius: s.raftRadius,
    braceGap: s.braceSpacing,
    braceRadius: s.braceRadius,
    towerSpan: s.towerSpan,
  };
}

export interface TiltRow {
  tilt: number;
  overhang: number;
  flat: number;
  size: [number, number, number];
  fits: boolean;
}

export const suggestTilt = (files: SourceFile[], angle: number, print: PrintParams) =>
  invoke<TiltRow[]>("suggest_tilt", { files, min: -60, max: 60, step: 5, angle, print });

export interface Arranged {
  spin: number;
  size: [number, number, number];
  fits: boolean;
  /** Offset that puts the footprint at the plate centre, mm. */
  place: [number, number];
}

/** The best turn about Z (steps of 5 degrees) for the piece, and the offset that centres it. */
export const arrangePrint = (files: SourceFile[], print: PrintParams) => invoke<Arranged>("arrange_print", { files, print });

export interface AutoResult {
  supports: Support[];
  nextId: number;
  stats: { added: number; kept: number; zones: { removed: number; added: number } };
}

/** The printer as the slicer engine takes it: what a sliced layer is centred on, the build volume and the machine profile. */
export const printerSpec = (d: PrinterDef) => ({ id: d.id, name: d.name, plate: d.plate, bed: d.bed, toml: d.toml ?? null, output: d.output ?? null });

/**
 * Places supports with the slicer engine (Encrust): the manual ones stay, the rest is placed under the piece as it
 * stands on the plate. Only a printer with a slicer profile can do it.
 */
export const autoSupports = (
  files: SourceFile[],
  print: PrintParams,
  manual: Support[],
  nextId: number,
  printer: PrinterDef,
  sprue?: SprueOpts,
  zones: Zone[] = [],
) => {
  if (!printer.toml) throw new Error(`${printer.name} has no slicer machine profile, so supports cannot be placed automatically: import one (library) or pick a printer that has one`);
  return invoke<AutoResult>("auto_supports", {
    files,
    print,
    manual,
    nextId,
    engine: { printer: printer.id, plate: printer.plate, sprue: sprue ?? null },
    zones,
  });
};

export interface Island {
  layer: number;
  /** Printed height of the layer, mm. */
  z: number;
  /** Where it is, model frame. */
  at: [number, number, number];
  /** Its area in the print, mm². */
  area: number;
}

export interface LayerReport {
  /** Layers from the plate to the top of the piece (the first ones are empty: the lift). */
  layers: number;
  /** The first layer that has any model in it. */
  first: number;
  height: number;
  /** Cross-section area of each layer, mm² (index = layer). */
  areas: number[];
  /** Pieces that start in mid-air: no model under them and no support tip. */
  islands: Island[];
  /** Closed outline loops of the asked layer, model frame (only when a layer was asked for). */
  outline: [number, number, number][][] | null;
}

/**
 * The piece cut at the heights the printer cuts it: area of every layer, the islands and, with `layer`, that layer's
 * outline. The tips of `supports` hold islands up.
 */
export const layerReport = (files: SourceFile[], print: PrintParams, supports: Support[], height: number, layer?: number) =>
  invoke<LayerReport>("layer_report", { files, print, supports, height, layer: layer ?? null });

/** One unit test of a part, as it ran. */
export interface TestResult {
  file: string;
  name: string;
  ok: boolean;
  error?: string;
  line?: number;
  ms: number;
}

export interface TestReport {
  tests: TestResult[];
  logs: string[];
  ms: number;
  /** Why the run ended before every test ran ("stopped", a time limit), if it did. */
  cutShort: string | null;
}

/** The tests a test file registers (an unreadable file gives its error instead). */
export interface TestListing {
  file: string;
  names: string[];
  error?: string;
  line?: number;
}

/** The tests each test file (`NAME.test.<ending>`) has, without running them. */
export const listTests = (files: SourceFile[]) => invoke<TestListing[]>("list_tests", { files });

/** Runs the unit tests of the parts: all, those of one file, or one test. */
export const runTests = (files: SourceFile[], file?: string, name?: string, timeoutSecs?: number) =>
  invoke<TestReport>("run_tests", { files, file: file ?? null, name: name ?? null, timeoutSecs: timeoutSecs ?? null });

/** Stops the tests that are running. */
export const stopTests = () => invoke<void>("stop_tests");

export interface PrintLayout {
  /** Identifies the model and sprue, so the backend can skip them when unchanged. */
  key: string;
  model: MeshBuf;
  /** Supports and raft, null when there are none. */
  supports: MeshBuf | null;
  /** The casting sprue, null when off or no spot was found. */
  sprue: MeshBuf | null;
  /** Where the sprue sits, in model coordinates (the manual spot or the automatic pick). */
  sprueAt: [number, number, number] | null;
  size: [number, number, number];
  fits: boolean;
  /** Lift applied to the tilted model, to map clicks back to model coordinates. */
  zoff: number;
  /** Tilt (degrees about X) the model was printed at in this layout. */
  tilt: number;
  /** The rest of the orientation (turn about Z, scale, mirror, offset on the plate) it was printed with. */
  spin: number;
  scale: number;
  mirror: boolean;
  place: [number, number];
}

/**
 * Reply layout: u32 LE JSON length | JSON (padded to 4 bytes) | model mesh | supports mesh | sprue mesh.
 * Given the previous layout, the backend skips the model and sprue when nothing they depend on changed
 * (only supports did); the previous `model` and `sprue` objects are then reused as they are, which also
 * lets the viewer keep the model it already built.
 */
export async function printLayout(
  files: SourceFile[],
  print: PrintParams,
  supports: Support[],
  sprue?: SprueOpts,
  prev?: PrintLayout | null,
): Promise<PrintLayout> {
  const have = prev ? { key: prev.key, zoff: prev.zoff } : null;
  const buf = await invoke<ArrayBuffer>("print_layout", { files, print, supports, sprue: sprue ?? null, have });
  const n = new DataView(buf).getUint32(0, true);
  const info = JSON.parse(new TextDecoder().decode(new Uint8Array(buf, 4, n))) as {
    key: string;
    supportsLen: number;
    // absent when the previous model and sprue are still valid
    size?: [number, number, number];
    fits?: boolean;
    modelLen?: number;
    zoff?: number;
    sprueAt?: [number, number, number] | null;
  };
  const start = 4 + n;
  const modelLen = info.modelLen ?? 0;
  const supStart = start + modelLen;
  const sprueStart = supStart + info.supportsLen;
  const supports_ = info.supportsLen > MESH_HEADER ? { buf, offset: supStart, length: info.supportsLen } : null;
  if (prev && info.modelLen === undefined) return { ...prev, supports: supports_ };
  return {
    key: info.key,
    model: { buf, offset: start, length: modelLen },
    supports: supports_,
    sprue: buf.byteLength - sprueStart > MESH_HEADER ? { buf, offset: sprueStart, length: buf.byteLength - sprueStart } : null,
    size: info.size as [number, number, number],
    fits: info.fits as boolean,
    zoff: info.zoff as number,
    tilt: print.tilt,
    spin: print.spin,
    scale: print.scale,
    mirror: print.mirror,
    place: print.place,
    sprueAt: info.sprueAt ?? null,
  };
}

/** False when the installation is managed by a package manager (a Linux .deb or .rpm). */
export const canSelfUpdate = () => invoke<boolean>("can_self_update");

// --- imported meshes ---

/** An STL copied into the project; the model reaches it with `import("name")`. */
export interface AssetInfo {
  name: string;
  bytes: number;
  triangles: number;
  /** `[min, max]` corners in the file's own units. */
  bounds: [[number, number, number], [number, number, number]] | null;
  /** Present when the file was open or non-manifold and was repaired on import. */
  repair?: RepairReport;
}

export interface RepairCounts {
  openEdges: number;
  nonManifoldEdges: number;
  windingEdges: number;
}

export interface RepairReport {
  before: RepairCounts;
  after: RepairCounts;
  duplicatesRemoved: number;
  nonManifoldRemoved: number;
  flipped: number;
  holesFilled: number;
  holeTriangles: number;
  inverted: boolean;
}

export async function pickMeshToImport(): Promise<string | null> {
  const p = await open({ multiple: false, directory: false, filters: [{ name: "STL mesh", extensions: ["stl"] }] });
  return typeof p === "string" ? p : null;
}

export const importMesh = (path: string) => invoke<AssetInfo>("import_mesh", { path });
export const listAssets = () => invoke<AssetInfo[]>("list_assets");
/** The STL bytes of an imported mesh, as stored in the project. */
export const readAsset = (name: string) => invoke<ArrayBuffer>("read_asset", { name });
/** Replaces an imported mesh with a sculpted version (binary STL). The body goes raw, not through JSON. */
export const writeAsset = (name: string, stl: Uint8Array) =>
  invoke<AssetInfo>("write_asset", stl, { headers: { "x-asset-name": encodeURIComponent(name) } });
export const removeAsset = (name: string) => invoke<boolean>("remove_asset", { name });
/** A new project starts with no imported meshes. */
export const clearAssets = () => invoke<void>("clear_assets");
