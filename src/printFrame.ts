import type { FcProject } from "./types";

type V3 = [number, number, number];
type Printing = FcProject["settings"]["printing"];

/** What turns the piece as modelled into the piece as printed (the same maths as `src-tauri/src/xform.rs` and supports.rs). */
export interface Orient {
  tilt: number;
  spin: number;
  scale: number;
  mirror: boolean;
  place: { x: number; y: number };
}

const rad = (d: number) => (d * Math.PI) / 180;

/** The orientation of a project; without supports the piece stays as modelled (like the tilt). */
export function orientOf(pr: Printing, on = pr.supports.enabled): Orient {
  return on
    ? { tilt: pr.tilt, spin: pr.spin, scale: pr.scale, mirror: pr.mirror, place: pr.place }
    : { tilt: 0, spin: 0, scale: 1, mirror: false, place: { x: 0, y: 0 } };
}

/** A model point in the print frame, without the lift: mirror, turn about Z, scale, tilt about X, then the placing offset. */
export function printPoint(p: V3, o: Orient): V3 {
  const [c, s] = [Math.cos(rad(o.spin)), Math.sin(rad(o.spin))];
  const px = o.mirror ? -p[0] : p[0];
  const [x, y, z] = [o.scale * (px * c - p[1] * s), o.scale * (px * s + p[1] * c), o.scale * p[2]];
  const [st, ct] = [Math.sin(rad(o.tilt)), Math.cos(rad(o.tilt))];
  return [x + o.place.x, y * ct - z * st + o.place.y, y * st + z * ct];
}

/** A point of the print frame (the lift taken off) back in model coordinates. */
export function unprintPoint(q: V3, o: Orient): V3 {
  const [st, ct] = [Math.sin(rad(o.tilt)), Math.cos(rad(o.tilt))];
  const [y, z] = [q[1] - o.place.y, q[2]];
  const [a, b, d] = [(q[0] - o.place.x) / o.scale, (y * ct + z * st) / o.scale, (-y * st + z * ct) / o.scale];
  const [c, s] = [Math.cos(rad(o.spin)), Math.sin(rad(o.spin))];
  const px = a * c + b * s;
  return [o.mirror ? -px : px, -a * s + b * c, d];
}

/** The direction the print builds upwards, in model coordinates. */
export function upOf(o: Pick<Orient, "tilt" | "spin" | "mirror">): V3 {
  const s = Math.sin(rad(o.tilt));
  const x = Math.sin(rad(o.spin)) * s;
  return [o.mirror ? -x : x, Math.cos(rad(o.spin)) * s, Math.cos(rad(o.tilt))];
}
