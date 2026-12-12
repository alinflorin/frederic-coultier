/** A resin's print settings. The app ships none by itself (exposure is measured per resin and printer). */
export interface Resin {
  name: string;
  layerHeight: number;
  exposure: number;
  bottomExposure: number;
  bottomLayers: number;
  liftDistance: number;
  liftSpeed: number;
  retractSpeed: number;
}

/**
 * No resin is built into a project: exposure and lift depend on the resin and the printer, so the user picks one from
 * the library (`set printing.resin.preset=NAME`, or the library section) or sets the numbers. Until then they are empty
 * and slicing refuses.
 */
export const DEFAULT_RESIN: Resin = {
  name: "",
  layerHeight: 0.05,
  exposure: 0,
  bottomExposure: 0,
  bottomLayers: 0,
  liftDistance: 0,
  liftSpeed: 60,
  retractSpeed: 100,
};

/** What a resin still lacks before it can be sliced (empty when it is ready). */
export function resinMissing(r: Resin): string[] {
  const need: [keyof Resin, string][] = [
    ["name", "name"],
    ["exposure", "exposure"],
    ["bottomExposure", "bottomExposure"],
    ["bottomLayers", "bottomLayers"],
    ["liftDistance", "liftDistance"],
  ];
  return need.filter(([k]) => !r[k]).map(([, n]) => `printing.resin.${n}`);
}
