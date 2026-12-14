import type { Viewer } from "./Viewer";

/**
 * What the rest of the interface uses of a viewer: the public side of the WebGL `Viewer`. The simplified
 * `SoftViewer` (drawn on the CPU, for machines without WebGL) implements the same, so either can be shown.
 */
export type ViewerApi = { [K in keyof Viewer]: Viewer[K] };
