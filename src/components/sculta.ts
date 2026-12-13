import { StreamLanguage } from "@codemirror/language";
import { tokenHighlighting } from "./openscad";

// Sculta-Pipe (https://github.com/wrong-nebula/sculta): `name = prim(...) | op(...)`, `#` comments, no braces, no semicolons.
const KEYWORDS = new Set(["def", "for", "in", "range", "True", "False", "true", "false"]);
const PRIMITIVES = new Set([
  "box", "cyl", "cone", "sphere", "icosphere", "torus", "pipe", "revolve", "extrude2d", "loft", "sheet", "gear",
  "arc_tube", "tube", "thread", "text3d", "bezier", "nurbs", "bspline", "sweep", "load", "load_solid", "load_scene",
]);
const OPS = new Set([
  "add", "union", "cut", "sub", "diff", "intersect", "bevel", "shell", "extrude", "inset", "subsurf", "subdiv",
  "move", "translate", "rot", "rotate", "scale", "align_z0", "align", "on", "place_on", "mirror",
  "pattern_linear", "pattern_radial", "array", "radial", "mat", "material", "color", "decimate", "lod", "smooth",
  "flat", "solidify", "deform", "unwrap", "uv", "tangents", "decal_anchor", "anchor", "vcolor", "bake_color",
  "remesh", "bisect", "pivot", "group", "inst", "units", "clearance", "section", "features", "checkpoint",
  "rollback", "undo", "del", "len", "sum", "sqrt", "sin", "cos", "tan", "asin", "acos", "atan", "atan2", "abs",
]);
// What `bevel(...)` and `extrude(...)` pick edges and faces by.
const SELECTORS = new Set([
  "vertical", "top_rim", "bottom_rim", "outer_rim", "sharp", "seam", "between", "all", "top", "bottom", "sides",
  "min", "center", "max", "x", "y", "z", "pi",
]);

/** A small Sculta-Pipe tokenizer: enough for highlighting, not a parser. */
const sculta = StreamLanguage.define<null>({
  startState: () => null,
  token(stream) {
    if (stream.eatSpace()) return null;
    if (stream.match("#")) {
      stream.skipToEnd();
      return "comment";
    }
    if (stream.match(/^"(?:[^"\\]|\\.)*"?/)) return "string";
    if (stream.match(/^(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?/)) return "number";
    if (stream.match(/^[A-Za-z_]\w*/)) {
      const w = stream.current();
      if (KEYWORDS.has(w)) return "keyword";
      if (PRIMITIVES.has(w) || OPS.has(w)) return "typeName";
      if (SELECTORS.has(w)) return "variableName.special";
      return null;
    }
    if (stream.match(/^[-+*/%<>=!&|?:]+/)) return "operator";
    stream.next();
    return null;
  },
  languageData: { commentTokens: { line: "#" }, closeBrackets: { brackets: ["(", "[", '"'] } },
});

export const scultaLanguage = [sculta, tokenHighlighting];
