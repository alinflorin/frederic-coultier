import type { P3 } from "./zoom";

/**
 * Keeps a pan from losing the model: the orbit target is held inside the model's bounding box grown by `margin`
 * on every side (the viewer uses about one bounding radius). Returns the shift to add to the camera and the target.
 */
export function panShift(target: P3, min: P3, max: P3, margin: number): P3 {
  const d = (v: number, lo: number, hi: number) => (v < lo - margin ? lo - margin - v : v > hi + margin ? hi + margin - v : 0);
  return [d(target[0], min[0], max[0]), d(target[1], min[1], max[1]), d(target[2], min[2], max[2])];
}
