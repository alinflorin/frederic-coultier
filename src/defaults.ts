import { freshBook } from "./chat/book";
import type { FcProject } from "./types";
import { DEFAULT_PRINTER_DEF, PRESET_BLUE_CAST_X_ONE } from "./print/presets";
import sampleScad from "./sample.scad?raw";
import sampleTestScad from "./sample.test.scad?raw";

export const DEFAULT_SETTINGS: FcProject["settings"] = {
  general: { name: "Untitled", notes: "", units: "mm" },
  material: { metal: "silver925", process: "casting" },
  render: {
    metalColor: "#cfd2d6",
    partColors: true,
    finish: "polished",
    shading: "shaded",
    orthographic: false,
    previewQuality: 48,
  },
  printing: {
    printer: DEFAULT_PRINTER_DEF.id,
    printerDef: DEFAULT_PRINTER_DEF,
    resin: { ...PRESET_BLUE_CAST_X_ONE },
    minWall: 0.6,
    tilt: 30,
    spin: 0,
    scale: 1,
    mirror: false,
    place: { x: 0, y: 0 },
    cut: null,
    zones: [],
    supports: {
      enabled: false,
      tipRadius: 0.2,
      baseRadius: 0.5,
      overhangAngle: 45,
      raftRadius: 3,
      raftThickness: 1,
      braceSpacing: 8,
      braceRadius: 0.35,
      towerSpan: 8,
      lift: 3,
    },
    hollow: { enabled: false, wall: 1, drain: 1 },
    sprue: false,
    sprueDiameter: 2,
    sprueLength: 5,
    sprueAt: null,
  },
  optimization: { simplify: false, keepPercent: 60, maxVolumeChange: 0.5 },
};

export function emptyProject(name: string): FcProject {
  return {
    formatVersion: 1,
    settings: { ...DEFAULT_SETTINGS, general: { ...DEFAULT_SETTINGS.general, name } },
    files: [],
    supports: { list: [], nextId: 1 },
    chats: freshBook(),
    history: [],
  };
}

/** A ready-made example so there is something to look at. */
export function sampleProject(): FcProject {
  return {
    ...emptyProject("Solitaire ring"),
    settings: {
      ...DEFAULT_SETTINGS,
      general: { ...DEFAULT_SETTINGS.general, name: "Solitaire ring", notes: "EU 54, 5 mm centre stone." },
    },
    files: [
      { name: "model.scad", text: sampleScad },
      { name: "model.test.scad", text: sampleTestScad },
    ],
  };
}
