import * as THREE from "three";
import type { Health } from "../../api";
import type { MeshBuf } from "./geometry";
import { MESH_HEADER } from "./geometry";
import { measure, type Measurement, type P3 } from "./measure";
import type { OverlayData } from "./overlay";
import type {
  CaptureOptions,
  Captured,
  CutPlane,
  OverhangView,
  PlaceEvent,
  Pin,
  Probe,
  Section,
  ViewName,
  ViewerStats,
  ViewerStyle,
  ViewerTool,
} from "./Viewer";
import type { ViewerLook } from "./look";

/**
 * A simplified 3D view drawn on the CPU, for machines where WebGL is unavailable: a z-buffer triangle rasterizer on a 2D
 * canvas. It shows the piece shaded, with its edges, the floor grid, orbit / pan / zoom, probing and pictures. What needs
 * the GPU (shadows, ambient occlusion, reflections, anti-aliasing) is left out, and the editing tools of the print view
 * (placing, painting) are not offered here.
 */

const FOV = 30;
const TAN_HALF = Math.tan(THREE.MathUtils.degToRad(FOV / 2));
const VIEW_DIR: Record<ViewName, THREE.Vector3> = {
  front: new THREE.Vector3(0, -1, 0),
  back: new THREE.Vector3(0, 1, 0),
  left: new THREE.Vector3(-1, 0, 0),
  right: new THREE.Vector3(1, 0, 0),
  top: new THREE.Vector3(0, -0.0001, 1),
  bottom: new THREE.Vector3(0, -0.0001, -1),
  iso: new THREE.Vector3(1, -1.15, 0.85),
};
const SUPPORT_COLOR = "#d9893b";
const SPRUE_COLOR = "#cfc7b8";
const MAX_PICK_TRIS = 2_000_000;
/** More than this and the picture is drawn at half size while the view moves. */
const HEAVY_TRIS = 300_000;

interface Item {
  kind: "model" | "support" | "sprue" | "part" | "import";
  /** The file that made a part. */
  file?: string;
  color: string;
  pos: Float32Array;
  nor: Float32Array;
  idx: Uint32Array | null;
  tris: number;
  edges: Float32Array | null;
  // per-frame scratch
  sx: Float32Array;
  sy: Float32Array;
  iz: Float32Array;
  dd: Float32Array;
  ss: Float32Array;
  min: [number, number, number];
  max: [number, number, number];
}

const colorCache = new Map<string, [number, number, number]>();
function rgbOf(css: string): [number, number, number] {
  const hit = colorCache.get(css);
  if (hit) return hit;
  let out: [number, number, number] = [200, 200, 200];
  const m = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(css.trim());
  if (m) {
    const h = m[1].length === 3 ? m[1].replace(/./g, (c) => c + c) : m[1];
    out = [parseInt(h.slice(0, 2), 16), parseInt(h.slice(2, 4), 16), parseInt(h.slice(4, 6), 16)];
  } else if (typeof document !== "undefined") {
    const c = document.createElement("canvas");
    c.width = c.height = 1;
    const g = c.getContext("2d");
    if (g) {
      g.fillStyle = css;
      g.fillRect(0, 0, 1, 1);
      const d = g.getImageData(0, 0, 1, 1).data;
      out = [d[0], d[1], d[2]];
    }
  }
  colorCache.set(css, out);
  return out;
}

function itemOf(kind: Item["kind"], color: string, pos: Float32Array, nor: Float32Array | null, idx: Uint32Array | null, edges: Float32Array | null, file?: string): Item | null {
  const nv = pos.length / 3;
  const tris = idx ? idx.length / 3 : Math.floor(nv / 3);
  if (!tris) return null;
  const normals = nor && nor.length === pos.length ? nor : vertexNormals(pos, idx, tris);
  const min: [number, number, number] = [Infinity, Infinity, Infinity];
  const max: [number, number, number] = [-Infinity, -Infinity, -Infinity];
  for (let i = 0; i < pos.length; i += 3) {
    for (let k = 0; k < 3; k++) {
      const v = pos[i + k];
      if (v < min[k]) min[k] = v;
      if (v > max[k]) max[k] = v;
    }
  }
  return { kind, file, color, pos, nor: normals, idx, tris, edges, sx: new Float32Array(nv), sy: new Float32Array(nv), iz: new Float32Array(nv), dd: new Float32Array(nv), ss: new Float32Array(nv), min, max };
}

/** Smooth normals from the faces, for meshes that come without (imported ones). */
function vertexNormals(pos: Float32Array, idx: Uint32Array | null, tris: number): Float32Array {
  const n = new Float32Array(pos.length);
  for (let t = 0; t < tris; t++) {
    const a = (idx ? idx[t * 3] : t * 3) * 3;
    const b = (idx ? idx[t * 3 + 1] : t * 3 + 1) * 3;
    const c = (idx ? idx[t * 3 + 2] : t * 3 + 2) * 3;
    const ux = pos[b] - pos[a], uy = pos[b + 1] - pos[a + 1], uz = pos[b + 2] - pos[a + 2];
    const vx = pos[c] - pos[a], vy = pos[c + 1] - pos[a + 1], vz = pos[c + 2] - pos[a + 2];
    const nx = uy * vz - uz * vy, ny = uz * vx - ux * vz, nz = ux * vy - uy * vx;
    for (const i of [a, b, c]) {
      n[i] += nx;
      n[i + 1] += ny;
      n[i + 2] += nz;
    }
  }
  for (let i = 0; i < n.length; i += 3) {
    const l = Math.hypot(n[i], n[i + 1], n[i + 2]) || 1;
    n[i] /= l;
    n[i + 1] /= l;
    n[i + 2] /= l;
  }
  return n;
}

/** The backend's mesh payload (see `geometry.ts`) as drawable arrays: views over the payload, nothing is copied. */
function parseMesh(m: MeshBuf, kind: Item["kind"], color: string, file?: string): { item: Item; volume: number } | null {
  if (m.length <= MESH_HEADER) return null;
  const [nv, nt, indexed, ne] = new Uint32Array(m.buf, m.offset, 4);
  if (!nt) return null;
  const volume = new Float32Array(m.buf, m.offset + 16, 1)[0];
  let at = m.offset + MESH_HEADER;
  const pos = new Float32Array(m.buf, at, nv * 3);
  at += nv * 12;
  const nor = new Float32Array(m.buf, at, nv * 3);
  at += nv * 12;
  let idx: Uint32Array | null = null;
  if (indexed) {
    idx = new Uint32Array(m.buf, at, nt * 3);
    at += nt * 12;
  }
  const edges = ne ? new Float32Array(m.buf, at, ne * 3) : null;
  const item = itemOf(kind, color, pos, nor, idx, edges, file);
  return item ? { item, volume } : null;
}

interface Cam {
  target: THREE.Vector3;
  dir: THREE.Vector3; // from the target towards the eye
  dist: number;
  ortho: boolean;
}

interface Frame {
  w: number;
  h: number;
  px: Uint32Array;
  zb: Float32Array;
  eye: THREE.Vector3;
  r: THREE.Vector3;
  u: THREE.Vector3;
  f: THREE.Vector3;
  scale: number; // pixels per unit of view-space x/y at depth 1 (perspective) or per unit (orthographic)
  ortho: boolean;
  /** Orthographic depth is stored as zk - depth, so that nearer is larger like 1/depth. */
  zk: number;
}

export class SoftViewer {
  onPlace: ((e: PlaceEvent) => void) | null = null;
  onPaint: ((p: P3 | null) => void) | null = null;
  /** The interface shows a note when it is this viewer. */
  readonly soft = true;

  private canvas = document.createElement("canvas");
  private ctx: CanvasRenderingContext2D;
  private ro: ResizeObserver;
  private raf = 0;
  private timer = 0;
  private disposed = false;

  private main: Item | null = null;
  private supports: Item | null = null;
  private sprue: Item | null = null;
  private parts: Item[] = [];
  private imports: Item[] = [];
  private solo: string | null = null;
  private shownMesh: MeshBuf | null = null;
  private stats: ViewerStats | null = null;
  private section: Section | null = null;
  private overlays = new Map<string, OverlayData>();
  private measurePts: P3[] = [];

  private style: ViewerStyle = { metalColor: "#d6b25e", roughness: 0.3, display: "shaded", ortho: false, grid: true, dimensions: false, axes: false, turntable: false };
  private cam: Cam = { target: new THREE.Vector3(), dir: VIEW_DIR.iso.clone().normalize(), dist: 100, ortho: false };
  private center = new THREE.Vector3();
  private radius = 10;
  private boxMin = new THREE.Vector3();
  private boxMax = new THREE.Vector3();
  private hasBox = false;
  private frame = new THREE.Matrix4();
  private frameInv = new THREE.Matrix4();
  private up = new THREE.Vector3(0, 0, 1);

  private orientCbs = new Set<(q: THREE.Quaternion) => void>();
  private tween: { t0: number; dur: number; fromDir: THREE.Vector3; toDir: THREE.Vector3; fromDist: number; toDist: number; fromT: THREE.Vector3; toT: THREE.Vector3 } | null = null;
  private dirty = true;
  private moving = false;
  private lastTick = 0;
  private drag: { x: number; y: number; pan: boolean; pointer: number } | null = null;
  private size = { w: 1, h: 1 };

  constructor(private host: HTMLElement) {
    const ctx = this.canvas.getContext("2d");
    if (!ctx) throw new Error("No 2D canvas");
    this.ctx = ctx;
    Object.assign(this.canvas.style, { display: "block", width: "100%", height: "100%", touchAction: "none", cursor: "grab" });
    host.prepend(this.canvas);
    this.ro = new ResizeObserver(() => this.resize());
    this.ro.observe(host);
    this.resize();
    this.canvas.addEventListener("pointerdown", this.onDown);
    this.canvas.addEventListener("pointermove", this.onMove);
    this.canvas.addEventListener("pointerup", this.onUp);
    this.canvas.addEventListener("pointercancel", this.onUp);
    this.canvas.addEventListener("wheel", this.onWheel, { passive: false });
    this.canvas.addEventListener("dblclick", () => this.fit());
    this.canvas.addEventListener("contextmenu", (e) => e.preventDefault());
    this.loop = this.loop.bind(this);
    this.raf = requestAnimationFrame(this.loop);
  }

  // ---- public API (the same as the WebGL viewer's) ----

  onOrient(cb: (q: THREE.Quaternion) => void) {
    this.orientCbs.add(cb);
    cb(this.quaternion());
    return () => void this.orientCbs.delete(cb);
  }

  setLook(_look: ViewerLook) {
    void _look; // the lighting presets and matcaps need the GPU
  }

  setStyle(s: ViewerStyle) {
    const was = this.style;
    this.style = s;
    if (this.cam.ortho !== s.ortho) this.cam.ortho = s.ortho;
    if (was.metalColor !== s.metalColor || was.singleColor !== s.singleColor) this.recolor();
    this.dirty = true;
  }

  setParts(parts: { file: string; mesh: MeshBuf; color: string }[] | null) {
    this.parts = [];
    for (const p of parts ?? []) {
      const m = parseMesh(p.mesh, "part", p.color, p.file);
      if (m) this.parts.push(m.item);
    }
    this.recolor();
    this.updateBounds(false);
    this.dirty = true;
  }

  setImports(items: { name: string; pos: Float32Array; idx: Uint32Array }[]) {
    this.imports = [];
    for (const it of items) {
      const m = itemOf("import", "#b9b2a6", it.pos, null, it.idx, null);
      if (m) this.imports.push(m);
    }
    this.updateBounds(!this.main);
    this.dirty = true;
  }

  setSolo(file: string | null) {
    this.solo = file;
    this.updateBounds(false);
    this.dirty = true;
  }

  setSection(s: Section | null) {
    this.section = s;
    this.dirty = true;
  }

  setMesh(mesh: MeshBuf | null, supports: MeshBuf | null = null, sprue: MeshBuf | null = null): ViewerStats | null {
    if (this.main && this.shownMesh && mesh === this.shownMesh) {
      this.setSupports(supports, sprue);
      return this.stats;
    }
    const first = !this.hasBox;
    this.shownMesh = mesh;
    this.main = null;
    this.stats = null;
    const p = mesh ? parseMesh(mesh, "model", this.style.metalColor) : null;
    if (p) {
      this.main = p.item;
      const s: [number, number, number] = [p.item.max[0] - p.item.min[0], p.item.max[1] - p.item.min[1], p.item.max[2] - p.item.min[2]];
      this.stats = { size: s, tris: p.item.tris, metalVolumeMm3: p.volume };
    }
    this.setSupports(supports, sprue);
    this.updateBounds(first);
    this.dirty = true;
    return this.stats;
  }

  private setSupports(supports: MeshBuf | null, sprue: MeshBuf | null) {
    this.supports = (supports && parseMesh(supports, "support", SUPPORT_COLOR)?.item) || null;
    this.sprue = (sprue && parseMesh(sprue, "sprue", SPRUE_COLOR)?.item) || null;
    this.dirty = true;
  }

  /** The first thing under a screen position, in scene coordinates. */
  pick(clientX: number, clientY: number): { kind: "model" | "support"; point: [number, number, number] } | null {
    const h = this.cast(clientX, clientY);
    return h ? { kind: h.kind, point: h.point } : null;
  }

  probe(clientX: number, clientY: number): Probe | null {
    const h = this.cast(clientX, clientY);
    if (!h) return null;
    const p = new THREE.Vector3(...h.point).applyMatrix4(this.frameInv);
    const n = new THREE.Vector3(...h.normal);
    return {
      kind: h.kind,
      point: h.point,
      model: [p.x, p.y, p.z],
      normal: h.normal,
      thickness: null,
      incline: THREE.MathUtils.radToDeg(Math.acos(THREE.MathUtils.clamp(n.dot(this.up), -1, 1))),
    };
  }

  setFrame(o: { tilt: number; spin: number; scale: number; mirror: boolean; place: [number, number] }, lift: number) {
    const deg = THREE.MathUtils.degToRad;
    this.frame
      .makeTranslation(o.place[0], o.place[1], lift)
      .multiply(new THREE.Matrix4().makeRotationX(deg(o.tilt)))
      .multiply(new THREE.Matrix4().makeRotationZ(deg(o.spin)))
      .multiply(new THREE.Matrix4().makeScale(o.mirror ? -o.scale : o.scale, o.scale, o.scale));
    this.frameInv.copy(this.frame).invert();
  }

  setTool(_t: ViewerTool) {
    void _t; // placing and painting on the plate are not offered here: a drag always turns the view
  }

  setBed(_size: P3 | null) {
    void _size;
  }

  setOverlay(key: string, d: OverlayData | null) {
    if (d) this.overlays.set(key, d);
    else this.overlays.delete(key);
    this.dirty = true;
  }

  setCutPlane(_cut: CutPlane | null) {
    void _cut;
  }

  setBuildUp(up: P3) {
    this.up.set(...up).normalize();
  }

  setOverhang(_o: OverhangView | null) {
    void _o;
  }

  setHealth(_h: Health | null) {
    void _h;
  }

  setPins(_pins: Pin[] | null) {
    void _pins;
  }

  focus(model: P3) {
    const p = new THREE.Vector3(...model).applyMatrix4(this.frame);
    this.animateTo(this.cam.dir.clone(), this.cam.dist, p);
  }

  setMeasure(points: P3[]): Measurement | null {
    this.measurePts = points;
    this.dirty = true;
    return measure(points);
  }

  setView(name: ViewName, animate = true) {
    this.goTo(VIEW_DIR[name].clone().normalize(), this.center, animate);
  }

  fit(animate = true) {
    this.goTo(this.cam.dir.clone(), this.center, animate);
  }

  capture(o: CaptureOptions): Captured {
    if (!this.hasBox) throw new Error("There is nothing to show: the model is empty.");
    this.tween = null;
    const w = Math.max(16, Math.round(o.width ?? 1200));
    const h = Math.max(16, Math.round(o.height ?? 900));
    const savedCam = { target: this.cam.target.clone(), dir: this.cam.dir.clone(), dist: this.cam.dist, ortho: this.cam.ortho };
    const savedStyle = this.style;
    const savedSection = this.section;
    const savedColor = this.style.metalColor;
    try {
      if (o.view) this.cam.dir.copy(VIEW_DIR[o.view]).normalize();
      if (o.azimuth !== undefined || o.elevation !== undefined) {
        const cur = this.angles();
        const az = THREE.MathUtils.degToRad(o.azimuth ?? THREE.MathUtils.radToDeg(cur.az));
        const el = THREE.MathUtils.degToRad(Math.min(90, Math.max(-90, o.elevation ?? THREE.MathUtils.radToDeg(cur.el))));
        this.cam.dir.set(Math.sin(az) * Math.cos(el), -Math.cos(az) * Math.cos(el), Math.sin(el)).normalize();
        if (Math.abs(this.cam.dir.z) > 0.9999) this.cam.dir.y = this.cam.dir.z > 0 ? -0.0001 : 0.0001;
      }
      this.cam.target.copy(o.target ? new THREE.Vector3(...o.target) : this.center);
      this.cam.dist = this.fitDist(w, h) / Math.max(0.05, o.zoom ?? 1);
      if (o.orthographic !== undefined) this.cam.ortho = o.orthographic;
      this.style = { ...this.style, grid: o.grid ?? false, metalColor: o.metalColor ?? this.style.metalColor, display: o.shading ?? this.style.display };
      if ("section" in o) this.section = o.section ?? null;
      if (o.metalColor && o.metalColor !== savedColor) this.recolor();
      const c = document.createElement("canvas");
      c.width = w;
      c.height = h;
      const g = c.getContext("2d")!;
      const img = g.createImageData(w, h);
      this.draw(img, w, h);
      g.putImageData(img, 0, 0);
      let out = c;
      const bg = o.background ?? "transparent";
      if (bg !== "transparent") {
        out = document.createElement("canvas");
        out.width = w;
        out.height = h;
        const og = out.getContext("2d")!;
        og.fillStyle = bg;
        og.fillRect(0, 0, w, h);
        og.drawImage(c, 0, 0);
      }
      return { png: out.toDataURL("image/png").split(",")[1], width: w, height: h };
    } finally {
      this.cam.target.copy(savedCam.target);
      this.cam.dir.copy(savedCam.dir);
      this.cam.dist = savedCam.dist;
      this.cam.ortho = savedCam.ortho;
      this.style = savedStyle;
      this.section = savedSection;
      if (o.metalColor && o.metalColor !== savedColor) this.recolor();
      this.dirty = true;
    }
  }

  dispose() {
    this.disposed = true;
    cancelAnimationFrame(this.raf);
    clearTimeout(this.timer);
    this.ro.disconnect();
    this.canvas.remove();
    this.orientCbs.clear();
  }

  // ---- scene ----

  /** The items that are drawn now. */
  private visible(): Item[] {
    const out: Item[] = [];
    if (this.parts.length > 1) {
      for (const p of this.parts) if (!this.solo || p.file === this.solo) out.push(p);
    } else if (this.main) out.push(this.main);
    if (this.supports) out.push(this.supports);
    if (this.sprue) out.push(this.sprue);
    out.push(...this.imports);
    return out;
  }

  private colorFor(it: Item): [number, number, number] {
    if (it.kind === "model") return rgbOf(this.style.metalColor);
    if (it.kind === "part") return rgbOf(this.style.singleColor ? this.style.metalColor : it.color);
    return rgbOf(it.color);
  }

  private recolor() {
    this.dirty = true;
  }

  private updateBounds(refit: boolean) {
    const items = this.visible().filter((i) => i.kind !== "support" && i.kind !== "sprue");
    const all = items.length ? items : this.visible();
    this.hasBox = all.length > 0;
    if (!this.hasBox) {
      this.boxMin.set(0, 0, 0);
      this.boxMax.set(0, 0, 0);
      return;
    }
    this.boxMin.set(Infinity, Infinity, Infinity);
    this.boxMax.set(-Infinity, -Infinity, -Infinity);
    for (const i of all) {
      this.boxMin.min(new THREE.Vector3(...i.min));
      this.boxMax.max(new THREE.Vector3(...i.max));
    }
    this.center.addVectors(this.boxMin, this.boxMax).multiplyScalar(0.5);
    this.radius = Math.max(this.boxMin.distanceTo(this.boxMax) / 2, 0.5);
    if (refit) {
      this.cam.target.copy(this.center);
      this.cam.dist = this.fitDist(this.size.w, this.size.h);
    }
  }

  private fitDist(w: number, h: number): number {
    const aspect = w / Math.max(1, h);
    const half = aspect >= 1 ? TAN_HALF : TAN_HALF * aspect;
    return (this.radius / half) * 1.08;
  }

  // ---- camera ----

  private basis(c: Cam = this.cam) {
    const f = c.dir.clone().negate();
    const zAxis = new THREE.Vector3(0, 0, 1);
    let r = new THREE.Vector3().crossVectors(f, zAxis);
    if (r.lengthSq() < 1e-10) r = new THREE.Vector3(1, 0, 0);
    r.normalize();
    const u = new THREE.Vector3().crossVectors(r, f).normalize();
    return { r, u, f };
  }

  private quaternion(): THREE.Quaternion {
    const { r, u, f } = this.basis();
    return new THREE.Quaternion().setFromRotationMatrix(new THREE.Matrix4().makeBasis(r, u, f.clone().negate()));
  }

  private angles() {
    const d = this.cam.dir;
    return { az: Math.atan2(d.x, -d.y), el: Math.asin(THREE.MathUtils.clamp(d.z, -1, 1)) };
  }

  private emitOrient() {
    if (!this.orientCbs.size) return;
    const q = this.quaternion();
    for (const cb of this.orientCbs) cb(q);
  }

  private goTo(dir: THREE.Vector3, target: THREE.Vector3, animate: boolean) {
    this.animateTo(dir, this.fitDist(this.size.w, this.size.h), target, animate);
  }

  private animateTo(dir: THREE.Vector3, dist: number, target: THREE.Vector3, animate = true) {
    if (!animate) {
      this.cam.dir.copy(dir).normalize();
      this.cam.dist = dist;
      this.cam.target.copy(target);
      this.tween = null;
      this.dirty = true;
      this.emitOrient();
      return;
    }
    this.tween = { t0: performance.now(), dur: 260, fromDir: this.cam.dir.clone(), toDir: dir.clone().normalize(), fromDist: this.cam.dist, toDist: dist, fromT: this.cam.target.clone(), toT: target.clone() };
    this.moving = true;
    this.dirty = true;
  }

  private stepTween(now: number) {
    const tw = this.tween;
    if (!tw) return;
    const k = Math.min(1, (now - tw.t0) / tw.dur);
    const e = k * k * (3 - 2 * k);
    this.cam.dir.copy(tw.fromDir).lerp(tw.toDir, e);
    if (this.cam.dir.lengthSq() < 1e-6) this.cam.dir.copy(tw.toDir);
    this.cam.dir.normalize();
    this.cam.dist = tw.fromDist + (tw.toDist - tw.fromDist) * e;
    this.cam.target.copy(tw.fromT).lerp(tw.toT, e);
    this.emitOrient();
    this.dirty = true;
    if (k >= 1) this.tween = null;
  }

  // ---- interaction ----

  private onDown = (e: PointerEvent) => {
    if ((e.target as HTMLElement).closest?.("[data-vp-ui]")) return;
    this.tween = null;
    this.drag = { x: e.clientX, y: e.clientY, pan: e.button === 2 || e.shiftKey || e.button === 1, pointer: e.pointerId };
    this.canvas.setPointerCapture?.(e.pointerId);
    this.canvas.style.cursor = "grabbing";
  };

  private onMove = (e: PointerEvent) => {
    const d = this.drag;
    if (!d || d.pointer !== e.pointerId) return;
    const dx = e.clientX - d.x;
    const dy = e.clientY - d.y;
    d.x = e.clientX;
    d.y = e.clientY;
    if (d.pan) {
      const { r, u } = this.basis();
      const per = (2 * this.cam.dist * TAN_HALF) / Math.max(1, this.size.h);
      this.cam.target.addScaledVector(r, -dx * per).addScaledVector(u, dy * per);
    } else {
      const a = this.angles();
      const az = a.az - dx * 0.007;
      const el = THREE.MathUtils.clamp(a.el + dy * 0.007, -1.54, 1.54);
      this.cam.dir.set(Math.sin(az) * Math.cos(el), -Math.cos(az) * Math.cos(el), Math.sin(el)).normalize();
      this.emitOrient();
    }
    this.touch();
  };

  private onUp = (e: PointerEvent) => {
    if (this.drag?.pointer === e.pointerId) {
      this.drag = null;
      this.canvas.style.cursor = "grab";
      this.canvas.releasePointerCapture?.(e.pointerId);
    }
  };

  private onWheel = (e: WheelEvent) => {
    if ((e.target as HTMLElement).closest?.("[data-vp-ui]")) return;
    e.preventDefault();
    this.tween = null;
    this.cam.dist = THREE.MathUtils.clamp(this.cam.dist * Math.exp(e.deltaY * 0.0015), this.radius * 0.15, this.radius * 60);
    this.touch();
  };

  /** The view is moving: drawn at a lower cost until it rests. */
  private touch() {
    this.moving = true;
    this.dirty = true;
    clearTimeout(this.timer);
    this.timer = window.setTimeout(() => {
      this.moving = false;
      this.dirty = true;
    }, 160);
  }

  private resize() {
    const r = this.host.getBoundingClientRect();
    this.size = { w: Math.max(1, Math.round(r.width)), h: Math.max(1, Math.round(r.height)) };
    this.dirty = true;
  }

  // ---- drawing ----

  private loop(now: number) {
    if (this.disposed) return;
    this.raf = requestAnimationFrame(this.loop);
    const dt = Math.min(0.1, (now - (this.lastTick || now)) / 1000);
    this.lastTick = now;
    if (this.tween) this.stepTween(now);
    if (this.style.turntable && !this.drag) {
      const a = this.angles();
      const az = a.az + dt * 0.5;
      this.cam.dir.set(Math.sin(az) * Math.cos(a.el), -Math.cos(az) * Math.cos(a.el), Math.sin(a.el)).normalize();
      this.emitOrient();
      this.touch();
    }
    if (!this.dirty) return;
    this.dirty = false;
    const tris = this.visible().reduce((n, i) => n + i.tris, 0);
    const rest = Math.min(window.devicePixelRatio || 1, 2);
    const ratio = this.moving ? (tris > HEAVY_TRIS ? 0.5 : Math.min(1, rest)) : rest;
    const w = Math.max(1, Math.round(this.size.w * ratio));
    const h = Math.max(1, Math.round(this.size.h * ratio));
    if (this.canvas.width !== w || this.canvas.height !== h) {
      this.canvas.width = w;
      this.canvas.height = h;
    }
    const img = this.ctx.createImageData(w, h);
    this.draw(img, w, h);
    this.ctx.putImageData(img, 0, 0);
  }

  private makeFrame(img: ImageData, w: number, h: number): Frame {
    const { r, u, f } = this.basis();
    const eye = this.cam.target.clone().addScaledVector(this.cam.dir, this.cam.dist);
    const ortho = this.cam.ortho;
    const scale = ortho ? h / 2 / (this.cam.dist * TAN_HALF) : h / 2 / TAN_HALF;
    return { w, h, px: new Uint32Array(img.data.buffer), zb: new Float32Array(w * h), eye, r, u, f, scale, ortho, zk: this.cam.dist + this.radius * 4 };
  }

  private draw(img: ImageData, w: number, h: number) {
    const fr = this.makeFrame(img, w, h);
    const items = this.visible();
    const wire = this.style.display === "wireframe";
    const edges = this.style.display === "edges" || wire;
    for (const it of items) {
      this.project(it, fr);
      if (!wire) this.fillItem(it, fr);
    }
    if (edges) for (const it of items) this.drawEdges(it, fr, wire);
    if (this.style.grid) this.drawGrid(fr);
    this.drawOverlays(fr);
  }

  /** Screen position, 1/depth and lighting of every vertex. */
  private project(it: Item, fr: Frame) {
    const { pos, nor, sx, sy, iz, dd, ss } = it;
    const { eye, r, u, f, w, h, scale, ortho, zk } = fr;
    const ex = eye.x, ey = eye.y, ez = eye.z;
    const cx = w / 2, cy = h / 2;
    // light directions in view space (x right, y up, z forward; the viewer is at -z)
    const L1 = [-0.42, 0.52, -0.74];
    const L2 = [0.62, -0.28, -0.73];
    const Hh = normalize3([L1[0], L1[1], L1[2] - 1]);
    const nv = pos.length / 3;
    for (let i = 0; i < nv; i++) {
      const k = i * 3;
      const px = pos[k] - ex, py = pos[k + 1] - ey, pz = pos[k + 2] - ez;
      const vx = px * r.x + py * r.y + pz * r.z;
      const vy = px * u.x + py * u.y + pz * u.z;
      const vz = px * f.x + py * f.y + pz * f.z;
      if (ortho) {
        sx[i] = cx + vx * scale;
        sy[i] = cy - vy * scale;
      } else {
        const z = vz > 1e-3 ? vz : 1e-3;
        sx[i] = cx + (vx / z) * scale;
        sy[i] = cy - (vy / z) * scale;
      }
      iz[i] = vz > 1e-3 ? (ortho ? Math.max(1e-6, zk - vz) : 1 / vz) : 0;
      // normal in view space, turned towards the viewer
      const nx0 = nor[k], ny0 = nor[k + 1], nz0 = nor[k + 2];
      let nx = nx0 * r.x + ny0 * r.y + nz0 * r.z;
      let ny = nx0 * u.x + ny0 * u.y + nz0 * u.z;
      let nz = nx0 * f.x + ny0 * f.y + nz0 * f.z;
      if (nz > 0) {
        nx = -nx;
        ny = -ny;
        nz = -nz;
      }
      const d1 = Math.max(0, nx * L1[0] + ny * L1[1] + nz * L1[2]);
      const d2 = Math.max(0, nx * L2[0] + ny * L2[1] + nz * L2[2]);
      const facing = -nz;
      const rim = (1 - facing) * (1 - facing);
      dd[i] = 0.2 + 0.62 * d1 + 0.22 * d2 + 0.1 * rim + 0.12 * facing;
      const sp = Math.max(0, nx * Hh[0] + ny * Hh[1] + nz * Hh[2]);
      ss[i] = Math.pow(sp, 36) * 0.55;
    }
  }

  private fillItem(it: Item, fr: Frame) {
    const { idx, tris, sx, sy, iz, dd, ss, pos } = it;
    const [br, bg, bb] = this.colorFor(it);
    const sec = this.section && this.hasBox ? this.sectionPlane() : null;
    for (let t = 0; t < tris; t++) {
      const a = idx ? idx[t * 3] : t * 3;
      const b = idx ? idx[t * 3 + 1] : t * 3 + 1;
      const c = idx ? idx[t * 3 + 2] : t * 3 + 2;
      if (iz[a] <= 0 || iz[b] <= 0 || iz[c] <= 0) continue;
      if (sec) {
        const m = (pos[a * 3 + sec.k] + pos[b * 3 + sec.k] + pos[c * 3 + sec.k]) / 3;
        if (sec.flip ? m > sec.at : m < sec.at) continue;
      }
      fillTriangle(fr, sx[a], sy[a], sx[b], sy[b], sx[c], sy[c], iz[a], iz[b], iz[c], dd[a], dd[b], dd[c], ss[a], ss[b], ss[c], br, bg, bb);
    }
  }

  private sectionPlane() {
    const s = this.section!;
    const k = s.axis === "x" ? 0 : s.axis === "y" ? 1 : 2;
    const lo = [this.boxMin.x, this.boxMin.y, this.boxMin.z][k];
    const hi = [this.boxMax.x, this.boxMax.y, this.boxMax.z][k];
    return { k, at: lo + (hi - lo) * s.t, flip: s.flip };
  }

  private drawEdges(it: Item, fr: Frame, all: boolean): void {
    const col = packRgba(36, 32, 30, 255);
    if (it.edges && !all) {
      const e = it.edges;
      for (let i = 0; i + 5 < e.length; i += 6) this.line3(fr, e[i], e[i + 1], e[i + 2], e[i + 3], e[i + 4], e[i + 5], col, true);
      return;
    }
    // wireframe: the triangle sides (feature edges only, for a piece too big to draw them all)
    if (it.tris > 150_000 && it.edges) return this.drawEdges(it, fr, false);
    const { idx, tris, sx, sy, iz } = it;
    for (let t = 0; t < tris; t++) {
      const a = idx ? idx[t * 3] : t * 3;
      const b = idx ? idx[t * 3 + 1] : t * 3 + 1;
      const c = idx ? idx[t * 3 + 2] : t * 3 + 2;
      if (iz[a] <= 0 || iz[b] <= 0 || iz[c] <= 0) continue;
      line2(fr, sx[a], sy[a], iz[a], sx[b], sy[b], iz[b], col, true);
      line2(fr, sx[b], sy[b], iz[b], sx[c], sy[c], iz[c], col, true);
      line2(fr, sx[c], sy[c], iz[c], sx[a], sy[a], iz[a], col, true);
    }
  }

  /** A line between two scene points. */
  private line3(fr: Frame, ax: number, ay: number, az: number, bx: number, by: number, bz: number, color: number, depth: boolean) {
    const a = this.screen(fr, ax, ay, az);
    const b = this.screen(fr, bx, by, bz);
    if (!a || !b) return;
    line2(fr, a[0], a[1], a[2], b[0], b[1], b[2], color, depth);
  }

  private screen(fr: Frame, x: number, y: number, z: number): [number, number, number] | null {
    const { eye, r, u, f, w, h, scale, ortho, zk } = fr;
    const px = x - eye.x, py = y - eye.y, pz = z - eye.z;
    const vx = px * r.x + py * r.y + pz * r.z;
    const vy = px * u.x + py * u.y + pz * u.z;
    const vz = px * f.x + py * f.y + pz * f.z;
    if (vz <= 1e-3) return null;
    return ortho ? [w / 2 + vx * scale, h / 2 - vy * scale, Math.max(1e-6, zk - vz)] : [w / 2 + (vx / vz) * scale, h / 2 - (vy / vz) * scale, 1 / vz];
  }

  private drawGrid(fr: Frame) {
    if (!this.hasBox) return;
    const z = this.boxMin.z;
    const span = this.radius * 2.6;
    const raw = span / 10;
    const mag = Math.pow(10, Math.floor(Math.log10(raw)));
    const step = [1, 2, 5, 10].map((m) => m * mag).find((s) => s >= raw) ?? raw;
    const n = Math.ceil(span / step);
    const cx = Math.round(this.center.x / step) * step;
    const cy = Math.round(this.center.y / step) * step;
    const col = packRgba(128, 124, 118, 120);
    for (let i = -n; i <= n; i++) {
      this.line3(fr, cx + i * step, cy - n * step, z, cx + i * step, cy + n * step, z, col, true);
      this.line3(fr, cx - n * step, cy + i * step, z, cx + n * step, cy + i * step, z, col, true);
    }
  }

  private drawOverlays(fr: Frame) {
    const draw = (d: OverlayData) => {
      const [r, g, b] = rgbOf(d.color);
      const col = packRgba(r, g, b, 255);
      const s = d.segments;
      if (s) for (let i = 0; i + 5 < s.length; i += 6) this.line3(fr, s[i], s[i + 1], s[i + 2], s[i + 3], s[i + 4], s[i + 5], col, false);
      for (const ball of d.balls ?? []) {
        const p = this.screen(fr, ball.at[0], ball.at[1], ball.at[2]);
        if (!p) continue;
        const rad = Math.max(2.5, ball.r * (fr.ortho ? fr.scale : fr.scale * p[2]));
        disc(fr, p[0], p[1], rad, col);
      }
    };
    for (const d of this.overlays.values()) draw(d);
    const m = this.measurePts.map((p) => new THREE.Vector3(...p).applyMatrix4(this.frame));
    const col = packRgba(56, 189, 248, 255);
    for (let i = 0; i + 1 < m.length; i++) this.line3(fr, m[i].x, m[i].y, m[i].z, m[i + 1].x, m[i + 1].y, m[i + 1].z, col, false);
    for (const p of m) {
      const s = this.screen(fr, p.x, p.y, p.z);
      if (s) disc(fr, s[0], s[1], 4 * (fr.w / Math.max(1, this.size.w)), col);
    }
  }

  // ---- picking ----

  /** The nearest triangle under a screen position (scene coordinates), by testing the triangles. */
  private cast(clientX: number, clientY: number): { kind: "model" | "support"; point: [number, number, number]; normal: [number, number, number] } | null {
    const items = this.visible().filter((i) => i.kind !== "sprue");
    if (!items.length || items.reduce((n, i) => n + i.tris, 0) > MAX_PICK_TRIS) return null;
    const rect = this.canvas.getBoundingClientRect();
    const nx = ((clientX - rect.left) / rect.width) * 2 - 1;
    const ny = -(((clientY - rect.top) / rect.height) * 2 - 1);
    const { r, u, f } = this.basis();
    const aspect = rect.width / Math.max(1, rect.height);
    const eye = this.cam.target.clone().addScaledVector(this.cam.dir, this.cam.dist);
    const o = eye.clone();
    const d = f.clone();
    if (this.cam.ortho) {
      const hh = this.cam.dist * TAN_HALF;
      o.addScaledVector(r, nx * hh * aspect).addScaledVector(u, ny * hh);
    } else d.addScaledVector(r, nx * TAN_HALF * aspect).addScaledVector(u, ny * TAN_HALF).normalize();
    const sec = this.section && this.hasBox ? this.sectionPlane() : null;
    let best = Infinity;
    let hit: { kind: "model" | "support"; point: [number, number, number]; normal: [number, number, number] } | null = null;
    for (const it of items) {
      const { pos, idx, tris } = it;
      for (let t = 0; t < tris; t++) {
        const a = (idx ? idx[t * 3] : t * 3) * 3;
        const b = (idx ? idx[t * 3 + 1] : t * 3 + 1) * 3;
        const c = (idx ? idx[t * 3 + 2] : t * 3 + 2) * 3;
        if (sec) {
          const m = (pos[a + sec.k] + pos[b + sec.k] + pos[c + sec.k]) / 3;
          if (sec.flip ? m > sec.at : m < sec.at) continue;
        }
        const e1x = pos[b] - pos[a], e1y = pos[b + 1] - pos[a + 1], e1z = pos[b + 2] - pos[a + 2];
        const e2x = pos[c] - pos[a], e2y = pos[c + 1] - pos[a + 1], e2z = pos[c + 2] - pos[a + 2];
        const px = d.y * e2z - d.z * e2y, py = d.z * e2x - d.x * e2z, pz = d.x * e2y - d.y * e2x;
        const det = e1x * px + e1y * py + e1z * pz;
        if (Math.abs(det) < 1e-12) continue;
        const inv = 1 / det;
        const tx = o.x - pos[a], ty = o.y - pos[a + 1], tz = o.z - pos[a + 2];
        const uu = (tx * px + ty * py + tz * pz) * inv;
        if (uu < 0 || uu > 1) continue;
        const qx = ty * e1z - tz * e1y, qy = tz * e1x - tx * e1z, qz = tx * e1y - ty * e1x;
        const vv = (d.x * qx + d.y * qy + d.z * qz) * inv;
        if (vv < 0 || uu + vv > 1) continue;
        const dist = (e2x * qx + e2y * qy + e2z * qz) * inv;
        if (dist <= 0 || dist >= best) continue;
        best = dist;
        let nxx = e1y * e2z - e1z * e2y, nyy = e1z * e2x - e1x * e2z, nzz = e1x * e2y - e1y * e2x;
        const l = Math.hypot(nxx, nyy, nzz) || 1;
        nxx /= l;
        nyy /= l;
        nzz /= l;
        if (nxx * d.x + nyy * d.y + nzz * d.z > 0) {
          nxx = -nxx;
          nyy = -nyy;
          nzz = -nzz;
        }
        hit = { kind: it.kind === "support" ? "support" : "model", point: [o.x + d.x * dist, o.y + d.y * dist, o.z + d.z * dist], normal: [nxx, nyy, nzz] };
      }
    }
    return hit;
  }
}

// ---- rasterizing ----

function normalize3(v: number[]): number[] {
  const l = Math.hypot(v[0], v[1], v[2]) || 1;
  return [v[0] / l, v[1] / l, v[2] / l];
}

const LITTLE = new Uint8Array(new Uint32Array([1]).buffer)[0] === 1;
function packRgba(r: number, g: number, b: number, a: number): number {
  return LITTLE ? ((a << 24) | (b << 16) | (g << 8) | r) >>> 0 : ((r << 24) | (g << 16) | (b << 8) | a) >>> 0;
}

/** A triangle with Gouraud shading and a depth test (larger 1/depth is nearer). */
function fillTriangle(
  fr: Frame,
  x0: number, y0: number, x1: number, y1: number, x2: number, y2: number,
  z0: number, z1: number, z2: number,
  d0: number, d1: number, d2: number,
  s0: number, s1: number, s2: number,
  br: number, bg: number, bb: number,
) {
  const { w, h, px, zb } = fr;
  const area = (x1 - x0) * (y2 - y0) - (y1 - y0) * (x2 - x0);
  if (!area || !isFinite(area)) return;
  let minX = Math.floor(Math.min(x0, x1, x2));
  let maxX = Math.ceil(Math.max(x0, x1, x2));
  let minY = Math.floor(Math.min(y0, y1, y2));
  let maxY = Math.ceil(Math.max(y0, y1, y2));
  if (maxX < 0 || maxY < 0 || minX >= w || minY >= h) return;
  if (minX < 0) minX = 0;
  if (minY < 0) minY = 0;
  if (maxX > w - 1) maxX = w - 1;
  if (maxY > h - 1) maxY = h - 1;
  const inv = 1 / area;
  const dx0 = (y1 - y2) * inv, dy0 = (x2 - x1) * inv;
  const dx1 = (y2 - y0) * inv, dy1 = (x0 - x2) * inv;
  const dx2 = (y0 - y1) * inv, dy2 = (x1 - x0) * inv;
  const sx0 = minX + 0.5, sy0 = minY + 0.5;
  let r0 = ((x2 - x1) * (sy0 - y1) - (y2 - y1) * (sx0 - x1)) * inv;
  let r1 = ((x0 - x2) * (sy0 - y2) - (y0 - y2) * (sx0 - x2)) * inv;
  let r2 = ((x1 - x0) * (sy0 - y0) - (y1 - y0) * (sx0 - x0)) * inv;
  const eps = -1e-5;
  for (let y = minY; y <= maxY; y++) {
    let l0 = r0, l1 = r1, l2 = r2;
    let o = y * w + minX;
    for (let x = minX; x <= maxX; x++, o++, l0 += dx0, l1 += dx1, l2 += dx2) {
      if (l0 < eps || l1 < eps || l2 < eps) continue;
      const z = l0 * z0 + l1 * z1 + l2 * z2;
      if (z <= zb[o]) continue;
      zb[o] = z;
      const d = l0 * d0 + l1 * d1 + l2 * d2;
      const s = (l0 * s0 + l1 * s1 + l2 * s2) * 255;
      const rr = br * d + s, gg = bg * d + s, bl = bb * d + s;
      px[o] = packRgba(rr > 255 ? 255 : rr, gg > 255 ? 255 : gg, bl > 255 ? 255 : bl, 255);
    }
    r0 += dy0;
    r1 += dy1;
    r2 += dy2;
  }
}

/** A line with an optional depth test (a small bias lets it sit on the surface it is part of). */
function line2(fr: Frame, ax: number, ay: number, az: number, bx: number, by: number, bz: number, color: number, depth: boolean) {
  const { w, h, px, zb } = fr;
  const n = Math.min(4000, Math.ceil(Math.max(Math.abs(bx - ax), Math.abs(by - ay))));
  if (!isFinite(n)) return;
  const alpha = (color >>> (LITTLE ? 24 : 0)) & 255;
  for (let i = 0; i <= n; i++) {
    const t = n ? i / n : 0;
    const x = Math.round(ax + (bx - ax) * t);
    const y = Math.round(ay + (by - ay) * t);
    if (x < 0 || y < 0 || x >= w || y >= h) continue;
    const o = y * w + x;
    if (depth) {
      const z = az + (bz - az) * t;
      if (z * 1.002 < zb[o]) continue;
    }
    if (alpha === 255) px[o] = color;
    else if ((px[o] >>> (LITTLE ? 24 : 0)) === 0 || alpha < 255) px[o] = blend(px[o], color, alpha / 255);
  }
}

function blend(under: number, over: number, a: number): number {
  const ua = (under >>> (LITTLE ? 24 : 0)) & 255;
  if (ua === 0) return over;
  const ch = (v: number, sh: number) => (v >>> sh) & 255;
  const mix = (sh: number) => Math.round(ch(under, sh) * (1 - a) + ch(over, sh) * a);
  return LITTLE ? ((255 << 24) | (mix(16) << 16) | (mix(8) << 8) | mix(0)) >>> 0 : ((mix(24) << 24) | (mix(16) << 16) | (mix(8) << 8) | 255) >>> 0;
}

function disc(fr: Frame, cx: number, cy: number, rad: number, color: number) {
  const { w, h, px } = fr;
  const r2 = rad * rad;
  for (let y = Math.max(0, Math.floor(cy - rad)); y <= Math.min(h - 1, Math.ceil(cy + rad)); y++) {
    for (let x = Math.max(0, Math.floor(cx - rad)); x <= Math.min(w - 1, Math.ceil(cx + rad)); x++) {
      if ((x - cx) * (x - cx) + (y - cy) * (y - cy) <= r2) px[y * w + x] = color;
    }
  }
}
