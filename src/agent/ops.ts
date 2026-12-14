import {
  arrangePrint,
  autoSupports,
  exportModel,
  extraChecks,
  layerReport,
  listTests,
  locateSource,
  meshHealth,
  meshReport,
  printLayout,
  probePoint,
  renderProject,
  runTests,
  printParams,
  suggestTilt,
  type PrintLayout,
} from "../api";
import type { RenderState } from "../components/PreviewPane";
import { MESH_HEADER, type MeshBuf } from "../components/viewer/geometry";
import type { CaptureOptions, Pin } from "../components/viewer/Viewer";
import type { ViewerApi } from "../components/viewer/viewerApi";
import { DENSITY } from "../materials";
import type { ExportFormat, FcProject, Support, Zone } from "../types";
import { DEFAULT_SETTINGS } from "../defaults";
import { restoreSnapshot, withSnapshot } from "../history";
import { engineOf, fullKey, isTestFile, testNameOf, lineCount, mainFile, nameProblem, sameFiles, withText } from "../files";
import { applyPatch, describeSettings } from "./settingsPatch";
import { chimeOn, playChime } from "../chime";
import { orientOf, upOf } from "../printFrame";
import { getLibrary, importUrl, removePrinter, removeResin } from "../print/library";
import { resinMissing } from "../print/resin";
import { sliceProject } from "../slice";

/** What the agent's operations need from the running app. Every getter returns the latest value. */
export interface AgentApi {
  project(): FcProject | null;
  path(): string | null;
  docName(): string;
  dirty(): boolean;
  /** Bumped on every change of the source. */
  rev(): number;
  render(): RenderState;
  layout(): PrintLayout | null;
  /** True while the print layout is being recomputed. */
  layoutPending(): boolean;
  printView(): boolean;
  setPrintView(v: boolean): void;
  viewer(): ViewerApi | null;
  edit(fn: (p: FcProject) => FcProject): void;
  /** Replaces the open project as a whole (not an edit of the source, so no "before agent" snapshot). */
  replace(next: FcProject): void;
  save(): Promise<boolean>;
  /** Replaces the open project with a new empty one (or the sample ring). */
  newProject(sample: boolean): void;
  /** Opens a .fc file, replacing the open project. Rejects with the reason if it can't. */
  openFile(path: string): Promise<void>;
  /** Saves to `path` (Save As) and makes it the project's file. Resolves to the path written. */
  saveTo(path: string): Promise<string>;
  /** An imported mesh was changed behind the app's back (by a command): re-render and mark the project changed. */
  assetsChanged(): void;
}

type Args = Record<string, any>;

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const frame = () => new Promise<void>((r) => requestAnimationFrame(() => r()));

/** New and Open replace the project: never silently throw the user's unsaved work away. */
function requireDiscard(api: AgentApi, discard: unknown) {
  if (api.project() && api.dirty() && !discard) {
    throw new Error("The open project has unsaved changes. Save it with save-project, or add --discard to throw them away.");
  }
}

function open(api: AgentApi): FcProject {
  const p = api.project();
  if (!p) throw new Error("No project is open in the app. Ask the user to open or create one.");
  return p;
}

const num = (v: unknown, name: string): number => {
  if (typeof v !== "number" || !Number.isFinite(v)) throw new Error(`${name} must be a number`);
  return v;
};

// --- render state ---

/** Triangle count and bounding-box size of a preview mesh (see `shadedMesh`). */
function meshInfo(m: MeshBuf | null): { triangles: number; size: [number, number, number] | null } {
  if (!m || m.length <= MESH_HEADER) return { triangles: 0, size: null };
  const [nv, nt] = new Uint32Array(m.buf, m.offset, 2);
  if (!nt) return { triangles: 0, size: null };
  const p = new Float32Array(m.buf, m.offset + MESH_HEADER, nv * 3);
  const lo = [Infinity, Infinity, Infinity];
  const hi = [-Infinity, -Infinity, -Infinity];
  for (let i = 0; i < p.length; i++) {
    const a = i % 3;
    if (p[i] < lo[a]) lo[a] = p[i];
    if (p[i] > hi[a]) hi[a] = p[i];
  }
  return { triangles: nt, size: [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]] };
}

function renderReply(r: RenderState, status: string) {
  const { triangles, size } = meshInfo(r.mesh);
  return {
    status,
    ms: r.ms ?? null,
    triangles,
    size,
    error: r.status === "error" && r.error ? { message: r.error.message, line: r.error.line ?? null, column: r.error.column ?? null, file: r.error.file ?? null } : null,
    diagnostics: r.diagnostics,
    echoes: r.echoes,
  };
}

/** Resolves once the preview shows the current source (rendered or failed), or on timeout. */
async function waitRender(api: AgentApi, timeoutMs: number) {
  const t0 = performance.now();
  for (;;) {
    const p = open(api);
    const r = api.render();
    const current = sameFiles(r.files, p.files) && (r.status === "ok" || r.status === "error");
    if (current) return renderReply(r, r.status);
    if (performance.now() - t0 >= timeoutMs) return renderReply(r, timeoutMs > 0 ? "timeout" : sameFiles(r.files, p.files) ? r.status : "stale");
    await sleep(40);
  }
}

/** Waits for the render and the print layout to catch up with the latest change. */
async function settle(api: AgentApi, timeoutMs = 20000) {
  await frame();
  await frame(); // React has committed the change and started the effects
  const t0 = performance.now();
  await waitRender(api, timeoutMs);
  await frame();
  await frame(); // the layout effect starts once the render result is in
  while (api.layoutPending() && performance.now() - t0 < timeoutMs) await sleep(40);
}

// --- print layout, computed the same way the preview does it ---

function layoutInputs(p: FcProject) {
  const pr = p.settings.printing;
  const sup = pr.supports;
  const params = printParams(pr);
  const sprue = pr.sprue ? { diameter: pr.sprueDiameter, length: pr.sprueLength, at: pr.sprueAt } : undefined;
  return { params, supports: sup.enabled ? p.supports.list : [], sprue };
}

async function freshLayout(p: FcProject): Promise<PrintLayout> {
  const { params, supports, sprue } = layoutInputs(p);
  return printLayout(p.files, params, supports, sprue);
}

function setZones(api: AgentApi, fn: (zs: Zone[]) => Zone[]) {
  api.edit((q) => ({ ...q, settings: { ...q.settings, printing: { ...q.settings.printing, zones: fn(q.settings.printing.zones) } } }));
}

function supportSummary(p: FcProject) {
  const list = p.supports.list;
  const auto = list.filter((s) => s.source === "auto").length;
  return { total: list.length, auto, manual: list.length - auto };
}

/** The file an operation is about: the one named, else the first that makes geometry. */
function pickFile(p: FcProject, name: unknown, required = false): string {
  if (name === undefined || name === null || name === "") {
    if (required) throw new Error("give the file name; see `src ls`");
    return mainFile(p.files) ?? p.files[0].name;
  }
  const n = String(name);
  if (!p.files.some((f) => f.name === n)) throw new Error(`no file named ${n}; the files are: ${p.files.map((f) => f.name).join(", ")}`);
  return n;
}

// --- operations ---

type Handler = (api: AgentApi, a: Args) => Promise<unknown> | unknown;

const OPS: Record<string, Handler> = {
  "assets.changed": async (api) => {
    open(api);
    const before = api.render();
    api.assetsChanged();
    // the render result is a new object once the re-render (which starts after a short delay) is in
    const t0 = performance.now();
    while (api.render() === before && performance.now() - t0 < 20000) await sleep(40);
    return waitRender(api, 20000);
  },

  "app.chime": () => ({ played: chimeOn() && (playChime(), true) }),

  "project.info": (api) => {
    const p = api.project();
    if (!p) return { open: false };
    const pr = p.settings.printing;
    const r = api.render();
    return {
      open: true,
      name: api.docName(),
      path: api.path(),
      unsavedChanges: api.dirty(),
      units: p.settings.general.units,
      sourceLines: p.files.reduce((n, f) => n + lineCount(f.text), 0),
      files: p.files.map((f) => ({ name: f.name, lines: lineCount(f.text), engine: engineOf(f.name)?.label ?? null })),
      preview: sameFiles(r.files, p.files) ? r.status : r.status === "idle" ? "idle" : "rendering",
      material: p.settings.material,
      supports: { enabled: pr.supports.enabled, ...supportSummary(p), tilt: pr.tilt },
      zones: { block: pr.zones.filter((z) => z.kind === "block").length, force: pr.zones.filter((z) => z.kind === "force").length },
      printer: { id: pr.printerDef.id, name: pr.printerDef.name, bed: pr.printerDef.bed },
      resin: pr.resin.name || null,
      orientation: { spin: pr.spin, scale: pr.scale, mirror: pr.mirror, place: pr.place, cut: pr.cut },
      sprue: { enabled: pr.sprue, diameter: pr.sprueDiameter, length: pr.sprueLength, at: pr.sprueAt },
      hollow: pr.hollow,
      notes: p.settings.general.notes,
    };
  },

  "project.new": (api, a) => {
    requireDiscard(api, a.discard);
    api.newProject(!!a.sample);
    return { created: true, sample: !!a.sample };
  },

  "project.open": async (api, a) => {
    if (typeof a.path !== "string") throw new Error("path must be text");
    requireDiscard(api, a.discard);
    await api.openFile(a.path);
    return { path: a.path };
  },

  "project.save": async (api, a) => {
    open(api);
    if (typeof a.path === "string") return { path: await api.saveTo(a.path) };
    const path = api.path();
    if (!path) throw new Error("This project has never been saved. The user has to choose a file name first (File → Save).");
    if (!(await api.save())) throw new Error("Saving failed.");
    return { path };
  },

  "history.list": (api) => ({
    list: [...open(api).history].reverse().map((s) => ({ id: s.id, time: new Date(s.time).toLocaleString(), kind: s.kind, label: s.label })),
  }),

  "history.snapshot": (api, a) => {
    const p = open(api);
    const next = withSnapshot(p, "manual", typeof a.label === "string" ? a.label.trim() : "");
    api.replace(next);
    return { id: next.history[next.history.length - 1].id };
  },

  "history.restore": async (api, a) => {
    const p = open(api);
    const snap = p.history.find((s) => s.id === a.id);
    if (!snap) throw new Error(`no snapshot ${String(a.id)}; see history`);
    const next = restoreSnapshot(p, snap.id);
    if (!next) throw new Error("could not restore");
    api.replace(next);
    await settle(api);
    return { restored: snap.label || snap.id, undo: next.history[next.history.length - 1].id };
  },

  "source.get": (api, a) => {
    const p = open(api);
    const name = pickFile(p, a.file);
    return { file: name, source: p.files.find((f) => f.name === name)!.text, rev: api.rev() };
  },

  "source.set": (api, a) => {
    const p = open(api);
    if (typeof a.source !== "string") throw new Error("source must be text");
    if (a.expectRev !== undefined && a.expectRev !== api.rev()) throw new Error("conflict: the source changed since it was read");
    const name = pickFile(p, a.file);
    if (a.source !== p.files.find((f) => f.name === name)!.text) api.edit((q) => ({ ...q, files: withText(q.files, name, a.source) }));
    return { rev: api.rev() };
  },

  "files.list": (api) => {
    const p = open(api);
    return p.files.map((f) => ({ name: f.name, lines: lineCount(f.text), engine: engineOf(f.name)?.label ?? null }));
  },

  "files.add": (api, a) => {
    const p = open(api);
    const name = String(a.name ?? "").trim();
    const problem = nameProblem(p.files, name);
    if (problem === "exists") throw new Error(`a file named ${name} exists already`);
    if (problem) throw new Error(`${JSON.stringify(name)} is not a usable file name`);
    const text = typeof a.text === "string" ? a.text : "";
    api.edit((q) => ({ ...q, files: [...q.files, { name, text }] }));
    return { name, engine: engineOf(name)?.label ?? null, rev: api.rev() };
  },

  "files.remove": (api, a) => {
    const p = open(api);
    const name = pickFile(p, a.name, true);
    if (p.files.length < 2) throw new Error("a project needs at least one file");
    api.edit((q) => ({ ...q, files: q.files.filter((f) => f.name !== name) }));
    return { removed: name, rev: api.rev() };
  },

  "files.rename": (api, a) => {
    const p = open(api);
    const from = pickFile(p, a.from, true);
    const to = String(a.to ?? "").trim();
    const problem = nameProblem(p.files, to, from);
    if (problem === "exists") throw new Error(`a file named ${to} exists already`);
    if (problem) throw new Error(`${JSON.stringify(to)} is not a usable file name`);
    api.edit((q) => ({ ...q, files: q.files.map((f) => (f.name === from ? { ...f, name: to } : f)) }));
    return { from, to, rev: api.rev() };
  },

  "render.wait": (api, a) => waitRender(api, Math.max(0, Math.min(Number(a.timeoutMs) || 0, 120000))),

  // the printer's machine profile is a page of TOML: its size says enough
  "settings.get": (api) => {
    const s = open(api).settings;
    const d = s.printing.printerDef;
    return { ...s, printing: { ...s.printing, printerDef: { ...d, toml: d.toml ? `(${d.toml.length} characters of machine profile)` : undefined } } };
  },

  // works without a project: the rows then show the defaults
  "settings.schema": (api) => describeSettings(api.project()?.settings ?? DEFAULT_SETTINGS),

  "settings.patch": async (api, a) => {
    const p = open(api);
    const { next, changed } = applyPatch(p.settings, a.patch);
    if (changed.length) {
      api.edit((q) => ({ ...q, settings: next }));
      await settle(api);
    }
    return { changed, settings: next };
  },

  "analysis.report": async (api, a) => {
    const p = open(api);
    const s = p.settings;
    const report = await meshReport(
      p.files,
      a.simplifyPreview ? { keepPercent: s.optimization.keepPercent, maxVolumeChange: s.optimization.maxVolumeChange } : undefined,
      a.deepChecks ? { minWall: s.printing.minWall, minGap: 0.3, casting: s.material.process === "casting" } : undefined,
      extraChecks(p),
    );
    return {
      units: "mm, mm², mm³", // the numbers are always millimetres; `userUnits` is what the user reads
      userUnits: s.general.units,
      ...report,
      metalGrams: +((report.stats.volume / 1000) * DENSITY[s.material.metal]).toFixed(3),
      metal: s.material.metal,
    };
  },

  "analysis.locate": async (api, a) => {
    const p = open(api);
    if (!Array.isArray(a.point) || a.point.length !== 3) throw new Error("point must be [x, y, z]");
    const point = a.point.map((v: unknown, i: number) => num(v, ["x", "y", "z"][i])) as [number, number, number];
    const r = await locateSource(p.files, point, a.tol === undefined ? undefined : num(a.tol, "tol"));
    return r;
  },

  "analysis.probe": async (api, a) => {
    const p = open(api);
    if (!Array.isArray(a.point) || a.point.length !== 3) throw new Error("point must be [x, y, z]");
    const point = a.point.map((v: unknown, i: number) => num(v, ["x", "y", "z"][i])) as [number, number, number];
    const pr = p.settings.printing;
    const { tilt, spin, mirror } = orientOf(pr);
    return probePoint(p.files, point, { tilt, spin, mirror });
  },

  "analysis.tilt": async (api) => {
    const p = open(api);
    const pr = p.settings.printing;
    const rows = await suggestTilt(p.files, pr.supports.overhangAngle, printParams(pr));
    return { current: p.settings.printing.tilt, best: rows[0] ?? null, rows };
  },

  "library.ls": (api) => {
    const lib = getLibrary();
    const cur = api.project()?.settings.printing;
    return {
      printers: lib.printers.map((x) => ({ id: x.id, name: x.name, bed: x.bed, plate: x.plate, output: x.output ?? null, sliceable: !!x.toml, source: x.source ?? null, inProject: x.id === cur?.printerDef.id })),
      resins: lib.resins.map((x) => ({ ...x, inProject: x.name === cur?.resin.name })),
      projectResinMissing: cur ? resinMissing(cur.resin) : [],
    };
  },

  // the only thing here that goes to the network, and only for the URL the user asked for
  "library.add": async (_api, a) => {
    if (typeof a.url !== "string" || !a.url) throw new Error("give one https URL of a printer or resin settings file");
    return { imported: await importUrl(a.url) };
  },

  "library.rm": (_api, a) => {
    const ids: string[] = Array.isArray(a.ids) ? a.ids.map(String) : [];
    if (!ids.length) throw new Error("give printer ids or resin names (`library ls`)");
    const lib = getLibrary();
    const gone: string[] = [];
    for (const id of ids) {
      if (lib.printers.some((x) => x.id === id)) (removePrinter(id), gone.push(id));
      else if (lib.resins.some((x) => x.name === id)) (removeResin(id), gone.push(id));
    }
    if (!gone.length) throw new Error("nothing by that id or name; see `library ls`");
    return { removed: gone, projectKeepsItsCopy: true };
  },

  "print.place": async (api, a) => {
    const p = open(api);
    const cur = p.settings.printing.place;
    if (a.x !== undefined || a.y !== undefined || a.reset) {
      const next = a.reset ? { x: 0, y: 0 } : { x: a.x === undefined ? cur.x : num(a.x, "x"), y: a.y === undefined ? cur.y : num(a.y, "y") };
      api.edit((q) => ({ ...q, settings: { ...q.settings, printing: { ...q.settings.printing, place: next } } }));
      await settle(api);
      return { place: next, changed: true };
    }
    return { place: cur, changed: false };
  },

  "print.arrange": async (api) => {
    const p = open(api);
    const pr = p.settings.printing;
    const r = await arrangePrint(p.files, printParams(pr));
    const place = { x: +r.place[0].toFixed(3), y: +r.place[1].toFixed(3) };
    api.edit((q) => ({ ...q, settings: { ...q.settings, printing: { ...q.settings.printing, spin: r.spin, place } } }));
    await settle(api);
    return { spin: r.spin, place, size: r.size, fits: r.fits, printer: pr.printerDef.name };
  },

  "print.cut": async (api, a) => {
    const p = open(api);
    const cur = p.settings.printing.cut;
    const set = (cut: FcProject["settings"]["printing"]["cut"]) => {
      api.edit((q) => ({ ...q, settings: { ...q.settings, printing: { ...q.settings.printing, cut } } }));
      return settle(api);
    };
    if (a.off) {
      await set(null);
      return { cut: null, changed: cur !== null };
    }
    if (a.axis !== undefined || a.at !== undefined || a.keep !== undefined) {
      const axis = String(a.axis ?? cur?.axis ?? "z").toLowerCase();
      const keep = String(a.keep ?? cur?.keep ?? "high").toLowerCase();
      if (axis !== "x" && axis !== "y" && axis !== "z") throw new Error("axis is x, y or z");
      if (keep !== "low" && keep !== "high") throw new Error("keep is low or high");
      const at = a.at === undefined ? cur?.at : num(a.at, "at");
      if (at === undefined) throw new Error("give the position of the plane on that axis (mm, model coordinates)");
      const next = { axis, at, keep } as NonNullable<typeof cur>;
      // the Rust side refuses a plane that leaves nothing of the piece, and a piece that is not a closed solid
      await arrangePrint(p.files, { ...printParams(p.settings.printing), cut: next });
      await set(next);
      return { cut: next, changed: true };
    }
    return { cut: cur, changed: false };
  },

  "supports.get": async (api) => {
    const p = open(api);
    const pr = p.settings.printing;
    const lay = await freshLayout(p);
    return {
      enabled: pr.supports.enabled,
      tilt: pr.tilt,
      ...supportSummary(p),
      nextId: p.supports.nextId,
      list: p.supports.list,
      printer: pr.printer,
      printedSize: lay.size,
      fitsPrinter: lay.fits,
    };
  },

  "supports.auto": async (api) => {
    const p = open(api);
    const pr = p.settings.printing;
    if (!pr.supports.enabled) {
      throw new Error('Supports are turned off. Enable them first with settings_update {"printing": {"supports": {"enabled": true}}}.');
    }
    const manual = p.supports.list.filter((s) => s.source === "manual");
    const sprue = pr.sprue ? { diameter: pr.sprueDiameter, length: pr.sprueLength, at: pr.sprueAt } : undefined;
    const r = await autoSupports(p.files, printParams(pr), manual, p.supports.nextId, pr.printerDef, sprue, pr.zones);
    api.edit((q) => ({ ...q, supports: { list: r.supports, nextId: r.nextId } }));
    await settle(api);
    return { ...r.stats, kept: manual.length, total: r.supports.length, zones: { count: pr.zones.length, ...r.stats.zones } };
  },

  "zones.get": (api) => ({ list: open(api).settings.printing.zones }),

  "zones.add": async (api, a) => {
    const p = open(api);
    const kind = a.kind;
    if (kind !== "block" && kind !== "force") throw new Error("kind is block or force");
    if (!Array.isArray(a.points) || a.points.length === 0) throw new Error("points must be a non-empty list");
    const r = a.radius === undefined ? 1.5 : num(a.radius, "radius");
    if (!(r > 0)) throw new Error("radius must be above 0");
    let id = p.settings.printing.zones.reduce((m, z) => Math.max(m, z.id), 0) + 1;
    const added: Zone[] = a.points.map((pt: Args) => ({ id: id++, x: num(pt.x, "x"), y: num(pt.y, "y"), z: num(pt.z, "z"), r, kind }));
    setZones(api, (zs) => [...zs, ...added]);
    await settle(api);
    return { added: added.map((z) => z.id), total: p.settings.printing.zones.length + added.length };
  },

  "zones.remove": async (api, a) => {
    const p = open(api);
    const have = p.settings.printing.zones;
    const ids: number[] = Array.isArray(a.ids) ? a.ids : [];
    if (!a.all && ids.length === 0) throw new Error("give zone ids or all");
    const missing = ids.filter((i) => !have.some((z) => z.id === i));
    if (missing.length) throw new Error(`no zone with id ${missing.join(", ")}`);
    const gone = (z: Zone) => !!a.all || ids.includes(z.id);
    const n = have.filter(gone).length;
    if (n) {
      setZones(api, (zs) => zs.filter((z) => !gone(z)));
      await settle(api);
    }
    return { removed: n, remaining: have.length - n };
  },

  "tests.run": async (api, a) => {
    const p = open(api);
    const file = a.file === undefined ? undefined : String(a.file);
    if (file !== undefined && !p.files.some((f) => f.name === file)) throw new Error(`no file named ${file}; the files are: ${p.files.map((f) => f.name).join(", ")}`);
    if (file !== undefined && !isTestFile(file)) throw new Error(`${file} is not a test file: tests are named after the part they test, like ${testNameOf(file) ?? "ring.test.scad"}`);
    const timeout = a.timeout === undefined ? undefined : num(a.timeout, "timeout");
    const listing = await listTests(p.files);
    if (a.name !== undefined && !listing.some((l) => (file === undefined || l.file === file) && l.names.includes(String(a.name)))) {
      throw new Error(`no test named "${String(a.name)}"; ${listing.length ? `the tests are: ${listing.flatMap((l) => l.names.map((n) => `${l.file} > ${n}`)).join("; ")}` : "there are no test files (NAME.test.<ending>)"}`);
    }
    const report = await runTests(p.files, file, a.name === undefined ? undefined : String(a.name), timeout);
    return { ...report, files: listing.map((l) => ({ file: l.file, tests: l.names.length })) };
  },

  "print.layers": async (api, a) => {
    const p = open(api);
    const pr = p.settings.printing;
    const height = pr.resin.layerHeight;
    if (!(height > 0)) throw new Error("the resin has no layer height: pick one (`set printing.resin.preset=NAME`, see `library ls`)");
    const { params, supports } = layoutInputs(p);
    const layer = a.layer === undefined ? undefined : num(a.layer, "layer");
    if (layer !== undefined && (!Number.isInteger(layer) || layer < 0)) throw new Error("layer is a whole number from 0");
    const r = await layerReport(p.files, params, supports, height, layer);
    let top = r.first;
    for (let i = r.first; i < r.layers; i++) if (r.areas[i]! > r.areas[top]!) top = i;
    const out: Args = {
      layers: r.layers,
      first: r.first,
      height: r.height,
      supportsOn: pr.supports.enabled,
      tips: supports.length,
      largest: r.layers ? { layer: top, area: r.areas[top] } : null,
      islands: r.islands,
    };
    if (layer !== undefined) {
      const pts = (r.outline ?? []).flat();
      const lo = [Infinity, Infinity, Infinity];
      const hi = [-Infinity, -Infinity, -Infinity];
      for (const q of pts) for (let k = 0; k < 3; k++) { lo[k] = Math.min(lo[k]!, q[k]!); hi[k] = Math.max(hi[k]!, q[k]!); }
      out.layer = {
        index: layer,
        z: (layer + 0.5) * r.height,
        area: r.areas[layer] ?? 0,
        loops: (r.outline ?? []).length,
        points: pts.length,
        bounds: pts.length ? { min: lo, max: hi } : null,
        islands: r.islands.filter((i) => i.layer === layer),
      };
    }
    return out;
  },

  "supports.add": async (api, a) => {
    const p = open(api);
    if (!Array.isArray(a.points) || a.points.length === 0) throw new Error("points must be a non-empty list");
    let id = p.supports.nextId;
    const added: Support[] = a.points.map((pt: Args) => ({
      id: id++,
      x: num(pt.x, "x"),
      y: num(pt.y, "y"),
      z: num(pt.z, "z"),
      source: "manual" as const,
      ...(pt.tip !== undefined ? { tip: num(pt.tip, "tip") } : {}),
    }));
    api.edit((q) => ({ ...q, supports: { list: [...q.supports.list, ...added], nextId: id } }));
    await settle(api);
    return { added: added.map((s) => s.id), enabled: p.settings.printing.supports.enabled };
  },

  "supports.remove": async (api, a) => {
    const p = open(api);
    const ids: number[] | undefined = Array.isArray(a.ids) ? a.ids : undefined;
    const kind: string | undefined = a.kind;
    const doomed = new Set(
      p.supports.list.filter((s) => (ids ? ids.includes(s.id) : false) || kind === "all" || (kind !== undefined && s.source === kind)).map((s) => s.id),
    );
    if (ids) {
      const missing = ids.filter((i) => !p.supports.list.some((s) => s.id === i));
      if (missing.length) throw new Error(`no support with id ${missing.join(", ")}`);
    }
    if (doomed.size) {
      api.edit((q) => ({ ...q, supports: { ...q.supports, list: q.supports.list.filter((s) => !doomed.has(s.id)) } }));
      await settle(api);
    }
    return { removed: [...doomed], remaining: p.supports.list.length - doomed.size };
  },

  "sprue.set": async (api, a) => {
    const p = open(api);
    const printing: Args = {};
    if (a.enabled !== undefined) printing.sprue = a.enabled;
    if (a.diameter !== undefined) printing.sprueDiameter = a.diameter;
    if (a.length !== undefined) printing.sprueLength = a.length;
    if (a.at !== undefined) printing.sprueAt = a.at;
    if (a.auto) printing.sprueAt = null;
    const { next, changed } = applyPatch(p.settings, { printing });
    if (changed.length) {
      api.edit((q) => ({ ...q, settings: next }));
      await settle(api);
    }
    const q = api.project() ?? p;
    const pr = q.settings.printing;
    let at = pr.sprueAt;
    let placed: boolean | null = null;
    if (pr.sprue) {
      const lay = await freshLayout(q);
      at = lay.sprueAt;
      placed = lay.sprue !== null;
    }
    return { enabled: pr.sprue, diameter: pr.sprueDiameter, length: pr.sprueLength, at, manualSpot: pr.sprueAt !== null, placed };
  },

  "export.run": async (api, a) => {
    const p = open(api);
    const pr = p.settings.printing;
    const o = p.settings.optimization;
    const withSupports = (a.supports ?? pr.supports.enabled) && pr.supports.enabled && p.supports.list.length > 0;
    await exportModel(p.files, a.path, a.format as ExportFormat, {
      print: { params: printParams(pr), supports: withSupports ? p.supports.list : [] },
      cut: pr.cut,
      simplify: (a.simplify ?? o.simplify) ? { keepPercent: o.keepPercent, maxVolumeChange: o.maxVolumeChange } : undefined,
      hollow: (a.hollow ?? pr.hollow.enabled) ? { wall: pr.hollow.wall, drain: pr.hollow.drain, ...(({ tilt, spin, scale, mirror }) => ({ tilt, spin, scale, mirror }))(orientOf(pr)) } : undefined,
      sprue: (a.sprue ?? pr.sprue) ? { diameter: pr.sprueDiameter, length: pr.sprueLength, at: pr.sprueAt } : undefined,
    });
    return { path: a.path, format: a.format, supportsBakedIn: withSupports };
  },

  "slice.run": async (api, a) => {
    const p = open(api);
    const pr = p.settings.printing;
    const r = await sliceProject(p, a.path, { supports: a.supports ?? true, hollow: a.hollow ?? pr.hollow.enabled }, !!a.overwrite);
    return { ...r, printer: pr.printerDef.name, resin: pr.resin.name, tilt: pr.tilt };
  },

  "view.capture": async (api, a) => {
    const p = open(api);
    const viewer = api.viewer();
    if (!viewer) throw new Error("The 3D preview is not available (is the preview pane visible, and WebGL working?).");
    await settle(api);
    const r = api.render();
    if (a.diff && !a.scene) a.scene = "model"; // the earlier version has no supports or sprue to show
    if (r.status === "error" && !r.mesh) throw new Error("The model does not render yet, so there is nothing to photograph. Fix the source error first.");

    // which scene: the piece as modelled, or as printed
    const notes: string[] = [];
    const wasPrintView = api.printView();
    let switched = false;
    if (a.scene) {
      const wantPrint = wantsPrintScene(a.scene);
      if (wantPrint && !api.layout()) {
        notes.push("No print scene yet (the model has not rendered). Showing the model.");
      } else if (wantPrint !== wasPrintView) {
        api.setPrintView(wantPrint);
        switched = true;
        await frame();
        await frame();
        await sleep(30);
      }
    }
    try {
      const opts: CaptureOptions = {
        view: a.view,
        azimuth: a.azimuth,
        elevation: a.elevation,
        zoom: a.zoom,
        target: a.target,
        orthographic: a.orthographic,
        shading: a.shading,
        grid: a.grid,
        axes: a.axes,
        dimensions: a.dimensions,
        metalColor: a.metal_color,
        background: a.background,
        width: a.width,
        height: a.height,
      };
      if (a.section) {
        const t = num(a.section.position, "section.position");
        opts.section = { axis: a.section.axis, t: Math.min(1, Math.max(0, t)), flip: !!a.section.flip };
      }
      for (const k of ["zoom", "azimuth", "elevation"] as const) if (opts[k] !== undefined) num(opts[k], k);
      const lay = api.layout();
      const showingPrint = !!lay && api.printView();

      // Diagnostics are never part of the picture unless asked for; findings and pins come with a
      // separate copy, so the picture itself stays as rendered.
      const pr = p.settings.printing;
      if (a.overhang) {
        opts.overhang = { up: showingPrint ? [0, 0, 1] : upOf(orientOf(pr)), angle: pr.supports.overhangAngle };
      }
      if (a.health) opts.health = await meshHealth(r.files ?? p.files);
      let report: Awaited<ReturnType<typeof findingsFor>> | null = null;
      if (a.findings || a.annotate) {
        report = await findingsFor(p);
        if (a.annotate) opts.pins = report.pins;
      }
      // an earlier version, rendered from the same camera
      let earlier: { label: string } | null = null;
      if (a.diff) {
        const snap =
          a.diff === true
            ? [...p.history].reverse().find((h) => fullKey(h.files) !== fullKey(p.files))
            : p.history.find((h) => h.id === a.diff);
        if (!snap) throw new Error(a.diff === true ? "No earlier version differs from the current source; see history." : `no snapshot ${String(a.diff)}; see history`);
        const old = await renderProject(snap.files).catch(() => null);
        if (!old?.mesh) throw new Error("That version does not render (or is empty), so there is nothing to compare with.");
        opts.alt = old.mesh;
        opts.background = opts.background ?? "white"; // a transparent background cannot show a difference
        earlier = { label: snap.label || snap.id };
      }
      if (a.turnaround) {
        const sheet = await turnaround(viewer, opts);
        notes.unshift(showingPrint ? "Scene: as printed." : "Scene: as modelled.");
        notes.push("Views: front, right, back / left, top, iso.");
        return { ...sheet, note: notes.join(" ") };
      }
      const shot = viewer.capture(opts);
      if (earlier) {
        notes.push(`Compared with "${earlier.label}": ${((shot.changed ?? 0) * 100).toFixed(1)}% of the picture differs. Pictures: current, difference in red, earlier version.`);
      }
      notes.unshift(showingPrint ? "Scene: as printed." : "Scene: as modelled.");
      if (a.annotate) {
        notes.push(report && report.pins.length ? "The second picture has numbered pins; the numbers are the findings' n." : "Nothing to pin: no finding has a place on the piece.");
      }
      return { ...shot, note: notes.join(" "), ...(report ? { findings: { bbox: report.bbox, items: report.items } } : {}) };
    } finally {
      if (switched) api.setPrintView(wasPrintView);
    }
  },
};

/** `print` and `supports` both show the piece as printed (with its supports); `model` the piece as modelled. */
export const wantsPrintScene = (scene: unknown) => scene === "print" || scene === "supports";

const SHEET_VIEWS = ["front", "right", "back", "left", "top", "iso"] as const;

const loadImage = (b64: string) =>
  new Promise<HTMLImageElement>((resolve, reject) => {
    const img = new Image();
    img.onload = () => resolve(img);
    img.onerror = () => reject(new Error("could not compose the picture"));
    img.src = `data:image/png;base64,${b64}`;
  });

/** Six views of the piece on one sheet (3 × 2, labelled), so one picture shows it from all around. */
export async function turnaround(viewer: ViewerApi, base: CaptureOptions) {
  const tile = 400;
  const aspect = base.width && base.height ? base.height / base.width : 1;
  const tw = tile;
  const th = Math.round(tile * Math.min(Math.max(aspect, 0.5), 2));
  const shots = SHEET_VIEWS.map((view) =>
    viewer.capture({ ...base, alt: undefined, pins: undefined, view, azimuth: undefined, elevation: undefined, width: tw, height: th, background: base.background ?? "white" }),
  );
  const imgs = await Promise.all(shots.map((s) => loadImage(s.png)));
  const canvas = document.createElement("canvas");
  canvas.width = tw * 3;
  canvas.height = th * 2;
  const ctx = canvas.getContext("2d")!;
  const bg = base.background ?? "white";
  if (bg !== "transparent") {
    ctx.fillStyle = bg;
    ctx.fillRect(0, 0, canvas.width, canvas.height);
  }
  ctx.font = "600 15px sans-serif";
  ctx.textBaseline = "top";
  imgs.forEach((img, i) => {
    const x = (i % 3) * tw;
    const y = Math.floor(i / 3) * th;
    ctx.drawImage(img, x, y);
    ctx.strokeStyle = "#00000022";
    ctx.strokeRect(x + 0.5, y + 0.5, tw - 1, th - 1);
    ctx.fillStyle = bg === "black" ? "#ffffffcc" : "#000000aa";
    ctx.fillText(SHEET_VIEWS[i], x + 8, y + 6);
  });
  return { png: canvas.toDataURL("image/png").split(",")[1], width: canvas.width, height: canvas.height };
}

/** The findings of a deep check, as numbers the agent can use, and the pins that mark them on the piece. */
async function findingsFor(p: FcProject) {
  const s = p.settings;
  const r = await meshReport(p.files, undefined, { minWall: s.printing.minWall, minGap: 0.3, casting: s.material.process === "casting" }, extraChecks(p));
  const shown = r.findings.filter((f) => f.level !== "pass" || f.data);
  let n = 0;
  const pins: Pin[] = [];
  const items = shown.map((f) => {
    // only the ones that point at a place on the piece get a number
    const placed = f.level !== "pass" && !!f.at?.length;
    const id = placed ? ++n : undefined;
    if (id) for (const at of f.at ?? []) pins.push({ at, text: String(id), color: f.level === "fail" ? "#d93025" : f.level === "warn" ? "#e8890c" : "#3b6fd4" });
    return { n: id, level: f.level, code: f.code, detail: f.detail, at: f.at, values: f.vals, data: f.data };
  });
  return { bbox: r.stats.size, items, pins };
}

export async function handle(api: AgentApi, op: string, args: Args): Promise<unknown> {
  const fn = OPS[op];
  if (!fn) throw new Error(`the app does not know the operation ${op}`);
  return fn(api, args);
}
