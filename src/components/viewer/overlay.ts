// Pure helpers for what the viewer draws over the piece and for the pointer tools (no three.js here).
export type P3 = [number, number, number];

/** What the viewer draws in the piece's own (model) coordinates: line segments, and balls drawn as three rings each. */
export interface OverlayData {
  /** Pairs of points, flat: x0 y0 z0 x1 y1 z1 ... */
  segments?: ArrayLike<number>;
  balls?: { at: P3; r: number }[];
  color: string;
}

/** Closed loops (a layer's outline) as flat segment pairs. */
export function loopsToSegments(loops: P3[][]): number[] {
  const out: number[] = [];
  for (const loop of loops) {
    for (let i = 0; i < loop.length; i++) {
      const a = loop[i];
      const b = loop[(i + 1) % loop.length];
      out.push(a[0], a[1], a[2], b[0], b[1], b[2]);
    }
  }
  return out;
}

/** Three orthogonal rings (about X, Y and Z) per ball, as flat segment pairs. */
export function ballRings(balls: { at: P3; r: number }[], steps = 20): number[] {
  const out: number[] = [];
  for (const { at, r } of balls) {
    for (let axis = 0; axis < 3; axis++) {
      const [u, v] = [(axis + 1) % 3, (axis + 2) % 3];
      for (let k = 0; k < steps; k++) {
        const pt = (i: number): P3 => {
          const a = (i / steps) * Math.PI * 2;
          const p: P3 = [at[0], at[1], at[2]];
          p[u] += Math.cos(a) * r;
          p[v] += Math.sin(a) * r;
          return p;
        };
        out.push(...pt(k), ...pt(k + 1));
      }
    }
  }
  return out;
}

/** Painting a zone drops a ball when the brush has moved at least `spacing` radii from the last one (0.7 keeps them overlapping). */
export function paintStep(last: P3 | null, p: P3, r: number, spacing = 0.7): boolean {
  return !last || Math.hypot(p[0] - last[0], p[1] - last[1], p[2] - last[2]) >= r * spacing;
}

/** Degrees into -180..180. */
export const wrapDeg = (v: number) => ((((v + 180) % 360) + 360) % 360) - 180;

/** The tilt a ring drag may reach, degrees about X. */
export const clampTilt = (v: number) => Math.max(0, Math.min(90, v));

/** The new value of a ring parameter after the pointer turned by `delta` degrees. */
export function ringValue(param: "tilt" | "spin", start: number, delta: number): number {
  const v = Math.round(start + delta);
  return param === "tilt" ? clampTilt(v) : wrapDeg(v);
}

/** The smallest signed angle (radians) from `a0` to `a1`. */
export const angleDelta = (a0: number, a1: number) => ((a1 - a0 + Math.PI * 3) % (Math.PI * 2)) - Math.PI;

/** Rounds a plate offset to a tenth of a millimetre. */
export const snap01 = (v: number) => Math.round(v * 10) / 10;

/** The cut plane as a quad (flat corners) and a short arrow pointing into the part that is kept, in model coordinates. */
export function cutGeometry(
  cut: { axis: "x" | "y" | "z"; at: number; keep: "low" | "high" },
  lo: P3,
  hi: P3,
): { quad: P3[]; arrow: [P3, P3] } {
  const i = { x: 0, y: 1, z: 2 }[cut.axis];
  const [u, v] = [(i + 1) % 3, (i + 2) % 3];
  const pad = (k: number) => Math.max(1, (hi[k] - lo[k]) * 0.1);
  const corner = (a: number, b: number): P3 => {
    const p: P3 = [0, 0, 0];
    p[i] = cut.at;
    p[u] = a;
    p[v] = b;
    return p;
  };
  const [u0, u1, v0, v1] = [lo[u] - pad(u), hi[u] + pad(u), lo[v] - pad(v), hi[v] + pad(v)];
  const mid = corner((u0 + u1) / 2, (v0 + v1) / 2);
  const tip: P3 = [...mid];
  tip[i] += (cut.keep === "high" ? 1 : -1) * Math.max(2, (hi[i] - lo[i]) * 0.15);
  return { quad: [corner(u0, v0), corner(u1, v0), corner(u1, v1), corner(u0, v1)], arrow: [mid, tip] };
}
