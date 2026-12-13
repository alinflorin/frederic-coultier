import * as THREE from "three";

/** How the piece is lit: a named rig plus a few knobs. A viewing preference, not part of the project. */
export const LIGHT_PRESETS = ["studio", "soft", "contrast", "neutral", "classic"] as const;
export type LightPreset = (typeof LIGHT_PRESETS)[number];
export type Surface = "auto" | "metal" | "plastic";
export const SURFACES: Surface[] = ["auto", "metal", "plastic"];

export interface ViewerLook {
  light: LightPreset;
  /** Exposure multiplier. */
  brightness: number;
  /** Turns the lights around the view axis (and the environment around the piece), degrees. */
  angle: number;
  /** Ambient occlusion: contact shadows in crevices. */
  ao: boolean;
  aoStrength: number;
  surface: Surface;
}

export const DEFAULT_LOOK: ViewerLook = { light: "studio", brightness: 1, angle: 0, ao: false, aoStrength: 1, surface: "auto" };

export interface LightSpec {
  /** The fixed light that casts the floor shadow. */
  sun: number;
  /** Image-based light from the environment. */
  env: number;
  /** Lights that follow the camera, so the form reads from any side. */
  key: number;
  fill: number;
  rim: number;
  tone: "aces" | "neutral";
  exposure: number;
  /** Stand the environment's ceiling up along the scene's z (the room is y-up). */
  envUpright: boolean;
}

export const LIGHT_SPECS: Record<LightPreset, LightSpec> = {
  studio: { sun: 0.5, env: 0.75, key: 1.5, fill: 0.5, rim: 0.7, tone: "neutral", exposure: 1, envUpright: true },
  soft: { sun: 0.25, env: 1.25, key: 0.7, fill: 0.55, rim: 0.35, tone: "neutral", exposure: 1, envUpright: true },
  contrast: { sun: 0.8, env: 0.35, key: 2.4, fill: 0.1, rim: 1.1, tone: "aces", exposure: 1, envUpright: true },
  neutral: { sun: 0.2, env: 1.5, key: 0.45, fill: 0.45, rim: 0.2, tone: "neutral", exposure: 1, envUpright: true },
  classic: { sun: 1.2, env: 1, key: 0, fill: 0, rim: 0, tone: "aces", exposure: 1, envUpright: false },
};

/** Directions the camera lights shine from, in camera space (x right, y up, z towards the viewer), turned by `angle` about the view axis. */
export function rigDirections(angle: number): { key: THREE.Vector3; fill: THREE.Vector3; rim: THREE.Vector3 } {
  const turn = new THREE.Quaternion().setFromAxisAngle(new THREE.Vector3(0, 0, 1), THREE.MathUtils.degToRad(angle));
  const at = (x: number, y: number, z: number) => new THREE.Vector3(x, y, z).normalize().applyQuaternion(turn);
  return { key: at(-0.6, 0.7, 0.8), fill: at(0.85, -0.2, 0.5), rim: at(0.25, 0.55, -0.9) };
}

const num = (v: unknown, lo: number, hi: number, fallback: number) => (typeof v === "number" && Number.isFinite(v) ? Math.min(hi, Math.max(lo, v)) : fallback);

/** A stored look made safe: unknown or out-of-range values fall back to the default. */
export function normalizeLook(raw: unknown): ViewerLook {
  const r = (raw && typeof raw === "object" ? raw : {}) as Record<string, unknown>;
  const d = DEFAULT_LOOK;
  return {
    light: LIGHT_PRESETS.includes(r.light as LightPreset) ? (r.light as LightPreset) : d.light,
    brightness: num(r.brightness, 0.4, 2.5, d.brightness),
    angle: num(r.angle, -180, 180, d.angle),
    ao: typeof r.ao === "boolean" ? r.ao : d.ao,
    aoStrength: num(r.aoStrength, 0.2, 2, d.aoStrength),
    surface: SURFACES.includes(r.surface as Surface) ? (r.surface as Surface) : d.surface,
  };
}

/** A soft grey sphere for the MatCap display: the shading comes from the normal's direction in view space. */
export function matcapPixels(size: number): Uint8ClampedArray {
  const out = new Uint8ClampedArray(size * size * 4);
  const light = new THREE.Vector3(-0.45, 0.6, 0.66).normalize();
  const bounce = new THREE.Vector3(0.5, -0.7, 0.5).normalize();
  const half = new THREE.Vector3(0, 0, 1).add(light).normalize();
  for (let j = 0; j < size; j++) {
    for (let i = 0; i < size; i++) {
      const x = ((i + 0.5) / size) * 2 - 1;
      const y = 1 - ((j + 0.5) / size) * 2;
      const r2 = x * x + y * y;
      const at = (j * size + i) * 4;
      // outside the disc: repeat the edge, so the pixels past a silhouette stay sane
      const k = r2 > 1 ? 1 / Math.sqrt(r2) : 1;
      const nx = x * k, ny = y * k;
      const n = new THREE.Vector3(nx, ny, Math.sqrt(Math.max(0, 1 - nx * nx - ny * ny)));
      const diffuse = Math.max(0, n.dot(light));
      const under = Math.max(0, n.dot(bounce));
      const spec = Math.pow(Math.max(0, n.dot(half)), 40);
      const rim = Math.pow(1 - n.z, 3);
      const v = 0.3 + 0.62 * diffuse + 0.16 * under + 0.35 * spec + 0.12 * rim;
      const c = Math.round(255 * Math.min(1, v));
      out[at] = out[at + 1] = out[at + 2] = c;
      out[at + 3] = 255;
    }
  }
  return out;
}
