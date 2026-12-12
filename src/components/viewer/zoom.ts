export type P3 = [number, number, number];

/**
 * Zooming towards a point: the camera and the orbit target are both scaled about `point` by `factor`
 * (below 1 = closer), so the point stays where it is on screen. The camera-to-target distance `dist` is
 * kept within `min`..`max`, which may shrink the step; the factor really used is returned.
 */
export function zoomToward(pos: P3, target: P3, point: P3, factor: number, dist: number, min: number, max: number): { pos: P3; target: P3; factor: number } {
  const f = dist > 0 ? Math.min(Math.max(dist * factor, min), max) / dist : 1;
  const scale = (p: P3): P3 => [point[0] + (p[0] - point[0]) * f, point[1] + (p[1] - point[1]) * f, point[2] + (p[2] - point[2]) * f];
  return { pos: scale(pos), target: scale(target), factor: f };
}

/** The factor one wheel event asks for (below 1 = in): a touchpad pinch (ctrl) is finer, lines and pages are scaled to pixels. */
export function wheelFactor(deltaY: number, deltaMode: number, ctrl: boolean): number {
  const px = deltaMode === 1 ? deltaY * 16 : deltaMode === 2 ? deltaY * 400 : deltaY;
  return Math.exp(Math.max(-300, Math.min(300, px)) * (ctrl ? 0.01 : 0.0015));
}
