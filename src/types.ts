// Shape of the contents of a `.fc` project file. The container format itself
// (zip, sqlite, ...) is not decided yet; the UI only works with this model.

import type { PrinterDef } from "./print/printer";
import type { Resin } from "./print/resin";
import type { Units } from "./units";

export type Metal =
  | "silver925"
  | "gold14"
  | "gold18y"
  | "gold18r"
  | "gold18w"
  | "platinum"
  | "resin";

export type Finish = "polished" | "satin" | "matte";
/** A plane through the piece (model frame); the `keep` side is printed. */
export interface PrintCut {
  axis: "x" | "y" | "z";
  at: number;
  keep: "low" | "high";
}

/** A painted ball on the model surface (model frame) that steers the automatic supports. */
export interface Zone {
  id: number;
  x: number;
  y: number;
  z: number;
  r: number;
  kind: "block" | "force";
}

export type ShadingMode = "shaded" | "edges" | "wireframe" | "xray" | "matcap";
export type ExportFormat = "stl-bin" | "stl-ascii" | "obj" | "3mf";

export interface ProjectSettings {
  general: {
    name: string;
    notes: string;
    /** The unit lengths are shown and talked about in; the model itself stays in mm. */
    units: Units;
  };
  material: {
    metal: Metal;
    process: "direct" | "casting";
  };
  render: {
    metalColor: string;
    /** Several files make several parts: each in its own colour (else all in `metalColor`). */
    partColors: boolean;
    finish: Finish;
    shading: ShadingMode;
    orthographic: boolean;
    previewQuality: number; // $fn used while sketching
  };
  printing: {
    /** Id of `printerDef` (kept for old readers and display). */
    printer: string;
    /** The printer this project is for: a copy of the library entry, so the project never depends on the library. */
    printerDef: PrinterDef;
    /** The resin this project prints with (a copy; empty numbers until one is picked). */
    resin: Resin;
    minWall: number; // mm
    tilt: number; // degrees about X
    /** Turn about Z before the tilt, degrees. */
    spin: number;
    /** Uniform scale of the printed piece. */
    scale: number;
    /** Print the left/right mirror image (the other hand of a pair). */
    mirror: boolean;
    /** Where the piece stands on the plate: offset in x and y, mm. */
    place: { x: number; y: number };
    /** Plane cut (model frame): only one side of the plane is printed. */
    cut: PrintCut | null;
    /** Painted balls on the model: no automatic support inside a `block` one, supports wanted in a `force` one. */
    zones: Zone[];
    supports: {
      enabled: boolean;
      tipRadius: number;
      baseRadius: number;
      overhangAngle: number;
      raftRadius: number;
      raftThickness: number; // mm, 0 = no raft
      braceSpacing: number; // mm between levels of cross-bracing, 0 = free-standing pillars
      braceRadius: number; // mm
      towerSpan: number; // mm: contacts closer than this share one pillar, 0 = one pillar per contact
      lift: number; // mm between the piece and the plate
    };
    hollow: { enabled: boolean; wall: number; drain: number };
    sprue: boolean;
    sprueDiameter: number;
    sprueLength: number;
    /** Manual sprue spot in model coordinates; null = placed automatically. */
    sprueAt: [number, number, number] | null;
  };
  optimization: {
    simplify: boolean;
    keepPercent: number;
    maxVolumeChange: number; // percent
  };
}

export type ToolPart = { type: "text"; text: string } | { type: "image"; mime: string; data: string };

/** One use of a tool by the agent: what it asked and what came back. */
export interface ToolCall {
  id: string;
  name: string;
  input: string;
  output: ToolPart[];
  error: boolean;
  done: boolean;
}

/** One step of an answer, in the order it happened: a stretch of thinking, of the answer's text, or a tool call. */
export type Step = { type: "thought"; text: string } | { type: "text"; text: string } | { type: "tool"; call: ToolCall };

/** A share of a time window of the account's plan that is used up. */
export interface Limit {
  /** "5h", "weekly". */
  label: string;
  /** 0 to 100. */
  percent: number;
  /** Unix seconds when it starts over. */
  resetsAt: number | null;
}

/** A file attached to a message. */
export interface Attached {
  name: string;
  mime: string;
  /** Base64. */
  data?: string;
}

export interface ChatMessage {
  id: string;
  /** `note` is the app speaking (e.g. "conversation compacted"), not either side. */
  role: "user" | "assistant" | "note";
  text: string;
  /** User only: files sent along.  */
  files?: Attached[];
  /** Assistant only: what the agent thought while answering, if it showed it. */
  thinking?: string;
  /** Assistant only: the tools it used while answering, for display. */
  tools?: ToolCall[];
  /** Assistant only: its thinking and tool calls in the order they happened; replaces `thinking`, `tools` and the display of `text` when set. */
  steps?: Step[];
  /** Assistant only: summary of the change made to the source. */
  change?: { added: number; removed: number };
  /** Note only (`stepLimit`): how many steps the agent took before it was stopped. */
  limit?: number;
}

/** One conversation with an agent, and what the agent needs to carry on with it. */
export interface ChatLog {
  id: string;
  /** Shown in the list; made from the first question until there is one. */
  title: string;
  /** Milliseconds since 1970 of the last change. */
  updated: number;
  messages: ChatMessage[];
  /** The agent's own id for the conversation; only that agent can continue it. */
  session?: { engine: string; id: string };
  /** How much of the agent's memory the conversation takes up, as of its last answer. */
  context?: { engine: string; used: number; window: number };
  /** What was kept when the conversation was compacted. */
  summary?: string;
  /** Compact this conversation by itself when its memory fills up; off unless set. */
  autoCompact?: boolean;
}

/** All the conversations of a project. Saved in the .fc file, and also kept by the app. */
export interface ChatBook {
  /** The one on show. */
  active: string;
  list: ChatLog[];
}

/** One support contact point, in the model's own coordinates. */
export interface Support {
  id: number;
  x: number;
  y: number;
  z: number;
  source: "auto" | "manual";
  tip?: number;
}

export interface SupportsData {
  list: Support[];
  nextId: number;
}

/** One source file of a project. */
export interface SourceFile {
  name: string;
  text: string;
}

export type SnapshotKind = "manual" | "save" | "agent" | "restore";

/** One saved state of the design: what is needed to put it back. */
export interface Snapshot {
  id: string;
  kind: SnapshotKind;
  /** Name given by the user, or what the app was about to do ("Before agent change"). */
  label: string;
  /** Milliseconds since 1970. */
  time: number;
  files: SourceFile[];
  settings: ProjectSettings;
  supports: SupportsData;
}

export interface FcProject {
  formatVersion: 1;
  settings: ProjectSettings;
  /** The source files in tab order; the extension of each tells which engine compiles it. */
  files: SourceFile[];
  supports: SupportsData;
  /** Saved whole in the file, attachments and tool results included. */
  chats: ChatBook;
  /** Version history, oldest first. Saved in the file. */
  history: Snapshot[];
}
