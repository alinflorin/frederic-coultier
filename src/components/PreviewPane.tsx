import { useEffect, useRef, useState } from "react";
import { ActionIcon, Anchor, Box, Button, Divider, Group, Menu, SegmentedControl, Slider, Stack, Switch, Text } from "@mantine/core";
import { useMediaQuery } from "@mantine/hooks";
import { useTranslation } from "react-i18next";
import type { SourceFile, Attached, FcProject, ShadingMode } from "../types";
import { DENSITY, ROUGHNESS } from "../materials";
import { Viewer, type ViewName, type Pin, type Probe, type Section, type ViewerStats } from "./viewer/Viewer";
import type { Measurement, P3 } from "./viewer/measure";
import { SoftViewer } from "./viewer/SoftViewer";
import type { ViewerApi } from "./viewer/viewerApi";
import { FindingsCard, LayerCard, LocateCard, MeasurePanel, Readout, ZoneCard } from "./viewer/Panels";
import { loopsToSegments, paintStep } from "./viewer/overlay";
import { Gizmo } from "./viewer/Gizmo";
import { LIGHT_PRESETS, SURFACES, normalizeLook, type ViewerLook } from "./viewer/look";
import { Annotator } from "./viewer/Annotator";
import { type PartMesh, extraChecks, layerReport, type LayerReport, locateSource, meshHealth, meshReport, printParams, savePicture, type Diagnostic, type Finding, type Health, type PrintLayout, type RenderError, type SourceHit } from "../api";
import type { MeshBuf } from "./viewer/geometry";
import { Icon } from "./Icon";
import { NumberTween } from "./NumberTween";
import { canUseAssets, mentionsAsset, partColor } from "../files";
import { listAssets, readAsset } from "../api";
import { parseStl } from "../sculpt/engine";
import { getPref, setPref } from "../prefs";
import { orientOf, upOf } from "../printFrame";
import { lengthText } from "../units";

const MODES: ShadingMode[] = ["shaded", "edges", "wireframe", "xray", "matcap"];
const VIEWS: ViewName[] = ["iso", "front", "back", "left", "right", "top", "bottom"];
type Printing = FcProject["settings"]["printing"];
type EditMode = "supports" | "sprue" | "measure" | "locate" | "zoneBlock" | "zoneForce";

export interface RenderState {
  status: "idle" | "rendering" | "ok" | "error";
  mesh: MeshBuf | null;
  /** The mesh of each file when several made geometry, to draw them in their own colours. */
  parts?: PartMesh[];
  ms?: number;
  error?: RenderError;
  diagnostics: Diagnostic[];
  echoes: string[];
  /** The files this result belongs to, so a caller can tell a fresh result from a stale one. */
  files?: SourceFile[];
}

export function PreviewPane({
  project,
  render,
  layout,
  printView,
  onTogglePrintView,
  onPickSupport,
  onPickSprue,
  onPatchRender,
  onPatchPrinting,
  onStats,
  onViewer,
  onAnnotated,
  onLocate,
  activeFile,
  assetRev = 0,
}: {
  project: FcProject;
  render: RenderState;
  /** The piece as printed (tilted, with supports), when supports are enabled. */
  layout: PrintLayout | null;
  printView: boolean;
  onTogglePrintView: () => void;
  /** Support editing: a click on the model (add) or on a support (remove), in print coordinates. */
  onPickSupport: (kind: "model" | "support", point: [number, number, number]) => void;
  /** Sprue-move mode: a click on the piece, in print coordinates. */
  onPickSprue: (point: [number, number, number]) => void;
  onPatchRender: (p: Partial<FcProject["settings"]["render"]>) => void;
  /** Changes to the print settings (the piece moved or turned on the plate, painted zones); a function sees the current ones and may return null for no change. */
  onPatchPrinting: (p: Partial<Printing> | ((pr: Printing) => Partial<Printing> | null)) => void;
  onStats: (s: ViewerStats | null) => void;
  /** The 3D viewer, once it exists (null again when it goes away). */
  onViewer?: (v: ViewerApi | null) => void;
  /** Drawing on the view to show the agent: given, the tool is offered and its picture goes here. */
  onAnnotated?: (picture: Attached) => void;
  /** The statement of the source a clicked spot comes from, to show in the editor (null = none). */
  onLocate?: (hit: SourceHit | null) => void;
  /** The file open in the editor, for the "only this part" view. */
  activeFile?: string;
  /** Changes whenever the imported meshes do. */
  assetRev?: number;
}) {
  const { t } = useTranslation();
  const host = useRef<HTMLDivElement>(null);
  const [viewer, setViewer] = useState<ViewerApi | null>(null);
  /** WebGL is not available here: the simplified view drawn on the CPU is shown instead. */
  const [soft, setSoft] = useState(false);
  const [stats, setStats] = useState<ViewerStats | null>(null);
  const [grid, setGrid] = useState(true);
  const [dimensions, setDimensions] = useState(false);
  const [axes, setAxes] = useState(false);
  const [cut, setCut] = useState(false);
  const [section, setSection] = useState<Section>({ axis: "z", t: 0.5, flip: false });
  const [turntable, setTurntable] = useState(false);
  const [look, setLookState] = useState<ViewerLook>(() => normalizeLook(getPref("viewLook")));
  const setLook = (patch: Partial<ViewerLook>) =>
    setLookState((l) => {
      const next = normalizeLook({ ...l, ...patch });
      setPref("viewLook", next);
      return next;
    });
  const compact = useMediaQuery("(max-width: 899px)");
  const [console_, setConsole] = useState(false);
  const [annotate, setAnnotate] = useState(false);
  const [editMode, setEditMode] = useState<EditMode | null>(null);
  const toggleEdit = (m: EditMode) => setEditMode((v) => (v === m ? null : m));
  // analysis: what the piece is like, drawn over it. None of it is part of a picture unless asked for.
  const [overhangOn, setOverhangOn] = useState(false);
  const [healthOn, setHealthOn] = useState(false);
  const [health, setHealth] = useState<Health | null>(null);
  const [findingsOn, setFindingsOn] = useState(false);
  const [found, setFound] = useState<{ items: { n: number; f: Finding }[] | null; busy: boolean; error: string | null }>({ items: null, busy: false, error: null });
  const [probeOn, setProbeOn] = useState(false);
  const [readout, setReadout] = useState<Probe | null>(null);
  const [mPoints, setMPoints] = useState<P3[]>([]);
  const [measurement, setMeasurement] = useState<Measurement | null>(null);
  const [located, setLocated] = useState<{ hits: SourceHit[] | null; truncated: boolean; busy: boolean; current: SourceHit | null }>({ hits: null, truncated: false, busy: false, current: null });
  const [rotateOn, setRotateOn] = useState(false); // print view: a drag turns the piece (tilt and spin rings) instead of moving it
  const [zoneRadius, setZoneRadius] = useState(1.5);
  const [layersOn, setLayersOn] = useState(false);
  const [lr, setLr] = useState<{ report: LayerReport | null; busy: boolean; error: string | null; layer: number }>({ report: null, busy: false, error: null, layer: 0 });
  const probeFrame = useRef(0);
  const down = useRef<{ x: number; y: number } | null>(null);

  const { render: r, material } = project.settings;
  const supTotal = project.supports.list.length;
  const supOn = project.settings.printing.supports.enabled;
  const sprueOn = project.settings.printing.sprue;
  const showLayout = layout && printView;
  const editSup = !annotate && editMode === "supports" && supOn && printView;
  const editSprue = !annotate && editMode === "sprue" && sprueOn && !!showLayout;
  const measuring = !annotate && editMode === "measure";
  const locating = !annotate && editMode === "locate";
  const pr = project.settings.printing;
  // print view proper: the piece as printed on the plate, where it can be moved, turned and painted on
  const onPlate = printView && !!showLayout;
  const painting = !annotate && onPlate && (editMode === "zoneBlock" || editMode === "zoneForce");
  const zoneKind = editMode === "zoneBlock" ? "block" : "force";
  const paintRef = useRef({ on: false, kind: "block" as "block" | "force", r: 1.5, last: null as P3 | null });
  paintRef.current.on = painting;
  paintRef.current.kind = zoneKind;
  paintRef.current.r = zoneRadius;
  const patchRef = useRef(onPatchPrinting);
  patchRef.current = onPatchPrinting;
  // the build direction in scene coordinates: straight up in the print layout, tilted for the piece as modelled
  const buildUp: P3 = showLayout ? [0, 0, 1] : upOf(orientOf(pr));
  const upKey = buildUp.join(",");
  const checkKey = JSON.stringify([extraChecks(project), pr.minWall, project.settings.material.process]);
  const renderedSource = render.files ?? project.files;
  useEffect(() => {
    if (!host.current) return;
    let v: ViewerApi;
    try {
      v = new Viewer(host.current);
    } catch {
      // WebGL unavailable (or refused by the driver): draw on the CPU instead
      try {
        v = new SoftViewer(host.current) as unknown as ViewerApi;
        setSoft(true);
      } catch {
        return;
      }
    }
    setViewer(v);
    return () => {
      v.dispose();
      setViewer(null);
    };
  }, []);

  useEffect(() => {
    onViewer?.(viewer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [viewer]);

  useEffect(() => {
    viewer?.setStyle({
      metalColor: r.metalColor,
      singleColor: !r.partColors,
      roughness: ROUGHNESS[r.finish],
      metalness: look.surface === "plastic" || (look.surface === "auto" && material.metal === "resin") ? 0 : 1,
      display: r.shading,
      ortho: r.orthographic,
      grid,
      dimensions,
      axes,
      turntable,
    });
  }, [viewer, r, material.metal, look.surface, grid, dimensions, axes, turntable]);

  useEffect(() => {
    viewer?.setLook(look);
  }, [viewer, look]);

  useEffect(() => {
    viewer?.setSection(cut ? section : null);
  }, [viewer, cut, section]);

  useEffect(() => {
    if (!viewer) return;
    const st = showLayout ? viewer.setMesh(layout.model, layout.supports, layout.sprue) : viewer.setMesh(render.mesh);
    // the parts are drawn apart in the model scene (the print scene is one piece)
    viewer.setParts(!showLayout && render.parts && render.parts.length > 1 ? render.parts.map((p) => ({ file: p.file, mesh: p.mesh, color: partColor(project.files, p.file, r.metalColor) ?? r.metalColor })) : null);
    setStats(st);
    onStats(st);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [viewer, render.mesh, render.parts, layout, showLayout, project.files, r.metalColor]);

  // print view: the build volume (what leaves it is tinted red) and the plate's outline
  useEffect(() => {
    viewer?.setBed(onPlate ? pr.printerDef.bed : null);
  }, [viewer, onPlate, pr.printerDef.bed]);

  // dragging the piece on the plate moves it, the rings turn it: the pose is committed when the button is released
  useEffect(() => {
    if (!viewer) return;
    viewer.onPlace = (e) => {
      if (e.done) patchRef.current({ place: { x: e.place[0], y: e.place[1] }, spin: e.spin, tilt: e.tilt });
    };
    viewer.onPaint = (p) => {
      const s = paintRef.current;
      if (!p) {
        s.last = null;
        return;
      }
      if (!s.on || !paintStep(s.last, p, s.r)) return;
      s.last = p;
      const at = p.map((x) => +x.toFixed(3)) as P3;
      patchRef.current((cur) => {
        // a click on the spot of an earlier ball adds nothing
        if (cur.zones.some((z) => Math.hypot(z.x - at[0], z.y - at[1], z.z - at[2]) < Math.min(z.r, s.r) * 0.7)) return null;
        return { zones: [...cur.zones, { id: cur.zones.reduce((m, z) => Math.max(m, z.id), 0) + 1, x: at[0], y: at[1], z: at[2], r: s.r, kind: s.kind }] };
      });
    };
    return () => {
      viewer.onPlace = null;
      viewer.onPaint = null;
    };
  }, [viewer]);
  useEffect(() => {
    viewer?.setTool(painting ? { kind: "paint" } : onPlate && editMode === null && !probeOn && !annotate ? { kind: "place", rotate: rotateOn } : { kind: "orbit" });
  }, [viewer, painting, onPlate, editMode, probeOn, annotate, rotateOn]);

  // the plane the print is cut along, and the painted zones (only in print view)
  useEffect(() => {
    viewer?.setCutPlane(pr.cut);
  }, [viewer, pr.cut, render.mesh, layout, showLayout]);
  useEffect(() => {
    if (!viewer) return;
    for (const kind of ["block", "force"] as const) {
      const list = pr.zones.filter((z) => z.kind === kind);
      viewer.setOverlay(`zones:${kind}`, list.length && onPlate ? { balls: list.map((z) => ({ at: [z.x, z.y, z.z] as P3, r: z.r })), color: kind === "block" ? "#ef4444" : "#22c55e" } : null);
    }
  }, [viewer, pr.zones, onPlate, render.mesh, layout]);

  // the layer preview: the piece cut the way the printer cuts it, the layer's outline and the islands drawn on it
  const layerKey = JSON.stringify([printParams(pr), supOn, pr.resin.layerHeight, supOn ? project.supports.list : null]);
  const layerParams = () => printParams(pr);
  const layerList = supOn ? project.supports.list : [];
  useEffect(() => {
    if (!layersOn || render.status !== "ok" || !render.mesh || !(pr.resin.layerHeight > 0)) {
      setLr((l) => ({ ...l, report: null, busy: false, error: layersOn && !(pr.resin.layerHeight > 0) ? t("analysis.layersNoResin") : null }));
      return;
    }
    let live = true;
    setLr((l) => ({ ...l, busy: true, error: null }));
    layerReport(renderedSource, layerParams(), layerList, pr.resin.layerHeight)
      .then((r) => live && setLr((l) => ({ report: r, busy: false, error: r.layers > 0 ? null : t("analysis.layersNone"), layer: l.layer >= r.first && l.layer < r.layers ? l.layer : r.first })))
      .catch((e) => live && setLr((l) => ({ ...l, report: null, busy: false, error: typeof e === "string" ? e : e instanceof Error ? e.message : String(e) })));
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [layersOn, render.mesh, layerKey]);
  useEffect(() => {
    if (!viewer) return;
    const r = lr.report;
    if (!layersOn || !r || r.layers === 0) {
      viewer.setOverlay("layer", null);
      viewer.setOverlay("islands", null);
      return;
    }
    viewer.setOverlay("islands", r.islands.length ? { balls: r.islands.map((i) => ({ at: i.at, r: 1 })), color: "#f59e0b" } : null);
    let live = true;
    layerReport(renderedSource, layerParams(), layerList, pr.resin.layerHeight, lr.layer)
      .then((x) => live && viewer.setOverlay("layer", x.outline?.length ? { segments: loopsToSegments(x.outline), color: "#38bdf8" } : null))
      .catch(() => live && viewer.setOverlay("layer", null));
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [viewer, layersOn, lr.report, lr.layer]);

  // only the open file's part
  const [solo, setSolo] = useState(() => getPref<boolean>("viewSolo") ?? false);
  useEffect(() => {
    setPref("viewSolo", solo);
  }, [solo]);
  useEffect(() => {
    viewer?.setSolo(solo && activeFile && render.parts && render.parts.length > 1 ? activeFile : null);
  }, [viewer, solo, activeFile, render.parts, render.mesh]);
  // imported meshes no file draws are shown on their own (like in Owl); one a file uses is drawn by that file
  useEffect(() => {
    if (!viewer) return;
    if (showLayout || solo) {
      viewer.setImports([]);
      return;
    }
    let live = true;
    (async () => {
      const used = (name: string) => project.files.some((f) => canUseAssets(f.name) && mentionsAsset(f.text, name));
      const free = (await listAssets()).filter((a) => !used(a.name));
      const items = await Promise.all(
        free.map(async (a) => {
          const m = parseStl(await readAsset(a.name));
          return { name: a.name, pos: m.pos, idx: m.idx };
        }),
      );
      if (live) viewer.setImports(items);
    })().catch(() => live && viewer.setImports([]));
    return () => {
      live = false;
    };
  }, [viewer, assetRev, project.files, showLayout, solo, render.mesh]);
  const severalParts = !showLayout && (render.parts?.length ?? 0) > 1;

  useEffect(() => {
    viewer?.setFrame(showLayout ? layout : { tilt: 0, spin: 0, scale: 1, mirror: false, place: [0, 0] }, showLayout ? layout.zoff : 0);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [viewer, showLayout, layout]);

  useEffect(() => {
    viewer?.setBuildUp(buildUp);
    viewer?.setOverhang(overhangOn ? { up: buildUp, angle: project.settings.printing.supports.overhangAngle } : null);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [viewer, overhangOn, upKey, project.settings.printing.supports.overhangAngle]);

  useEffect(() => {
    if (!viewer || !healthOn || render.status !== "ok" || !render.mesh) {
      viewer?.setHealth(null);
      setHealth(null);
      return;
    }
    let live = true;
    meshHealth(renderedSource)
      .then((h) => {
        if (!live) return;
        viewer.setHealth(h);
        setHealth(h);
      })
      .catch(() => live && setHealth(null));
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [viewer, healthOn, render.mesh]);

  useEffect(() => {
    if (!viewer || !findingsOn || render.status !== "ok" || !render.mesh) {
      viewer?.setPins(null);
      setFound({ items: null, busy: false, error: null });
      return;
    }
    let live = true;
    setFound((f) => ({ ...f, busy: true, error: null }));
    meshReport(renderedSource, undefined, { minWall: pr.minWall, minGap: 0.3, casting: project.settings.material.process === "casting" }, extraChecks(project), pr.printerDef.bed)
      .then((r) => {
        if (!live) return;
        // the ones with a place on the piece get a number; the pin on the piece wears the same
        const items = r.findings
          .filter((f) => (f.level === "warn" || f.level === "fail") && f.at?.length)
          .map((f, i) => ({ n: i + 1, f }));
        const pins: Pin[] = items.flatMap(({ n, f }) =>
          (f.at ?? []).map((at) => ({ at, text: String(n), color: f.level === "fail" ? "#d93025" : "#e8890c" })),
        );
        viewer.setPins(pins);
        setFound({ items, busy: false, error: null });
      })
      .catch((e) => {
        if (!live) return;
        viewer.setPins(null);
        setFound({ items: null, busy: false, error: typeof e === "string" ? e : e instanceof Error ? e.message : String(e) });
      });
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [viewer, findingsOn, render.mesh, checkKey]);

  // measuring: the points picked so far, drawn on the piece
  useEffect(() => {
    if (!viewer) return;
    setMeasurement(viewer.setMeasure(measuring ? mPoints : []));
  }, [viewer, measuring, mPoints]);
  useEffect(() => {
    if (!measuring) setMPoints([]);
  }, [measuring]);
  useEffect(() => {
    if (!locating) {
      setLocated({ hits: null, truncated: false, busy: false, current: null });
      onLocate?.(null);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [locating]);
  useEffect(() => {
    if (!probeOn) setReadout(null);
  }, [probeOn]);

  async function locateAt(clientX: number, clientY: number) {
    const hit = viewer?.probe(clientX, clientY);
    if (!hit) return;
    if (hit.kind !== "model") {
      setLocated({ hits: [], truncated: false, busy: false, current: null });
      return;
    }
    setLocated({ hits: null, truncated: false, busy: true, current: null });
    try {
      const r = await locateSource(renderedSource, hit.model);
      const leaf = [...r.hits].reverse().find((h) => h.leaf) ?? r.hits[r.hits.length - 1] ?? null;
      setLocated({ hits: r.hits, truncated: r.truncated, busy: false, current: leaf });
      onLocate?.(leaf);
    } catch {
      setLocated({ hits: [], truncated: false, busy: false, current: null });
    }
  }

  /** A picture of the piece as on screen, without the grid, axes and dimensions, saved where the user says. */
  const capture = async () => {
    if (!viewer) return;
    const shot = viewer.capture({ width: 1600, height: 1200, grid: false, axes: false, dimensions: false, background: "transparent" });
    await savePicture(`${project.settings.general.name || "model"}.png`, shot.png).catch(() => false);
  };

  const cycle = () => onPatchRender({ shading: MODES[(MODES.indexOf(r.shading) + 1) % MODES.length] });
  const onKey = (e: React.KeyboardEvent) => {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const k = e.key.toLowerCase();
    if (e.key === "Escape") setEditMode(null);
    else if (k === "f") viewer?.fit();
    else if (k === "o") onPatchRender({ orthographic: !r.orthographic });
    else if (k === "w") cycle();
    else if (k === "g") setGrid((g) => !g);
  };

  const units = project.settings.general.units;
  const dims = stats?.size.map((n) => lengthText(n, units, 1)).join(" × ");
  const grams = stats ? (stats.metalVolumeMm3 / 1000) * DENSITY[material.metal] : 0;

  const tool = (on: boolean) => ({
    variant: on ? "filled" : "subtle",
    color: on ? "gold" : "gray",
    size: compact ? 40 : 34,
    "aria-pressed": on,
  }) as const;
  const floating = { className: "glass", style: { borderRadius: 12 } } as const;

  return (
    <Stack className="pane" component="section" gap={0} pos="relative" aria-label={t("preview.title")} style={{ minWidth: 0, minHeight: 0 }}>
      <Box
        pos="relative"
        tabIndex={0}
        onKeyDown={onKey}
        bg="var(--vp-bg)"
        style={{ flex: 1, minHeight: 160, overflow: "hidden", outline: "none", cursor: editSup || editSprue || measuring || locating || painting ? "crosshair" : undefined }}
        onPointerDown={(e) => (down.current = { x: e.clientX, y: e.clientY })}
        onPointerLeave={() => setReadout(null)}
        onPointerMove={(e) => {
          if (!probeOn || e.buttons || !viewer) return;
          const { clientX, clientY } = e;
          cancelAnimationFrame(probeFrame.current);
          probeFrame.current = requestAnimationFrame(() => setReadout(viewer.probe(clientX, clientY)));
        }}
        onPointerUp={(e) => {
          const d = down.current;
          down.current = null;
          if (!d || Math.hypot(e.clientX - d.x, e.clientY - d.y) > 4) return;
          if ((e.target as HTMLElement).closest("[data-vp-ui]")) return;
          if (measuring) {
            const hit = viewer?.pick(e.clientX, e.clientY);
            if (hit) setMPoints((cur) => (cur.length >= 3 ? [hit.point] : [...cur, hit.point]));
            return;
          }
          if (locating) {
            void locateAt(e.clientX, e.clientY);
            return;
          }
          if (!(editSup || editSprue) || !showLayout) return;
          const hit = viewer?.pick(e.clientX, e.clientY);
          if (!hit) return;
          if (editSprue) {
            if (hit.kind === "model") onPickSprue(hit.point);
          } else onPickSupport(hit.kind, hit.point);
        }}
      >
        <Box ref={host} pos="absolute" inset={0} />
        <Gizmo viewer={viewer} />
        {annotate && onAnnotated && <Annotator viewer={viewer} onSend={onAnnotated} onClose={() => setAnnotate(false)} />}
        {probeOn && readout && !measuring && !locating && <Readout probe={readout} minWall={pr.minWall} overhangAngle={project.settings.printing.supports.overhangAngle} units={units} />}
        {measuring && <MeasurePanel points={mPoints.length} m={measurement} units={units} onClear={() => setMPoints([])} onClose={() => setEditMode(null)} />}
        {locating && (
          <LocateCard
            hits={located.hits}
            truncated={located.truncated}
            busy={located.busy}
            current={located.current}
            onPick={(h) => {
              setLocated((l) => ({ ...l, current: h }));
              onLocate?.(h);
            }}
            onClose={() => setEditMode(null)}
          />
        )}
        {painting && (
          <ZoneCard kind={zoneKind} radius={zoneRadius} count={pr.zones.length} onRadius={setZoneRadius} onClear={() => onPatchPrinting({ zones: [] })} onClose={() => setEditMode(null)} />
        )}
        {layersOn && !measuring && !locating && !painting && (
          <LayerCard report={lr.report} busy={lr.busy} error={lr.error} layer={lr.layer} onLayer={(n) => setLr((l) => ({ ...l, layer: n }))} onClose={() => setLayersOn(false)} />
        )}
        {findingsOn && (
          <FindingsCard items={found.items} busy={found.busy} error={found.error} onFocus={(f) => f.at?.[0] && viewer?.focus(f.at[0])} onClose={() => setFindingsOn(false)} />
        )}

        <Group
          data-vp-ui
          component="footer"
          gap={6}
          wrap="wrap"
          pos="absolute"
          left={12}
          right={12}
          bottom={12}
          style={{ zIndex: 4, pointerEvents: "none" }}
          onPointerDown={(e) => e.stopPropagation()}
        >
          {soft && <span className="chip glass" title={t("preview.softHint")} style={{ color: "var(--warn, var(--accent))" }}><Icon name="warn" size={12} /> {t("preview.soft")}</span>}
          {render.status === "rendering" && <span className="chip glass" style={{ color: "var(--accent)" }}>{t("preview.rendering")}</span>}
          {render.status === "error" && <span className="chip glass" style={{ color: "var(--bad)" }}><Icon name="warn" size={12} /> {t("preview.failed")}</span>}
          {render.status === "ok" && <span className="chip glass" style={{ color: "var(--ok)" }}><Icon name="check" size={12} /> {t("preview.rendered", { ms: render.ms })}</span>}
          {dims && <span className="chip glass"><b>{dims}</b> {units}</span>}
          {stats && <span className="chip glass"><b><NumberTween value={stats.tris} format={(n) => Math.round(n).toLocaleString()} /></b> {t("preview.tris")}</span>}
          {stats && <span className="chip glass">{t("preview.volume")} <b><NumberTween value={stats.metalVolumeMm3 / 1000} format={(n) => n.toFixed(2)} /></b> cm³</span>}
          {stats && <span className="chip glass">{t("preview.weight")} ≈ <b><NumberTween value={grams} format={(n) => n.toFixed(1)} /></b> g</span>}
          {supOn && <span className="chip glass">{t("preview.supports", { count: supTotal })}</span>}
          {healthOn && health && (() => {
            const bad = health.open.length + health.nonManifold.length + health.winding.length + health.degenerate.length;
            return (
              <span className="chip glass" style={{ color: bad ? "var(--bad)" : "var(--ok)" }}>
                <Icon name={bad ? "warn" : "check"} size={12} />
                {bad ? t("analysis.healthBad", { open: health.open.length, shared: health.nonManifold.length, flipped: health.winding.length, empty: health.degenerate.length }) : t("analysis.healthOk")}
              </span>
            );
          })()}
          {showLayout && !layout.fits && <span className="chip glass" style={{ color: "var(--bad)" }}><Icon name="warn" size={12} /> {t("preview.noFit", { size: layout.size.map((n) => n.toFixed(0)).join(" × ") })}</span>}
          {(render.diagnostics.length > 0 || render.echoes.length > 0) && (
            <Anchor component="button" type="button" fz={11.5} fw={550} ml="auto" c="var(--accent)" className="chip glass" aria-expanded={console_} style={{ pointerEvents: "auto", cursor: "pointer" }} onClick={() => setConsole((c) => !c)}>
              {t("preview.messages", { count: render.diagnostics.length + render.echoes.length })}
            </Anchor>
          )}
        </Group>

        <Stack
          data-vp-ui
          gap={3}
          p={5}
          pos="absolute"
          top={12}
          right={12}
          className="glass"
          onPointerDown={(e) => e.stopPropagation()}
          style={{ zIndex: 5, borderRadius: 14 }}
        >
          <ActionIcon variant="subtle" color="gray" size={compact ? 40 : 34} onClick={() => viewer?.fit()} title={t("preview.fit")} aria-label={t("preview.fit")}>
            <Icon name="fit" size={18} />
          </ActionIcon>
          <Menu position="left-start" offset={8} shadow="md" withinPortal>
            <Menu.Target>
              <ActionIcon variant="subtle" color="gray" size={compact ? 40 : 34} title={t("preview.views")} aria-label={t("preview.views")}>
                <Icon name="orbit" size={18} />
              </ActionIcon>
            </Menu.Target>
            <Menu.Dropdown miw={130}>
              {VIEWS.map((v) => (
                <Menu.Item key={v} onClick={() => viewer?.setView(v)}>
                  {t(`preview.view.${v}`)}
                </Menu.Item>
              ))}
            </Menu.Dropdown>
          </Menu>
          <ActionIcon {...tool(r.orthographic)} onClick={() => onPatchRender({ orthographic: !r.orthographic })} title={t("preview.orthoHint")} aria-label={t("preview.ortho")}>
            <Icon name="ortho" size={18} />
          </ActionIcon>
          <Menu position="left-start" offset={8} shadow="md" withinPortal>
            <Menu.Target>
              <ActionIcon variant="subtle" color="gray" size={compact ? 40 : 34} title={t("preview.display")} aria-label={t("preview.display")}>
                <Icon name="layers" size={18} />
              </ActionIcon>
            </Menu.Target>
            <Menu.Dropdown miw={130}>
              {MODES.map((m) => (
                <Menu.Item key={m} role="menuitemradio" aria-checked={r.shading === m} c={r.shading === m ? "var(--accent)" : undefined} bg={r.shading === m ? "var(--accent-soft)" : undefined} onClick={() => onPatchRender({ shading: m })}>
                  {t(`preview.shading.${m}`)}
                </Menu.Item>
              ))}
            </Menu.Dropdown>
          </Menu>
          <Menu position="left-start" offset={8} shadow="md" withinPortal closeOnItemClick={false}>
            <Menu.Target>
              <ActionIcon variant="subtle" color="gray" size={compact ? 40 : 34} title={t("look.title")} aria-label={t("look.title")}>
                <Icon name="bulb" size={18} />
              </ActionIcon>
            </Menu.Target>
            <Menu.Dropdown miw={240}>
              {LIGHT_PRESETS.map((p) => (
                <Menu.Item key={p} role="menuitemradio" aria-checked={look.light === p} c={look.light === p ? "var(--accent)" : undefined} bg={look.light === p ? "var(--accent-soft)" : undefined} onClick={() => setLook({ light: p })}>
                  {t(`look.preset.${p}`)}
                </Menu.Item>
              ))}
              <Menu.Divider />
              <Stack gap={6} px={12} py={6} onPointerDown={(e) => e.stopPropagation()}>
                <Text size="xs" c="dimmed">{t("look.brightness")}</Text>
                <Slider size="sm" label={null} min={0.4} max={2.5} step={0.05} value={look.brightness} aria-label={t("look.brightness")} onChange={(v) => setLook({ brightness: v })} />
                <Text size="xs" c="dimmed">{t("look.angle")}</Text>
                <Slider size="sm" label={null} min={-180} max={180} step={5} value={look.angle} aria-label={t("look.angle")} onChange={(v) => setLook({ angle: v })} />
                <Switch size="xs" mt={4} checked={look.ao} label={t("look.ao")} onChange={(e) => setLook({ ao: e.currentTarget.checked })} />
                <Slider size="sm" label={null} min={0.2} max={2} step={0.05} disabled={!look.ao} value={look.aoStrength} aria-label={t("look.aoStrength")} onChange={(v) => setLook({ aoStrength: v })} />
                <Text size="xs" c="dimmed" mt={4}>{t("look.surface")}</Text>
                <SegmentedControl size="xs" fullWidth value={look.surface} onChange={(v) => setLook({ surface: v as ViewerLook["surface"] })} data={SURFACES.map((s) => ({ value: s, label: t(`look.surfaces.${s}`) }))} />
                <Button size="compact-xs" variant="default" mt={4} onClick={() => setLook(normalizeLook(null))}>{t("look.reset")}</Button>
              </Stack>
            </Menu.Dropdown>
          </Menu>
          <Menu position="left-start" offset={8} shadow="md" withinPortal closeOnItemClick={false}>
            <Menu.Target>
              <ActionIcon {...tool(overhangOn || healthOn || findingsOn || probeOn || measuring || locating || layersOn)} title={t("analysis.title")} aria-label={t("analysis.title")}>
                <Icon name="scan" size={18} />
              </ActionIcon>
            </Menu.Target>
            <Menu.Dropdown miw={200}>
              {(
                [
                  ["overhang", overhangOn, () => setOverhangOn((v) => !v)],
                  ["health", healthOn, () => setHealthOn((v) => !v)],
                  ["findings", findingsOn, () => setFindingsOn((v) => !v)],
                  ["probe", probeOn, () => setProbeOn((v) => !v)],
                  ["measure", measuring, () => toggleEdit("measure")],
                  ["locate", locating, () => toggleEdit("locate")],
                  ["layers", layersOn, () => setLayersOn((v) => !v)],
                ] as const
              ).map(([id, on, toggle]) => (
                <Menu.Item key={id} role="menuitemcheckbox" aria-checked={on} c={on ? "var(--accent)" : undefined} bg={on ? "var(--accent-soft)" : undefined} onClick={toggle} title={t(`analysis.${id}Hint`)}>
                  {t(`analysis.${id}`)}
                </Menu.Item>
              ))}
            </Menu.Dropdown>
          </Menu>
          <ActionIcon {...tool(printView)} onClick={onTogglePrintView} title={t("preview.printView")} aria-label={t("preview.printView")}>
            <Icon name="supports" size={18} />
          </ActionIcon>
          {onPlate && (
            <ActionIcon {...tool(rotateOn)} onClick={() => setRotateOn(!rotateOn)} title={t("preview.rotate")} aria-label={t("preview.rotate")}>
              <Icon name="rotate" size={18} />
            </ActionIcon>
          )}
          {supOn && printView && (
            <ActionIcon {...tool(editSup)} onClick={() => toggleEdit("supports")} title={t("preview.editSupports")} aria-label={t("preview.editSupports")}>
              <Icon name="plus" size={18} />
            </ActionIcon>
          )}
          {onPlate && (
            <>
              <ActionIcon {...tool(editMode === "zoneBlock")} onClick={() => toggleEdit("zoneBlock")} title={t("preview.zone.paintBlock")} aria-label={t("preview.zone.paintBlock")}>
                <Icon name="eraser" size={18} />
              </ActionIcon>
              <ActionIcon {...tool(editMode === "zoneForce")} onClick={() => toggleEdit("zoneForce")} title={t("preview.zone.paintForce")} aria-label={t("preview.zone.paintForce")}>
                <Icon name="sparkle" size={18} />
              </ActionIcon>
            </>
          )}
          {sprueOn && showLayout && (
            <ActionIcon {...tool(editSprue)} onClick={() => toggleEdit("sprue")} title={t("preview.moveSprue")} aria-label={t("preview.moveSprue")}>
              <Icon name="sprue" size={18} />
            </ActionIcon>
          )}
          <Divider mx={4} />
          {severalParts && (
            <ActionIcon {...tool(r.partColors)} onClick={() => onPatchRender({ partColors: !r.partColors })} title={t("preview.partColors")} aria-label={t("preview.partColors")}>
              <Icon name="palette" size={18} />
            </ActionIcon>
          )}
          {project.files.length > 1 && (
            <ActionIcon {...tool(solo)} onClick={() => setSolo(!solo)} title={t("preview.solo")} aria-label={t("preview.solo")}>
              <Icon name="cube" size={18} />
            </ActionIcon>
          )}
          <ActionIcon {...tool(grid)} onClick={() => setGrid(!grid)} title={t("preview.grid")} aria-label={t("preview.grid")}>
            <Icon name="grid" size={18} />
          </ActionIcon>
          <ActionIcon {...tool(dimensions)} onClick={() => setDimensions(!dimensions)} title={t("preview.dimensions")} aria-label={t("preview.dimensions")}>
            <Icon name="ruler" size={18} />
          </ActionIcon>
          <ActionIcon {...tool(axes)} onClick={() => setAxes(!axes)} title={t("preview.axes")} aria-label={t("preview.axes")}>
            <Icon name="axes" size={18} />
          </ActionIcon>
          <ActionIcon {...tool(cut)} onClick={() => setCut(!cut)} title={t("preview.section")} aria-label={t("preview.section")}>
            <Icon name="section" size={18} />
          </ActionIcon>
          {onAnnotated && (
            <ActionIcon {...tool(annotate)} onClick={() => setAnnotate(!annotate)} title={t("annotate.title")} aria-label={t("annotate.title")}>
              <Icon name="pen" size={18} />
            </ActionIcon>
          )}
          <ActionIcon variant="subtle" color="gray" size={compact ? 40 : 34} onClick={capture} title={t("preview.capture")} aria-label={t("preview.capture")}>
            <Icon name="camera" size={18} />
          </ActionIcon>
          <ActionIcon {...tool(turntable)} onClick={() => setTurntable(!turntable)} title={t("preview.turntable")} aria-label={t("preview.turntable")}>
            <Icon name="rotate" size={18} />
          </ActionIcon>
        </Stack>
      </Box>

      {cut && (
        <Group data-vp-ui gap={6} px={8} py={6} wrap="nowrap" pos="absolute" left={12} bottom={52} {...floating} style={{ ...floating.style, zIndex: 5 }} onPointerDown={(e) => e.stopPropagation()}>
          {(["x", "y", "z"] as const).map((a) => (
            <Button key={a} size="compact-xs" variant={section.axis === a ? "filled" : "default"} onClick={() => setSection({ ...section, axis: a })}>
              {a.toUpperCase()}
            </Button>
          ))}
          <Slider w={160} size="sm" label={null} min={0} max={1} step={0.005} value={section.t} aria-label={t("preview.section")} onChange={(v) => setSection({ ...section, t: v })} />
          <Button size="compact-xs" variant={section.flip ? "filled" : "default"} aria-pressed={section.flip} onClick={() => setSection({ ...section, flip: !section.flip })}>
            {t("preview.sectionFlip")}
          </Button>
        </Group>
      )}

      {render.status === "error" && render.error && (
        <Group role="alert" gap={8} wrap="nowrap" px={12} py={6} pos="absolute" top={12} left="50%" c="var(--bad)" fz={13} className="glass" bd="1px solid var(--bad)" style={{ transform: "translateX(-50%)", maxWidth: "calc(100% - 140px)", borderRadius: 8, zIndex: 4 }}>
          <Icon name="warn" size={15} />
          <span>
            {render.error.line ? t("preview.line", { line: render.error.line }) + ": " : ""}
            {render.error.message}
          </span>
        </Group>
      )}
      {render.status === "ok" && !render.mesh && (
        <Group px={12} py={6} pos="absolute" top={12} left="50%" fz={13} className="glass" style={{ transform: "translateX(-50%)", maxWidth: "calc(100% - 140px)", borderRadius: 8, zIndex: 4 }}>
          {t("preview.empty")}
        </Group>
      )}

      {console_ && (
        <Box component="ul" aria-label={t("preview.console")} m={0} px={12} py={6} bg="var(--code-bg)" bd="0 solid var(--border)" ff="monospace" fz={12} style={{ listStyle: "none", maxHeight: 140, overflow: "auto", borderTopWidth: 1, lineHeight: 1.5, flex: "none" }}>
          {render.diagnostics.map((d, i) => (
            <Box component="li" key={`d${i}`} c={d.severity === "error" ? "var(--bad)" : "var(--accent)"}>
              {d.line ? `${t("preview.line", { line: d.line })}: ` : ""}
              {d.message}
            </Box>
          ))}
          {render.echoes.map((e, i) => (
            <Box component="li" key={`e${i}`} c="dimmed">{e}</Box>
          ))}
        </Box>
      )}

    </Stack>
  );
}
