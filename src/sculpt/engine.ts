import * as THREE from "three";
import { INTERSECTED, MeshBVH, NOT_INTERSECTED } from "three-mesh-bvh";

/** The brushes. `grab` moves a patch with the pointer; the others work on the surface under it. */
export type BrushKind = "draw" | "smooth" | "grab" | "inflate" | "flatten";

export interface Brush {
  kind: BrushKind;
  /** In the mesh's own units. */
  radius: number;
  /** 0 to 1. */
  strength: number;
  /** Push in instead of out (draw, inflate). */
  invert: boolean;
  /** Mirror across the planes through the mesh's centre, per axis. */
  sym: [boolean, boolean, boolean];
}

export interface SurfaceHit {
  point: THREE.Vector3;
  /** Unit face normal. */
  normal: THREE.Vector3;
}

/** Positions and triangle indices of an indexed mesh with shared vertices. */
export interface IndexedMesh {
  pos: Float32Array;
  idx: Uint32Array;
}

// ---------------------------------------------------------------- STL in and out

/** Reads a binary or ASCII STL and welds coincident corners so the surface is one connected mesh. */
export function parseStl(buf: ArrayBuffer): IndexedMesh {
  const soup = isBinaryStl(buf) ? binaryTriangles(buf) : asciiTriangles(buf);
  return weld(soup);
}

function isBinaryStl(buf: ArrayBuffer): boolean {
  if (buf.byteLength < 84) return false;
  const n = new DataView(buf).getUint32(80, true);
  if (84 + n * 50 === buf.byteLength) return true;
  const head = new TextDecoder().decode(new Uint8Array(buf, 0, Math.min(buf.byteLength, 512)));
  return !(head.trimStart().startsWith("solid") && head.includes("facet"));
}

function binaryTriangles(buf: ArrayBuffer): Float32Array {
  const view = new DataView(buf);
  const n = view.getUint32(80, true);
  const out = new Float32Array(n * 9);
  for (let t = 0; t < n; t++) {
    const base = 84 + t * 50 + 12;
    for (let k = 0; k < 9; k++) out[t * 9 + k] = view.getFloat32(base + k * 4, true);
  }
  return out;
}

function asciiTriangles(buf: ArrayBuffer): Float32Array {
  const text = new TextDecoder().decode(buf);
  const out: number[] = [];
  const re = /vertex\s+(\S+)\s+(\S+)\s+(\S+)/g;
  for (let m = re.exec(text); m; m = re.exec(text)) out.push(+m[1], +m[2], +m[3]);
  return new Float32Array(out.slice(0, out.length - (out.length % 9)));
}

function weld(soup: Float32Array): IndexedMesh {
  const corners = soup.length / 3;
  const min = [Infinity, Infinity, Infinity];
  const max = [-Infinity, -Infinity, -Infinity];
  for (let i = 0; i < corners; i++) {
    for (let k = 0; k < 3; k++) {
      const v = soup[i * 3 + k];
      if (v < min[k]) min[k] = v;
      if (v > max[k]) max[k] = v;
    }
  }
  const diag = Math.hypot(max[0] - min[0], max[1] - min[1], max[2] - min[2]) || 1;
  const eps = diag * 1e-5;
  const seen = new Map<number, number>();
  const pos: number[] = [];
  const idx = new Uint32Array(corners);
  for (let i = 0; i < corners; i++) {
    const ix = Math.round((soup[i * 3] - min[0]) / eps);
    const iy = Math.round((soup[i * 3 + 1] - min[1]) / eps);
    const iz = Math.round((soup[i * 3 + 2] - min[2]) / eps);
    const key = (ix * 262144 + iy) * 262144 + iz;
    let v = seen.get(key);
    if (v === undefined) {
      v = pos.length / 3;
      seen.set(key, v);
      pos.push(soup[i * 3], soup[i * 3 + 1], soup[i * 3 + 2]);
    }
    idx[i] = v;
  }
  // collapsed triangles carry no surface and would only make zero-length normals
  const keep: number[] = [];
  for (let t = 0; t < corners; t += 3) {
    const a = idx[t], b = idx[t + 1], c = idx[t + 2];
    if (a !== b && b !== c && a !== c) keep.push(a, b, c);
  }
  return { pos: new Float32Array(pos), idx: new Uint32Array(keep) };
}

/** A binary STL of the mesh. */
export function toBinaryStl({ pos, idx }: IndexedMesh): Uint8Array<ArrayBuffer> {
  const n = idx.length / 3;
  const out = new Uint8Array(84 + n * 50);
  const view = new DataView(out.buffer);
  view.setUint32(80, n, true);
  for (let t = 0; t < n; t++) {
    const a = idx[t * 3] * 3, b = idx[t * 3 + 1] * 3, c = idx[t * 3 + 2] * 3;
    const ux = pos[b] - pos[a], uy = pos[b + 1] - pos[a + 1], uz = pos[b + 2] - pos[a + 2];
    const vx = pos[c] - pos[a], vy = pos[c + 1] - pos[a + 1], vz = pos[c + 2] - pos[a + 2];
    let nx = uy * vz - uz * vy, ny = uz * vx - ux * vz, nz = ux * vy - uy * vx;
    const l = Math.hypot(nx, ny, nz) || 1;
    nx /= l; ny /= l; nz /= l;
    let o = 84 + t * 50;
    for (const v of [nx, ny, nz]) { view.setFloat32(o, v, true); o += 4; }
    for (const base of [a, b, c]) for (let k = 0; k < 3; k++) { view.setFloat32(o, pos[base + k], true); o += 4; }
  }
  return out;
}

// ---------------------------------------------------------------- the sculpt mesh

type Undo =
  | { kind: "move"; idx: Uint32Array; old: Float32Array }
  | { kind: "topology"; pos: Float32Array; tris: Uint32Array };

interface GrabSet {
  verts: Uint32Array;
  weight: Float32Array;
  orig: Float32Array;
  sign: [number, number, number];
}

const MAX_UNDO = 40;
/** Subdividing past this many triangles would make strokes crawl. */
export const MAX_TRIANGLES = 2_000_000;

/** `(1 - t²)²`: 1 at the centre, 0 at the edge, smooth in between. */
const falloff = (t: number) => {
  const s = 1 - t * t;
  return s * s;
};

/**
 * A mesh being sculpted. Positions and normals live in typed arrays that the geometry shares, so a
 * dab moves vertices in place and only the vertices around it get new normals. Picking and
 * "which vertices are inside the brush" both go through a BVH that is refitted, not rebuilt.
 */
export class SculptMesh {
  geometry!: THREE.BufferGeometry;
  pos!: Float32Array;
  idx!: Uint32Array;
  private nor!: Float32Array;
  private bvh!: MeshBVH;
  private bvhStale = false;
  private nbrStart!: Uint32Array;
  private nbrList!: Uint32Array;
  private faceStart!: Uint32Array;
  private faceList!: Uint32Array;
  private mark!: Uint32Array;
  private stamp = 0;
  /** The mirror planes pass through here. */
  readonly center = new THREE.Vector3();
  /** Length of the bounding box diagonal. */
  diag = 1;

  private undos: Undo[] = [];
  private redos: Undo[] = [];
  private touched: Map<number, [number, number, number]> | null = null;
  private grabs: GrabSet[] = [];
  /** Called when the geometry object was replaced (subdivision, undoing one). */
  onGeometry: (() => void) | null = null;
  /** Counts every change, undo and redo included, so a return to the saved state still reads as changed. */
  private edits = 0;
  private savedAt = 0;

  constructor(mesh: IndexedMesh) {
    this.setMesh(mesh.pos, mesh.idx);
    const box = new THREE.Box3().setFromBufferAttribute(this.geometry.getAttribute("position") as THREE.BufferAttribute);
    box.getCenter(this.center);
    this.diag = Math.max(box.min.distanceTo(box.max), 1e-6);
  }

  get triangles() {
    return this.idx.length / 3;
  }
  get canUndo() {
    return this.undos.length > 0;
  }
  get canRedo() {
    return this.redos.length > 0;
  }
  get changed() {
    return this.edits !== this.savedAt;
  }
  markSaved() {
    this.savedAt = this.edits;
  }

  toStl() {
    return toBinaryStl(this);
  }

  dispose() {
    this.geometry.dispose();
  }

  // ---- building

  private setMesh(pos: Float32Array, idx: Uint32Array) {
    this.pos = pos;
    this.idx = idx;
    this.nor = new Float32Array(pos.length);
    const g = new THREE.BufferGeometry();
    g.setAttribute("position", new THREE.BufferAttribute(pos, 3).setUsage(THREE.DynamicDrawUsage));
    g.setAttribute("normal", new THREE.BufferAttribute(this.nor, 3).setUsage(THREE.DynamicDrawUsage));
    g.setIndex(new THREE.BufferAttribute(idx, 1));
    // The BVH reorders the index in place, so it is built before the adjacency that reads it.
    this.bvh = new MeshBVH(g);
    this.bvhStale = false;
    this.buildAdjacency();
    this.mark = new Uint32Array(pos.length / 3);
    this.stamp = 0;
    this.allNormals();
    g.computeBoundingSphere();
    g.computeBoundingBox();
    const old: THREE.BufferGeometry | undefined = this.geometry;
    this.geometry = g;
    old?.dispose();
  }

  private buildAdjacency() {
    const nv = this.pos.length / 3;
    const nt = this.idx.length / 3;
    const degree = new Uint32Array(nv + 1);
    const faces = new Uint32Array(nv + 1);
    for (let t = 0; t < nt; t++) {
      for (let k = 0; k < 3; k++) {
        degree[this.idx[t * 3 + k]] += 2;
        faces[this.idx[t * 3 + k]]++;
      }
    }
    const start = new Uint32Array(nv + 1);
    const fstart = new Uint32Array(nv + 1);
    for (let v = 0; v < nv; v++) {
      start[v + 1] = start[v] + degree[v];
      fstart[v + 1] = fstart[v] + faces[v];
    }
    const fill = start.slice(0, nv);
    const ffill = fstart.slice(0, nv);
    const list = new Uint32Array(start[nv]);
    const flist = new Uint32Array(fstart[nv]);
    for (let t = 0; t < nt; t++) {
      for (let k = 0; k < 3; k++) {
        const a = this.idx[t * 3 + k];
        list[fill[a]++] = this.idx[t * 3 + ((k + 1) % 3)];
        list[fill[a]++] = this.idx[t * 3 + ((k + 2) % 3)];
        flist[ffill[a]++] = t;
      }
    }
    // drop repeated neighbours in place
    const nstart = new Uint32Array(nv + 1);
    let w = 0;
    for (let v = 0; v < nv; v++) {
      const from = w;
      for (let i = start[v]; i < start[v + 1]; i++) {
        const x = list[i];
        let dup = false;
        for (let j = from; j < w; j++) if (list[j] === x) { dup = true; break; }
        if (!dup) list[w++] = x;
      }
      nstart[v + 1] = w;
    }
    this.nbrStart = nstart;
    this.nbrList = list.slice(0, w);
    this.faceStart = fstart;
    this.faceList = flist;
  }

  // ---- normals

  private vertexNormal(v: number) {
    let x = 0, y = 0, z = 0;
    const p = this.pos, idx = this.idx;
    for (let i = this.faceStart[v]; i < this.faceStart[v + 1]; i++) {
      const t = this.faceList[i] * 3;
      const a = idx[t] * 3, b = idx[t + 1] * 3, c = idx[t + 2] * 3;
      const ux = p[b] - p[a], uy = p[b + 1] - p[a + 1], uz = p[b + 2] - p[a + 2];
      const vx = p[c] - p[a], vy = p[c + 1] - p[a + 1], vz = p[c + 2] - p[a + 2];
      // the cross product's length is twice the area, so large faces weigh more
      x += uy * vz - uz * vy;
      y += uz * vx - ux * vz;
      z += ux * vy - uy * vx;
    }
    const l = Math.hypot(x, y, z) || 1;
    this.nor[v * 3] = x / l;
    this.nor[v * 3 + 1] = y / l;
    this.nor[v * 3 + 2] = z / l;
  }

  private allNormals() {
    for (let v = 0; v < this.pos.length / 3; v++) this.vertexNormal(v);
  }

  /** New normals for `moved` and everything that shares a face with them. */
  private renormal(moved: Iterable<number>) {
    const stamp = ++this.stamp;
    for (const v of moved) {
      if (this.mark[v] !== stamp) { this.mark[v] = stamp; this.vertexNormal(v); }
      for (let i = this.nbrStart[v]; i < this.nbrStart[v + 1]; i++) {
        const n = this.nbrList[i];
        if (this.mark[n] !== stamp) { this.mark[n] = stamp; this.vertexNormal(n); }
      }
    }
    this.geometry.getAttribute("position").needsUpdate = true;
    this.geometry.getAttribute("normal").needsUpdate = true;
    this.bvhStale = true;
  }

  private refit() {
    if (!this.bvhStale) return;
    this.bvh.refit();
    this.geometry.computeBoundingSphere();
    this.geometry.computeBoundingBox();
    this.bvhStale = false;
  }

  // ---- picking

  pick(ray: THREE.Ray): SurfaceHit | null {
    this.refit();
    const hit = this.bvh.raycastFirst(ray, THREE.DoubleSide);
    if (!hit || hit.faceIndex == null) return null;
    const t = hit.faceIndex * 3;
    const a = this.idx[t] * 3, b = this.idx[t + 1] * 3, c = this.idx[t + 2] * 3;
    const p = this.pos;
    const n = new THREE.Vector3(p[b] - p[a], p[b + 1] - p[a + 1], p[b + 2] - p[a + 2]).cross(
      new THREE.Vector3(p[c] - p[a], p[c + 1] - p[a + 1], p[c + 2] - p[a + 2]),
    );
    if (n.lengthSq() === 0) return null;
    n.normalize();
    // a ray can hit the inside of a face; the brush always works from the side that faces it
    if (n.dot(ray.direction) > 0) n.negate();
    return { point: hit.point.clone(), normal: n };
  }

  /** Vertices within `r` of `c`. */
  private within(c: THREE.Vector3, r: number): number[] {
    this.refit();
    const stamp = ++this.stamp;
    const out: number[] = [];
    const sphere = new THREE.Sphere(c, r);
    const r2 = r * r;
    const p = this.pos;
    this.bvh.shapecast({
      intersectsBounds: (box) => (box.intersectsSphere(sphere) ? INTERSECTED : NOT_INTERSECTED),
      intersectsTriangle: (_tri, triIndex) => {
        for (let k = 0; k < 3; k++) {
          const v = this.idx[triIndex * 3 + k];
          if (this.mark[v] === stamp) continue;
          this.mark[v] = stamp;
          const dx = p[v * 3] - c.x, dy = p[v * 3 + 1] - c.y, dz = p[v * 3 + 2] - c.z;
          if (dx * dx + dy * dy + dz * dz <= r2) out.push(v);
        }
        return false;
      },
    });
    return out;
  }

  // ---- strokes

  beginStroke() {
    this.touched = new Map();
  }

  endStroke() {
    const t = this.touched;
    this.touched = null;
    this.grabs = [];
    if (!t || t.size === 0) return;
    const idx = new Uint32Array(t.size);
    const old = new Float32Array(t.size * 3);
    let i = 0;
    for (const [v, o] of t) {
      idx[i] = v;
      old.set(o, i * 3);
      i++;
    }
    this.push({ kind: "move", idx, old });
  }

  private push(u: Undo) {
    this.undos.push(u);
    if (this.undos.length > MAX_UNDO) this.undos.shift();
    this.redos = [];
    this.edits++;
  }

  /** Remember a vertex's position before its first change in the stroke. */
  private remember(v: number) {
    if (this.touched && !this.touched.has(v)) this.touched.set(v, [this.pos[v * 3], this.pos[v * 3 + 1], this.pos[v * 3 + 2]]);
  }

  /** The mirrored copies of a spot, the spot itself first. */
  private mirrors(p: THREE.Vector3, n: THREE.Vector3, sym: Brush["sym"]) {
    let out = [{ p: p.clone(), n: n.clone(), sign: [1, 1, 1] as [number, number, number] }];
    for (let a = 0; a < 3; a++) {
      if (!sym[a]) continue;
      out = out.concat(
        out.map(({ p, n, sign }) => {
          const q = p.clone(), m = n.clone();
          const comp = ["x", "y", "z"][a] as "x" | "y" | "z";
          q[comp] = 2 * this.center[comp] - q[comp];
          m[comp] = -m[comp];
          const s = [...sign] as [number, number, number];
          s[a] = -s[a];
          return { p: q, n: m, sign: s };
        }),
      );
    }
    return out;
  }

  /** One application of a brush (not `grab`) at a surface spot. */
  dab(brush: Brush, hit: SurfaceHit) {
    const moved: number[] = [];
    for (const m of this.mirrors(hit.point, hit.normal, brush.sym)) this.dabAt(brush, m.p, m.n, moved);
    if (moved.length) this.renormal(moved);
  }

  private dabAt(brush: Brush, c: THREE.Vector3, faceN: THREE.Vector3, moved: number[]) {
    const R = brush.radius;
    const verts = this.within(c, R);
    if (!verts.length) return;
    const p = this.pos, nor = this.nor;
    const weight = new Float32Array(verts.length);
    // the brush's own direction: the surface normals under it, weighted by the falloff
    let ax = 0, ay = 0, az = 0, wsum = 0, cx = 0, cy = 0, cz = 0;
    for (let i = 0; i < verts.length; i++) {
      const v = verts[i];
      const d = Math.hypot(p[v * 3] - c.x, p[v * 3 + 1] - c.y, p[v * 3 + 2] - c.z);
      const w = falloff(d / R);
      weight[i] = w;
      ax += nor[v * 3] * w; ay += nor[v * 3 + 1] * w; az += nor[v * 3 + 2] * w;
      cx += p[v * 3] * w; cy += p[v * 3 + 1] * w; cz += p[v * 3 + 2] * w;
      wsum += w;
    }
    const n = new THREE.Vector3(ax, ay, az);
    if (n.lengthSq() < 1e-12) n.copy(faceN);
    n.normalize();
    const sign = brush.invert ? -1 : 1;
    const amount = brush.strength * R * 0.06;

    if (brush.kind === "smooth") {
      const next = new Float32Array(verts.length * 3);
      for (let i = 0; i < verts.length; i++) {
        const v = verts[i];
        const from = this.nbrStart[v], to = this.nbrStart[v + 1];
        if (to === from) { next.set([p[v * 3], p[v * 3 + 1], p[v * 3 + 2]], i * 3); continue; }
        let sx = 0, sy = 0, sz = 0;
        for (let j = from; j < to; j++) {
          const u = this.nbrList[j];
          sx += p[u * 3]; sy += p[u * 3 + 1]; sz += p[u * 3 + 2];
        }
        const k = Math.min(1, brush.strength * weight[i] * 0.8) / (to - from);
        next[i * 3] = p[v * 3] + (sx - p[v * 3] * (to - from)) * k;
        next[i * 3 + 1] = p[v * 3 + 1] + (sy - p[v * 3 + 1] * (to - from)) * k;
        next[i * 3 + 2] = p[v * 3 + 2] + (sz - p[v * 3 + 2] * (to - from)) * k;
      }
      for (let i = 0; i < verts.length; i++) {
        const v = verts[i];
        this.remember(v);
        p[v * 3] = next[i * 3]; p[v * 3 + 1] = next[i * 3 + 1]; p[v * 3 + 2] = next[i * 3 + 2];
        moved.push(v);
      }
      return;
    }

    const px = cx / (wsum || 1), py = cy / (wsum || 1), pz = cz / (wsum || 1);
    for (let i = 0; i < verts.length; i++) {
      const v = verts[i];
      const w = weight[i];
      // only the side facing the brush: the far wall of a thin part stays put
      const vn = nor[v * 3] * n.x + nor[v * 3 + 1] * n.y + nor[v * 3 + 2] * n.z;
      if (vn < 0.05) continue;
      this.remember(v);
      if (brush.kind === "draw") {
        p[v * 3] += n.x * amount * w * sign; p[v * 3 + 1] += n.y * amount * w * sign; p[v * 3 + 2] += n.z * amount * w * sign;
      } else if (brush.kind === "inflate") {
        p[v * 3] += nor[v * 3] * amount * w * sign; p[v * 3 + 1] += nor[v * 3 + 1] * amount * w * sign; p[v * 3 + 2] += nor[v * 3 + 2] * amount * w * sign;
      } else if (brush.kind === "flatten") {
        const off = (p[v * 3] - px) * n.x + (p[v * 3 + 1] - py) * n.y + (p[v * 3 + 2] - pz) * n.z;
        const k = Math.min(1, brush.strength * w * 0.5);
        p[v * 3] -= n.x * off * k; p[v * 3 + 1] -= n.y * off * k; p[v * 3 + 2] -= n.z * off * k;
      }
      moved.push(v);
    }
  }

  /** Picks up the patch under `hit` (and its mirrors) to be dragged with `moveGrab`. */
  beginGrab(brush: Brush, hit: SurfaceHit) {
    this.grabs = [];
    for (const m of this.mirrors(hit.point, hit.normal, brush.sym)) {
      const verts = this.within(m.p, brush.radius);
      if (!verts.length) continue;
      const weight = new Float32Array(verts.length);
      const orig = new Float32Array(verts.length * 3);
      verts.forEach((v, i) => {
        const d = Math.hypot(this.pos[v * 3] - m.p.x, this.pos[v * 3 + 1] - m.p.y, this.pos[v * 3 + 2] - m.p.z);
        weight[i] = falloff(d / brush.radius);
        orig.set([this.pos[v * 3], this.pos[v * 3 + 1], this.pos[v * 3 + 2]], i * 3);
        this.remember(v);
      });
      this.grabs.push({ verts: Uint32Array.from(verts), weight, orig, sign: m.sign });
    }
  }

  /** Moves the grabbed patch by `delta` from where it was picked up (mirrored copies move mirrored). */
  moveGrab(delta: THREE.Vector3) {
    const p = this.pos;
    const moved: number[] = [];
    for (const g of this.grabs) {
      for (let i = 0; i < g.verts.length; i++) {
        const v = g.verts[i];
        const w = g.weight[i];
        p[v * 3] = g.orig[i * 3] + delta.x * g.sign[0] * w;
        p[v * 3 + 1] = g.orig[i * 3 + 1] + delta.y * g.sign[1] * w;
        p[v * 3 + 2] = g.orig[i * 3 + 2] + delta.z * g.sign[2] * w;
        moved.push(v);
      }
    }
    if (moved.length) this.renormal(moved);
  }

  get grabbing() {
    return this.grabs.length > 0;
  }

  // ---- history

  undo() {
    const u = this.undos.pop();
    if (!u) return;
    this.redos.push(this.swap(u));
    this.edits++;
  }

  redo() {
    const u = this.redos.pop();
    if (!u) return;
    this.undos.push(this.swap(u));
    this.edits++;
  }

  /** Puts `u` back and returns what undoes that. */
  private swap(u: Undo): Undo {
    if (u.kind === "move") {
      const cur = new Float32Array(u.idx.length * 3);
      for (let i = 0; i < u.idx.length; i++) {
        const v = u.idx[i];
        cur.set([this.pos[v * 3], this.pos[v * 3 + 1], this.pos[v * 3 + 2]], i * 3);
        this.pos.set(u.old.subarray(i * 3, i * 3 + 3), v * 3);
      }
      this.renormal(u.idx);
      return { kind: "move", idx: u.idx, old: cur };
    }
    const back: Undo = { kind: "topology", pos: this.pos, tris: this.idx };
    this.setMesh(u.pos, u.tris);
    this.onGeometry?.();
    return back;
  }

  /** Splits every triangle in four (new corners at the edge midpoints) so there is more to sculpt with. */
  subdivide(): boolean {
    const nt = this.idx.length / 3;
    if (nt * 4 > MAX_TRIANGLES) return false;
    const pos = Array.from(this.pos);
    const mid = new Map<number, number>();
    const nv = this.pos.length / 3;
    const middle = (a: number, b: number) => {
      const key = a < b ? a * nv + b : b * nv + a;
      let m = mid.get(key);
      if (m === undefined) {
        m = pos.length / 3;
        mid.set(key, m);
        for (let k = 0; k < 3; k++) pos.push((this.pos[a * 3 + k] + this.pos[b * 3 + k]) / 2);
      }
      return m;
    };
    const out = new Uint32Array(nt * 12);
    for (let t = 0; t < nt; t++) {
      const a = this.idx[t * 3], b = this.idx[t * 3 + 1], c = this.idx[t * 3 + 2];
      const ab = middle(a, b), bc = middle(b, c), ca = middle(c, a);
      out.set([a, ab, ca, ab, b, bc, ca, bc, c, ab, bc, ca], t * 12);
    }
    this.push({ kind: "topology", pos: this.pos, tris: this.idx });
    this.setMesh(Float32Array.from(pos), out);
    this.onGeometry?.();
    return true;
  }
}
