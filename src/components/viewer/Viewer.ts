import * as THREE from "three";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import { RoomEnvironment } from "three/examples/jsm/environments/RoomEnvironment.js";
import { EffectComposer } from "three/examples/jsm/postprocessing/EffectComposer.js";
import { GTAOPass } from "three/examples/jsm/postprocessing/GTAOPass.js";
import { OutputPass } from "three/examples/jsm/postprocessing/OutputPass.js";
import { RenderPass } from "three/examples/jsm/postprocessing/RenderPass.js";
import { LineMaterial } from "three/examples/jsm/lines/LineMaterial.js";
import { LineSegments2 } from "three/examples/jsm/lines/LineSegments2.js";
import { LineSegmentsGeometry } from "three/examples/jsm/lines/LineSegmentsGeometry.js";
import { acceleratedRaycast } from "three-mesh-bvh";
import type { Health } from "../../api";
import type { ShadingMode } from "../../types";
import { measure, type Measurement, type P3 } from "./measure";
import { BvhBuilder } from "./bvh";
import { type MeshBuf, shadedMesh } from "./geometry";
import { panShift } from "./pan";
import { wheelFactor, zoomToward } from "./zoom";
import { DEFAULT_LOOK, LIGHT_SPECS, matcapPixels, rigDirections, type ViewerLook } from "./look";
import { type OverlayData, angleDelta, ballRings, cutGeometry, ringValue, snap01 } from "./overlay";

const AXIS_COLOR = { x: "#e0524d", y: "#52b86a", z: "#4b8fe0" };
/** Full-size layer for the dimension labels and axis ticks drawn over the canvas. */
const LAYER: Partial<CSSStyleDeclaration> = { position: "absolute", inset: "0", pointerEvents: "none", overflow: "hidden" };
const LABEL: Partial<CSSStyleDeclaration> = {
  position: "absolute", left: "0", top: "0", padding: "1px 6px", borderRadius: "4px", font: "600 11px ui-monospace, Menlo, monospace",
  background: "var(--float-bg)", backdropFilter: "blur(8px)", border: "1px solid var(--glass-border)", color: "var(--text)", whiteSpace: "nowrap",
};
const TICK: Partial<CSSStyleDeclaration> = {
  position: "absolute", left: "0", top: "0", font: "600 10px ui-monospace, Menlo, monospace", color: "var(--text)", whiteSpace: "nowrap",
  textShadow: "0 0 3px var(--vp-bg), 0 0 3px var(--vp-bg)",
};

const PIN: Partial<CSSStyleDeclaration> = {
  position: "absolute", left: "0", top: "0", minWidth: "18px", height: "18px", padding: "0 5px", borderRadius: "9px", boxSizing: "border-box",
  font: "700 11px/18px ui-monospace, Menlo, monospace", textAlign: "center", color: "#fff", border: "2px solid #fff",
  boxShadow: "0 1px 4px rgba(0,0,0,.45)", whiteSpace: "nowrap",
};

/** `a` with the pixels that differ from `b` in red and the rest faded, and the share that differs. */
/** Ambient occlusion drawn after the scene; the helper drawings stay out of its depth pass. */
class AoPass extends GTAOPass {
  hide: THREE.Object3D[] = [];
  render(...args: Parameters<GTAOPass["render"]>) {
    const was = this.hide.map((o) => o.visible);
    for (const o of this.hide) o.visible = false;
    try {
      super.render(...args);
    } finally {
      this.hide.forEach((o, i) => (o.visible = was[i]));
    }
  }
}

/** Above this many triangles the viewer draws cheaper while the camera moves. */
const HEAVY_TRIS = 300_000;

function diffCanvas(a: HTMLCanvasElement, b: HTMLCanvasElement): { canvas: HTMLCanvasElement; changed: number } {
  const w = a.width;
  const h = a.height;
  const out = document.createElement("canvas");
  out.width = w;
  out.height = h;
  const ctx = out.getContext("2d")!;
  const pa = a.getContext("2d")!.getImageData(0, 0, w, h);
  const pb = b.getContext("2d")!.getImageData(0, 0, w, h);
  const o = ctx.createImageData(w, h);
  let n = 0;
  for (let i = 0; i < pa.data.length; i += 4) {
    const d = Math.abs(pa.data[i] - pb.data[i]) + Math.abs(pa.data[i + 1] - pb.data[i + 1]) + Math.abs(pa.data[i + 2] - pb.data[i + 2]) + Math.abs(pa.data[i + 3] - pb.data[i + 3]);
    if (d > 60) {
      n++;
      o.data[i] = 235;
      o.data[i + 1] = 40;
      o.data[i + 2] = 40;
      o.data[i + 3] = 255;
    } else {
      for (let k = 0; k < 3; k++) o.data[i + k] = pa.data[i + k] * 0.4 + 255 * 0.6;
      o.data[i + 3] = 255;
    }
  }
  ctx.putImageData(o, 0, 0);
  return { canvas: out, changed: n / (w * h) };
}

export type ViewName = "front" | "back" | "left" | "right" | "top" | "bottom" | "iso";

export interface ViewerStyle {
  metalColor: string;
  /** Draw every part in the one `metalColor` (default: each part in its own colour). */
  singleColor?: boolean;
  roughness: number;
  /** 1 = metal (default), 0 = plastic or resin. */
  metalness?: number;
  display: ShadingMode;
  ortho: boolean;
  grid: boolean;
  dimensions: boolean;
  axes: boolean;
  turntable: boolean;
}

/** Cross-section: keeps the part of the piece at or above `t` (0..1 of its extent) along `axis`. */
export interface Section {
  axis: "x" | "y" | "z";
  t: number;
  flip: boolean;
}

/** A numbered pin on a spot of the piece (model coordinates), for findings. */
export interface Pin {
  at: P3;
  text: string;
  color: string;
}

/** Faces within `angle` degrees of a ceiling, with `up` the build direction in scene coordinates. */
export interface OverhangView {
  up: P3;
  angle: number;
}

/** What is under the pointer. */
export interface Probe {
  kind: "model" | "support";
  /** Scene coordinates (what the viewer shows), and the same in the model's own coordinates. */
  point: P3;
  model: P3;
  normal: P3;
  /** Metal behind the spot, straight in: null for supports or when nothing is behind it. */
  thickness: number | null;
  /** Degrees between the build direction and the surface normal: 0 faces up, 90 is a wall, 180 a ceiling. */
  incline: number;
}

/** What a left drag on the piece does: nothing special (orbit), moves it on the plate (with the rotation rings when `rotate`), or paints. */
export type ViewerTool = { kind: "orbit" } | { kind: "place"; rotate: boolean } | { kind: "paint" };

/** The piece's place on the plate while it is dragged (`done` when the button is released). */
export interface PlaceEvent {
  place: [number, number];
  spin: number;
  tilt: number;
  done: boolean;
}

/** The plane of a cut, in model coordinates. */
export interface CutPlane {
  axis: "x" | "y" | "z";
  at: number;
  keep: "low" | "high";
}

interface Pose {
  tilt: number;
  spin: number;
  scale: number;
  mirror: boolean;
  place: [number, number];
}

type Drag =
  | { kind: "move"; start: THREE.Vector3; plane: THREE.Plane; place0: [number, number] }
  | { kind: "ring"; param: "tilt" | "spin"; centre: THREE.Vector3; axis: THREE.Vector3; u: THREE.Vector3; v: THREE.Vector3; angle0: number; value0: number }
  | { kind: "paint" };

export interface ViewerStats {
  size: [number, number, number];
  tris: number;
  metalVolumeMm3: number;
}

// Z is up. "front" looks from -Y towards +Y, like CAD front views.
const VIEW_DIR: Record<ViewName, THREE.Vector3> = {
  front: new THREE.Vector3(0, -1, 0),
  back: new THREE.Vector3(0, 1, 0),
  left: new THREE.Vector3(-1, 0, 0),
  right: new THREE.Vector3(1, 0, 0),
  top: new THREE.Vector3(0, -0.0001, 1),
  bottom: new THREE.Vector3(0, -0.0001, -1),
  iso: new THREE.Vector3(1, -1.15, 0.85),
};

/** Everything is optional: what is left out stays as it currently is on screen. */
export interface CaptureOptions {
  view?: ViewName;
  /** Degrees around the piece: 0 = front, 90 = right. */
  azimuth?: number;
  /** Degrees above the horizon: 90 = straight down. */
  elevation?: number;
  /** 1 = the whole piece fills the picture. */
  zoom?: number;
  target?: [number, number, number];
  orthographic?: boolean;
  shading?: ShadingMode;
  grid?: boolean;
  axes?: boolean;
  dimensions?: boolean;
  /** `null` removes the section for the picture. */
  section?: Section | null;
  metalColor?: string;
  /** "transparent", or any CSS colour. */
  background?: string;
  width?: number;
  height?: number;
  /** Diagnostics are left out of pictures unless asked for here. */
  overhang?: OverhangView;
  health?: Health;
  /** Drawn on a second copy of the picture, which is returned as `annotated`; the picture itself is untouched. */
  pins?: Pin[];
  /** An earlier version of the piece (model coordinates) to render from the same camera, for `before` and `diff`. */
  alt?: MeshBuf;
}

export interface Captured {
  png: string;
  width: number;
  height: number;
  /** The same picture with the pins drawn on it (only when `pins` were given). */
  annotated?: string;
  /** With `alt`: the earlier version from the same camera, and the picture with what differs in red. */
  before?: string;
  diff?: string;
  /** Share of the picture's pixels that differ. */
  changed?: number;
}

/** A text label drawn on top of a captured picture (the on-screen ones are HTML). */
interface Mark {
  x: number;
  y: number;
  text: string;
  color: string;
  px: number;
}

const FOV = 30;
const ORTHO_HALF = 20; // visible half-height (mm) at zoom 1
const TAN_HALF = Math.tan(THREE.MathUtils.degToRad(FOV / 2));

interface Tween {
  t0: number;
  dur: number;
  fromDir: THREE.Vector3;
  toDir: THREE.Vector3;
  fromDist: number;
  toDist: number;
  fromTarget: THREE.Vector3;
  toTarget: THREE.Vector3;
  fromZoom: number;
  toZoom: number;
}

export class Viewer {
  private renderer: THREE.WebGLRenderer;
  private scene = new THREE.Scene();
  private persp = new THREE.PerspectiveCamera(FOV, 1, 0.1, 2000);
  private ortho = new THREE.OrthographicCamera(-1, 1, 1, -1, 0.1, 2000);
  private camera: THREE.PerspectiveCamera | THREE.OrthographicCamera = this.persp;
  private controls: OrbitControls;
  private importGroup = new THREE.Group();
  private metalMat = new THREE.MeshStandardMaterial({ metalness: 1 });
  /** The piece as one mesh is kept for picking, the BVH and stats, but not drawn while the parts are. */
  private hiddenMat = new THREE.MeshBasicMaterial({ visible: false });
  private parts: { file: string; color: string; mesh: THREE.Mesh; mat: THREE.MeshStandardMaterial; edges: THREE.LineSegments | null }[] = [];
  private shownParts: unknown = null;
  private solo: string | null = null;
  private sprueMat = new THREE.MeshStandardMaterial({ color: 0xf0a030, metalness: 0.3, roughness: 0.4 });
  private supportMat = new THREE.MeshStandardMaterial({ color: 0xd9534f, metalness: 0.1, roughness: 0.6 });
  private model: THREE.Group | null = null;
  private bvh = new BvhBuilder();
  /** What `setMesh` last built from, to tell when only the supports changed. */
  private shown: { mesh: MeshBuf; sprue: MeshBuf | null; stats: ViewerStats } | null = null;
  private supportMesh: THREE.Mesh | null = null;
  private edges: THREE.LineSegments[] = [];
  private sun = new THREE.DirectionalLight(0xffffff, 1.2);
  private edgeMat = new THREE.LineBasicMaterial({ transparent: true, opacity: 0.55 });
  private grid = new THREE.GridHelper(1, 1);
  private bedSize: P3 | null = null;
  private shadow: THREE.Mesh;
  private boxHelper: THREE.Box3Helper;
  private labels: HTMLElement[] = [];
  private section: Section | null = null;
  private clip = new THREE.Plane();
  private axesLines: THREE.LineSegments | null = null;
  private axesKey = "";
  private ticks: HTMLElement[] = [];
  private labelLayer: HTMLElement;
  private tickLayer: HTMLElement;
  private box = new THREE.Box3(new THREE.Vector3(-10, -10, -10), new THREE.Vector3(10, 10, 10));
  private center = new THREE.Vector3();
  private radius = 17;
  private tween: Tween | null = null;
  private _dirty = true;
  /** Anything but the camera moved since the shadow map was drawn (the light is fixed to the piece, so orbiting leaves it valid). */
  private shadowStale = true;
  private get dirty() {
    return this._dirty;
  }
  private set dirty(v: boolean) {
    this._dirty = v;
    if (v) this.shadowStale = true;
  }
  /** Camera-only change: redraw, but the shadow map stays. */
  private redraw() {
    this._dirty = true;
  }
  private look: ViewerLook = { ...DEFAULT_LOOK };
  private keyLight = new THREE.DirectionalLight(0xffffff, 0);
  private fillLight = new THREE.DirectionalLight(0xffffff, 0);
  private rimLight = new THREE.DirectionalLight(0xffffff, 0);
  private matcapUniforms = { uFcMatcapOn: { value: 0 }, uFcMatcap: { value: null as THREE.Texture | null } };
  private composer: EffectComposer | null = null;
  private renderPass: RenderPass | null = null;
  private aoPass: AoPass | null = null;
  private composerKey = "";
  private lastMove = 0;
  /** Triangles of the piece shown (for the cheaper drawing while moving). */
  private triangles = 0;
  private fullRatio = 1;
  private settle = false;
  private lowRes = false;
  private raf = 0;
  private ro: ResizeObserver;
  private themeObserver: MutationObserver;
  private scheme: MediaQueryList;
  private onRetheme: () => void;
  private style: ViewerStyle | null = null;
  private lastQ = new THREE.Quaternion();
  private orientCbs = new Set<(q: THREE.Quaternion) => void>();
  /** While capturing: the picture size, and where label text lands in it. */
  private capSize: [number, number] | null = null;
  private marks: Mark[] | null = null;

  // diagnostics: they live outside the model, so a picture can leave them out
  /** Lines and points in model coordinates (broken edges). */
  private diag = new THREE.Group();
  /** Measurement drawing, in scene coordinates. */
  private tools = new THREE.Group();
  /** Model → scene: identity for the piece as modelled, tilt and lift for the piece as printed. */
  private frame = new THREE.Matrix4();
  private frameInv = new THREE.Matrix4();
  private overUniforms = {
    uOverOn: { value: 0 },
    uOverUp: { value: new THREE.Vector3(0, 0, 1) },
    uOverCos: { value: Math.cos(THREE.MathUtils.degToRad(45)) },
  };
  private overhang: OverhangView | null = null;
  private up = new THREE.Vector3(0, 0, 1);
  private lineMats: LineMaterial[] = [];
  private pinLayer: HTMLElement;
  private pins: { data: Pin; el: HTMLElement }[] = [];
  private measureLabels: { el: HTMLElement; at: THREE.Vector3 }[] = [];
  private rc = new THREE.Raycaster();

  // print view: the pose of the piece on the plate, dragging it, the rings, the build volume, drawings over the piece
  private basePose: Pose = { tilt: 0, spin: 0, scale: 1, mirror: false, place: [0, 0] };
  private pose: Pose = { tilt: 0, spin: 0, scale: 1, mirror: false, place: [0, 0] };
  private lift = 0;
  private tool: ViewerTool = { kind: "orbit" };
  private drag: Drag | null = null;
  private rings = new THREE.Group();
  /** Drawings in the piece's own coordinates (layer outline, zones, cut plane); they follow the frame. */
  private over = new THREE.Group();
  private overItems = new Map<string, THREE.Object3D>();
  private cutDef: CutPlane | null = null;
  private bedOutline: THREE.LineLoop | null = null;
  private bedUniforms = { uFcBedOn: { value: 0 }, uFcBed: { value: new THREE.Vector3(1e9, 1e9, 1e9) } };
  /** Set by the owner: the piece was dragged on the plate; a brush stroke passed a point of the piece (model coordinates), null at its end. */
  onPlace: ((e: PlaceEvent) => void) | null = null;
  onPaint: ((p: P3 | null) => void) | null = null;

  constructor(private host: HTMLElement) {
    this.renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true, powerPreference: "high-performance" });
    this.fullRatio = Math.min(window.devicePixelRatio, 2);
    this.renderer.setPixelRatio(this.fullRatio);
    this.renderer.toneMapping = THREE.ACESFilmicToneMapping;
    this.renderer.localClippingEnabled = true;
    this.renderer.shadowMap.enabled = true;
    this.renderer.shadowMap.type = THREE.PCFSoftShadowMap;
    this.renderer.shadowMap.autoUpdate = false; // redrawn only when the piece, light or section change (see shadowStale)
    {
      const gl = this.renderer.getContext();
      const dbg = gl.getExtension("WEBGL_debug_renderer_info");
      console.info("[viewer] GL:", dbg ? gl.getParameter(dbg.UNMASKED_RENDERER_WEBGL) : gl.getParameter(gl.RENDERER));
    }
    Object.assign(this.renderer.domElement.style, { display: "block", touchAction: "none" });
    host.prepend(this.renderer.domElement);

    const pmrem = new THREE.PMREMGenerator(this.renderer);
    this.scene.environment = pmrem.fromScene(new RoomEnvironment(), 0.14, 0.1, 100, { size: 512 }).texture;
    pmrem.dispose();

    this.sun.castShadow = true;
    this.sun.shadow.mapSize.set(1024, 1024);
    this.sun.shadow.bias = -0.0004;
    this.sun.shadow.radius = 5;
    this.scene.add(this.sun, this.sun.target);
    this.scene.add(this.keyLight, this.fillLight, this.rimLight, this.keyLight.target);
    for (const l of [this.fillLight, this.rimLight]) l.target = this.keyLight.target;
    this.matcapUniforms.uFcMatcap.value = this.makeMatcap();
    this.applyLook();

    this.scene.add(this.grid);
    this.shadow = new THREE.Mesh(new THREE.PlaneGeometry(1, 1), new THREE.ShadowMaterial({ opacity: 0.28 }));
    this.shadow.receiveShadow = true;
    this.scene.add(this.shadow);
    this.layoutStage();

    this.boxHelper = new THREE.Box3Helper(this.box, new THREE.Color("#d4a24c"));
    this.scene.add(this.boxHelper);
    this.scene.add(this.importGroup);

    this.diag.matrixAutoUpdate = false;
    this.diag.renderOrder = 10;
    this.tools.renderOrder = 11;
    this.scene.add(this.diag, this.tools);
    this.over.matrixAutoUpdate = false;
    this.over.renderOrder = 10;
    this.rings.visible = false;
    this.scene.add(this.over, this.rings);
    for (const m of [this.supportMat, this.sprueMat]) this.patchOverhang(m, false);
    for (const type of ["pointerdown", "pointermove", "pointerup", "pointercancel"] as const) host.addEventListener(type, this.onPointer, true);
    host.addEventListener("wheel", this.onWheel, { capture: true, passive: false });
    (this.rc as THREE.Raycaster & { firstHitOnly?: boolean }).firstHitOnly = true;
    this.patchOverhang(this.metalMat);

    const overlay = document.createElement("div");
    Object.assign(overlay.style, LAYER);
    for (const axis of ["x", "y", "z"] as const) {
      const l = document.createElement("span");
      Object.assign(l.style, LABEL, { borderColor: AXIS_COLOR[axis] });
      overlay.appendChild(l);
      this.labels.push(l);
    }
    host.appendChild(overlay);
    this.labelLayer = overlay;
    this.tickLayer = document.createElement("div");
    Object.assign(this.tickLayer.style, LAYER);
    host.appendChild(this.tickLayer);
    this.pinLayer = document.createElement("div");
    Object.assign(this.pinLayer.style, LAYER);
    host.appendChild(this.pinLayer);

    this.persp.up.set(0, 0, 1);
    this.ortho.up.set(0, 0, 1);
    this.persp.position.copy(this.center).add(new THREE.Vector3(30, -30, 30));
    this.persp.lookAt(this.center);
    this.controls = new OrbitControls(this.camera, this.renderer.domElement);
    this.controls.target.copy(this.center);
    this.controls.enableDamping = true;
    this.controls.dampingFactor = 0.12;
    this.controls.screenSpacePanning = true;
    this.controls.autoRotateSpeed = 2.2;
    this.controls.addEventListener("change", () => {
      this.redraw();
      this.clampPan();
    });
    this.renderer.domElement.addEventListener("dblclick", () => this.fit());

    const retheme = () => {
      this.applyTheme();
      this.dirty = true;
    };
    this.themeObserver = new MutationObserver(retheme);
    this.themeObserver.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme", "data-mantine-color-scheme"] });
    this.scheme = window.matchMedia("(prefers-color-scheme: dark)");
    this.scheme.addEventListener("change", retheme);
    this.onRetheme = retheme;

    this.ro = new ResizeObserver(() => this.resize());
    this.ro.observe(host);
    this.resize();
    this.setView("iso", false);
    this.loop = this.loop.bind(this);
    this.raf = requestAnimationFrame(this.loop);
  }

  // ---- public API ----

  onOrient(cb: (q: THREE.Quaternion) => void) {
    this.orientCbs.add(cb);
    cb(this.camera.quaternion);
    return () => void this.orientCbs.delete(cb);
  }

  /** How the piece is lit and shaded (a viewing preference). */
  setLook(look: ViewerLook) {
    this.look = look;
    this.applyLook();
    this.dirty = true;
  }

  private makeMatcap(): THREE.Texture {
    const size = 256;
    const px = matcapPixels(size);
    const flipped = new Uint8Array(px.length);
    for (let j = 0; j < size; j++) flipped.set(px.subarray(j * size * 4, (j + 1) * size * 4), (size - 1 - j) * size * 4);
    const tex = new THREE.DataTexture(flipped, size, size, THREE.RGBAFormat);
    tex.colorSpace = THREE.SRGBColorSpace;
    tex.minFilter = tex.magFilter = THREE.LinearFilter;
    tex.needsUpdate = true;
    return tex;
  }

  private applyLook() {
    const spec = LIGHT_SPECS[this.look.light];
    this.sun.intensity = spec.sun;
    this.scene.environmentIntensity = spec.env;
    this.keyLight.intensity = spec.key;
    this.fillLight.intensity = spec.fill;
    this.rimLight.intensity = spec.rim;
    this.renderer.toneMapping = spec.tone === "neutral" ? THREE.NeutralToneMapping : THREE.ACESFilmicToneMapping;
    this.renderer.toneMappingExposure = spec.exposure * this.look.brightness;
    const turn = THREE.MathUtils.degToRad(this.look.angle);
    // the environment's room is y-up: stand it along the scene's z, then turn it about z
    this.scene.environmentRotation.set(spec.envUpright ? Math.PI / 2 : 0, 0, spec.envUpright ? turn : 0, "ZYX");
    if (this.aoPass) {
      this.aoPass.blendIntensity = this.look.aoStrength;
      this.aoPass.updateGtaoMaterial({ radius: Math.max(this.radius * 0.5, 0.05), thickness: Math.max(this.radius * 0.8, 0.1), distanceExponent: 1, scale: 1, samples: 8 });
    }
  }

  /** The camera lights shine from the camera's side whatever way it is turned. */
  private updateRig() {
    const d = rigDirections(this.look.angle);
    const at = this.controls.target;
    const far = Math.max(this.radius, 1) * 8;
    this.keyLight.target.position.copy(at);
    for (const [light, dir] of [[this.keyLight, d.key], [this.fillLight, d.fill], [this.rimLight, d.rim]] as const) {
      light.position.copy(dir).applyQuaternion(this.camera.quaternion).multiplyScalar(far).add(at);
    }
  }

  private aoActive(): boolean {
    const mode = this.style?.display;
    return this.look.ao && (mode === "shaded" || mode === "edges") && !!this.model;
  }

  /** One frame: through the AO composer when it is on (and cheap enough), else straight to the canvas. */
  private draw(cheap = false) {
    this.updateRig();
    if (cheap || !this.aoActive()) return void this.renderer.render(this.scene, this.camera);
    const size = this.renderer.getSize(new THREE.Vector2());
    const ratio = this.renderer.getPixelRatio();
    if (!this.composer) {
      const target = new THREE.WebGLRenderTarget(size.x * ratio, size.y * ratio, { type: THREE.HalfFloatType, samples: 2 });
      this.composer = new EffectComposer(this.renderer, target);
      this.renderPass = new RenderPass(this.scene, this.camera);
      this.aoPass = new AoPass(this.scene, this.camera, size.x * ratio, size.y * ratio);
      this.aoPass.hide = [this.rings, this.over, this.diag, this.tools];
      this.composer.addPass(this.renderPass);
      this.composer.addPass(this.aoPass);
      this.composer.addPass(new OutputPass());
      this.composerKey = "";
      this.applyLook();
    }
    const key = `${size.x}x${size.y}@${ratio}`;
    if (key !== this.composerKey) {
      this.composerKey = key;
      this.composer.setPixelRatio(ratio);
      this.composer.setSize(size.x, size.y);
    }
    this.renderPass!.camera = this.camera;
    this.aoPass!.camera = this.camera;
    this.composer.render();
  }

  setStyle(s: ViewerStyle) {
    const prev = this.style;
    this.style = s;
    this.metalMat.color.set(s.metalColor);
    this.metalMat.roughness = s.roughness;

    const wire = s.display === "wireframe";
    const xray = s.display === "xray";
    const m = this.metalMat;
    const matcap = s.display === "matcap";
    this.matcapUniforms.uFcMatcapOn.value = matcap ? 1 : 0;
    m.metalness = s.metalness ?? 1;
    for (const x of [m, this.sprueMat, this.supportMat]) {
      x.toneMapped = !matcap;
      x.needsUpdate = true;
    }
    m.wireframe = wire;
    m.transparent = xray;
    m.opacity = xray ? 0.3 : 1;
    m.depthWrite = !xray;
    m.needsUpdate = true;
    for (const e of this.edges) e.visible = s.display === "edges" || xray;
    this.stylePartMaterials();
    this.shadow.visible = !wire;
    this.grid.visible = s.grid;
    this.boxHelper.visible = s.dimensions && !!this.model;
    for (const l of this.labels) l.style.display = s.dimensions && this.model ? "" : "none";
    this.controls.autoRotate = s.turntable;
    if (!s.axes || !this.model) this.hideAxes();
    this.applyTheme();
    if (prev?.ortho !== s.ortho) this.setOrtho(s.ortho);
    this.dirty = true;
  }


  /**
   * Gives a material the build-volume tint (what leaves the plate's x/y or its height goes red, in print view) and,
   * with `over`, the overhang tint (shared uniforms, so one switch drives them all).
   */
  private patchOverhang(mat: THREE.MeshStandardMaterial, over = true) {
    mat.onBeforeCompile = (sh) => {
      Object.assign(sh.uniforms, this.bedUniforms, this.matcapUniforms);
      sh.vertexShader = sh.vertexShader
        .replace("#include <common>", "#include <common>\nvarying vec3 vFcWorld;")
        .replace("#include <project_vertex>", "#include <project_vertex>\nvFcWorld = (modelMatrix * vec4(transformed, 1.0)).xyz;");
      sh.fragmentShader = sh.fragmentShader
        .replace("#include <common>", "#include <common>\nuniform float uFcBedOn;\nuniform vec3 uFcBed;\nvarying vec3 vFcWorld;\nuniform float uFcMatcapOn;\nuniform sampler2D uFcMatcap;")
        .replace(
          "#include <opaque_fragment>",
          `if (uFcMatcapOn > 0.5) outgoingLight = texture2D(uFcMatcap, normalize(normal).xy * 0.5 + 0.5).rgb * diffuseColor.rgb;
          #include <opaque_fragment>`,
        )
        .replace(
          "#include <dithering_fragment>",
          `#include <dithering_fragment>
          if (uFcBedOn > 0.5 && (abs(vFcWorld.x) > uFcBed.x || abs(vFcWorld.y) > uFcBed.y || vFcWorld.z > uFcBed.z))
            gl_FragColor.rgb = mix(gl_FragColor.rgb, vec3(1.0, 0.1, 0.1), 0.85);`,
        );
      if (!over) return;
      Object.assign(sh.uniforms, this.overUniforms);
      // tints the faces that overhang, from the face's own normal (not the smoothed one)
      sh.fragmentShader = sh.fragmentShader
        .replace("#include <common>", "#include <common>\nuniform float uOverOn;\nuniform vec3 uOverUp;\nuniform float uOverCos;")
        .replace(
          "#include <color_fragment>",
          `#include <color_fragment>
          if (uOverOn > 0.5) {
            vec3 fn = normalize(cross(dFdx(vViewPosition), dFdy(vViewPosition)));
            if (!gl_FrontFacing) fn = -fn;
            float d = dot(normalize((vec4(fn, 0.0) * viewMatrix).xyz), uOverUp);
            if (d < -uOverCos) diffuseColor.rgb = mix(vec3(1.0, 0.75, 0.1), vec3(0.95, 0.12, 0.1), smoothstep(-uOverCos, -1.0, d));
          }`,
        );
    };
    mat.customProgramCacheKey = () => (over ? "fc-over-bed" : "fc-bed");
  }

  /** Draws the parts of the piece each in its own colour (null = back to the one mesh). The piece's single mesh stays for picking. */
  setParts(parts: { file: string; mesh: MeshBuf; color: string }[] | null) {
    if (parts === this.shownParts) return;
    this.shownParts = parts;
    this.clearParts();
    const body = this.model?.children[0] as THREE.Mesh | undefined;
    if (!this.model || !body) return;
    if (!parts || parts.length < 2) {
      body.material = this.metalMat;
      this.edges = body.children.filter((c): c is THREE.LineSegments => c instanceof THREE.LineSegments);
      for (const e of this.edges) e.visible = this.style?.display === "edges" || this.style?.display === "xray";
      this.applySection();
      this.dirty = true;
      return;
    }
    body.material = this.hiddenMat;
    for (const e of body.children) e.visible = false;
    this.edges = [];
    for (const p of parts) {
      const built = shadedMesh(p.mesh);
      if (!built) continue;
      const mat = new THREE.MeshStandardMaterial({ metalness: 1 });
      this.patchOverhang(mat);
      const mesh = new THREE.Mesh(built.geometry, mat);
      mesh.castShadow = true;
      mesh.raycast = () => {}; // the single mesh answers picks
      let edges: THREE.LineSegments | null = null;
      if (built.edges) {
        edges = new THREE.LineSegments(built.edges, this.edgeMat);
        mesh.add(edges);
        this.edges.push(edges);
      }
      this.model.add(mesh);
      this.parts.push({ file: p.file, color: p.color, mesh, mat, edges });
    }
    this.applySection();
    if (this.style) this.setStyle(this.style);
    this.dirty = true;
  }

  /** Imported meshes that no file draws: shown on their own, as they came (null/empty = none). */
  setImports(items: { name: string; pos: Float32Array; idx: Uint32Array }[]) {
    for (const m of [...this.importGroup.children] as THREE.Mesh[]) {
      this.importGroup.remove(m);
      m.geometry.dispose();
    }
    for (const it of items) {
      const g = new THREE.BufferGeometry();
      g.setAttribute("position", new THREE.BufferAttribute(it.pos, 3));
      g.setIndex(new THREE.BufferAttribute(it.idx, 1));
      g.computeVertexNormals();
      const mesh = new THREE.Mesh(g, this.metalMat);
      mesh.castShadow = true;
      mesh.name = it.name;
      this.importGroup.add(mesh);
    }
    if (!this.model) {
      const had = !this.box.isEmpty();
      this.box.setFromObject(this.importGroup);
      if (this.box.isEmpty()) this.box.makeEmpty();
      else {
        this.box.getCenter(this.center);
        this.radius = Math.max(this.box.getBoundingSphere(new THREE.Sphere()).radius, 0.5);
        this.limitZoom();
        this.layoutStage();
        if (!had) this.fit(false);
      }
    }
    this.applySection();
    this.dirty = true;
  }

  /** Shows only the part made by this file (null = all of them). */
  setSolo(file: string | null) {
    this.solo = file;
    this.stylePartMaterials();
    this.dirty = true;
  }

  private clearParts() {
    for (const p of this.parts) {
      this.model?.remove(p.mesh);
      p.mesh.geometry.dispose();
      p.mat.dispose();
    }
    this.parts = [];
  }

  private stylePartMaterials() {
    const s = this.style;
    if (!s) return;
    for (const p of this.parts) {
      const m = p.mat;
      m.color.set(s.singleColor ? s.metalColor : p.color);
      m.roughness = s.roughness;
      m.metalness = s.metalness ?? 1;
      m.toneMapped = s.display !== "matcap";
      m.wireframe = s.display === "wireframe";
      m.transparent = s.display === "xray";
      m.opacity = s.display === "xray" ? 0.3 : 1;
      m.depthWrite = s.display !== "xray";
      m.needsUpdate = true;
      const shown = this.solo === null || this.solo === p.file;
      p.mesh.visible = shown;
      if (p.edges) p.edges.visible = shown && (s.display === "edges" || s.display === "xray");
    }
  }

  /** Cuts the piece open along a plane (null = whole piece). Inner faces stay visible, without a cap. */
  setSection(s: Section | null) {
    this.section = s;
    this.applySection();
  }

  private applySection() {
    const s = this.section;
    const mats = [this.metalMat, this.sprueMat, this.supportMat, this.edgeMat, ...this.parts.map((p) => p.mat)];
    for (const m of mats) {
      m.clippingPlanes = s ? [this.clip] : null;
      if ("clipShadows" in m) m.clipShadows = true;
      if ("side" in m) m.side = s ? THREE.DoubleSide : THREE.FrontSide;
      m.needsUpdate = true;
    }
    if (s) {
      const i = { x: 0, y: 1, z: 2 }[s.axis];
      const v = this.box.min.getComponent(i) + s.t * (this.box.max.getComponent(i) - this.box.min.getComponent(i));
      const n = new THREE.Vector3().setComponent(i, s.flip ? -1 : 1);
      this.clip.set(n, s.flip ? v : -v);
    }
    this.dirty = true;
  }

  /**
   * Shows a shaded mesh (see `shadedMesh`). Returns its stats, or null when there is nothing to show.
   */
  setMesh(
    mesh: MeshBuf | null,
    supports: MeshBuf | null = null,
    sprue: MeshBuf | null = null,
  ): ViewerStats | null {
    if (this.model && this.shown && mesh === this.shown.mesh && sprue === this.shown.sprue) {
      this.setSupports(supports);
      return this.shown.stats;
    }
    const first = !this.model;
    this.clearParts();
    this.shownParts = null;
    this.shown = null;
    this.supportMesh = null;
    if (this.model) {
      this.scene.remove(this.model);
      this.model.traverse((o) => (o as THREE.Mesh).geometry?.dispose());
      this.model = null;
      this.edges = [];
    }
    this.dirty = true;
    this.triangles = 0;
    const body3 = mesh ? shadedMesh(mesh) : null;
    if (!body3) {
      if (this.style) this.setStyle(this.style);
      return null;
    }

    const body = new THREE.Mesh(body3.geometry, this.metalMat);
    body.castShadow = true;
    this.accelerate(body);
    if (body3.edges) {
      const edges = new THREE.LineSegments(body3.edges, this.edgeMat);
      body.add(edges);
      this.edges = [edges];
    }
    this.model = new THREE.Group().add(body);
    const sprue3 = sprue && shadedMesh(sprue);
    if (sprue3) {
      const m = new THREE.Mesh(sprue3.geometry, this.sprueMat);
      m.castShadow = true;
      this.accelerate(m);
      this.model.add(m);
    }
    this.setSupports(supports);
    this.scene.add(this.model);

    this.box.setFromObject(this.model);
    this.box.getCenter(this.center);
    this.radius = Math.max(this.box.getBoundingSphere(new THREE.Sphere()).radius, 0.5);
    this.limitZoom();
    this.layoutStage();
    this.applyLook();
    this.applySection();
    if (this.style) this.setStyle(this.style);
    if (first) this.fit(false);

    const size = this.box.getSize(new THREE.Vector3());
    const stats = {
      size: [size.x, size.y, size.z] as [number, number, number],
      tris: body3.triangles,
      metalVolumeMm3: body3.volume,
    };
    this.triangles = body3.triangles;
    this.shown = { mesh: mesh as MeshBuf, sprue, stats };
    this.applyLive();
    this.rebuildCut();
    return stats;
  }

  /** Swaps the supports alone, leaving the model (and its BVH) as built. */
  private setSupports(buf: MeshBuf | null) {
    if (!this.model) return;
    if (this.supportMesh) {
      this.model.remove(this.supportMesh);
      this.supportMesh.geometry.dispose();
      this.supportMesh = null;
    }
    const shaded = buf && shadedMesh(buf);
    if (shaded) {
      const m = new THREE.Mesh(shaded.geometry, this.supportMat);
      m.castShadow = true;
      this.accelerate(m);
      this.model.add(m);
      this.supportMesh = m;
    }
    this.dirty = true;
  }

  /**
   * Raycasts walk a BVH built in a worker: until it arrives (a moment after the mesh appears) a pick
   * falls back to testing every triangle.
   */
  private accelerate(mesh: THREE.Mesh) {
    mesh.raycast = acceleratedRaycast;
    const geometry = mesh.geometry as THREE.BufferGeometry & { boundsTree?: unknown };
    void this.bvh.build(geometry).then((tree) => {
      if (tree && mesh.parent === this.model) geometry.boundsTree = tree;
    });
  }

  /** A heavy piece is only raycast through its BVH: testing every triangle would freeze the UI until the worker is done. */
  private pickable(): boolean {
    if (this.triangles <= HEAVY_TRIS / 4) return true;
    return this.model!.children.every((c) => {
      const g = (c as THREE.Mesh).geometry as (THREE.BufferGeometry & { boundsTree?: unknown }) | undefined;
      return !g || !!g.boundsTree || !(c as THREE.Mesh).isMesh;
    });
  }

  /** The first thing under a screen position. */
  private cast(clientX: number, clientY: number) {
    if (!this.model || !this.pickable()) return null;
    const r = this.renderer.domElement.getBoundingClientRect();
    const ndc = new THREE.Vector2(((clientX - r.left) / r.width) * 2 - 1, -((clientY - r.top) / r.height) * 2 + 1);
    this.rc.setFromCamera(ndc, this.camera);
    return this.rc.intersectObjects(this.model.children, false)[0] ?? null;
  }

  /** What is under a screen position: the model or a support, and the point in scene (print) coordinates. */
  pick(clientX: number, clientY: number): { kind: "model" | "support"; point: [number, number, number] } | null {
    const hit = this.cast(clientX, clientY);
    if (!hit) return null;
    const kind = (hit.object as THREE.Mesh).material === this.supportMat ? "support" : "model";
    return { kind, point: [hit.point.x, hit.point.y, hit.point.z] };
  }

  /** Everything the pointer is over: where, which way the surface faces, and how much metal is behind it. */
  probe(clientX: number, clientY: number): Probe | null {
    const hit = this.cast(clientX, clientY);
    if (!hit?.face) return null;
    const mesh = hit.object as THREE.Mesh;
    const kind = mesh.material === this.supportMat ? "support" : "model";
    const n = hit.face.normal.clone().transformDirection(mesh.matrixWorld);
    // facing away from the camera (a cut piece shows its inside): report the side that is seen
    if (n.dot(this.rc.ray.direction) > 0) n.negate();
    const point = hit.point.clone();
    let thickness: number | null = null;
    if (kind === "model") {
      // straight in, to the first surface that faces away: where the ray leaves the metal
      const mat = mesh.material as THREE.Material;
      const side = mat.side;
      mat.side = THREE.BackSide;
      const inward = new THREE.Raycaster(point.clone().addScaledVector(n, -1e-3), n.clone().negate(), 0, 200);
      (inward as THREE.Raycaster & { firstHitOnly?: boolean }).firstHitOnly = true;
      const out = inward.intersectObject(mesh, false)[0];
      mat.side = side;
      thickness = out ? out.distance + 1e-3 : null;
    }
    const model = point.clone().applyMatrix4(this.frameInv);
    return {
      kind,
      point: [point.x, point.y, point.z],
      model: [model.x, model.y, model.z],
      normal: [n.x, n.y, n.z],
      thickness,
      incline: THREE.MathUtils.radToDeg(Math.acos(THREE.MathUtils.clamp(n.dot(this.up), -1, 1))),
    };
  }

  private frameOf(o: Pose, lift: number): THREE.Matrix4 {
    const deg = THREE.MathUtils.degToRad;
    return new THREE.Matrix4()
      .makeTranslation(o.place[0], o.place[1], lift)
      .multiply(new THREE.Matrix4().makeRotationX(deg(o.tilt)))
      .multiply(new THREE.Matrix4().makeRotationZ(deg(o.spin)))
      .multiply(new THREE.Matrix4().makeScale(o.mirror ? -o.scale : o.scale, o.scale, o.scale));
  }

  /**
   * Model → scene: T · Rx · Rz · S of the piece as printed (tilt about X, turn about Z, scale, mirror = scale -x, the
   * offset on the plate and the lift); the identity for the piece as modelled. The piece's mesh is already in this
   * frame; dragging it on the plate moves it by the difference between the dragged pose and this one.
   */
  setFrame(o: Pose, lift: number) {
    this.basePose = { tilt: o.tilt, spin: o.spin, scale: o.scale, mirror: o.mirror, place: [o.place[0], o.place[1]] };
    this.pose = { ...this.basePose, place: [...this.basePose.place] };
    this.lift = lift;
    this.frame.copy(this.frameOf(this.pose, lift));
    this.frameInv.copy(this.frame).invert();
    this.drag = null;
    this.applyLive();
    this.rebuildCut();
  }

  /** Draws the piece (and what is drawn in its coordinates) in the dragged pose. */
  private applyLive() {
    const live = this.frameOf(this.pose, this.lift);
    this.diag.matrix.copy(live);
    this.diag.matrixWorldNeedsUpdate = true;
    this.over.matrix.copy(live);
    this.over.matrixWorldNeedsUpdate = true;
    if (this.model) {
      this.model.matrixAutoUpdate = false;
      this.model.matrix.copy(live).multiply(this.frameInv);
      this.model.matrixWorldNeedsUpdate = true;
    }
    // supports are made for the pose they were laid out in: they only follow a move, not a turn
    if (this.supportMesh) this.supportMesh.visible = this.pose.tilt === this.basePose.tilt && this.pose.spin === this.basePose.spin;
    this.updateRings();
    this.dirty = true;
  }

  /** A scene point as a point of the piece (the dragged pose undone). */
  private toModel(p: THREE.Vector3): P3 {
    const q = p.clone().applyMatrix4(this.frameOf(this.pose, this.lift).invert());
    return [q.x, q.y, q.z];
  }

  /** What a left drag on the piece does (see `ViewerTool`). */
  setTool(t: ViewerTool) {
    this.tool = t;
    if (t.kind === "orbit") this.endDrag();
    this.renderer.domElement.style.cursor = t.kind === "paint" ? "crosshair" : "";
    this.updateRings();
  }

  /**
   * The build volume (plate width, depth, height; null = off): in print view what leaves it is tinted red and the
   * plate's outline is drawn. The plate is centred on the scene's origin.
   */
  setBed(size: P3 | null) {
    this.bedSize = size;
    this.bedUniforms.uFcBedOn.value = size ? 1 : 0;
    if (size) this.bedUniforms.uFcBed.value.set(size[0] / 2, size[1] / 2, size[2]);
    if (this.bedOutline) {
      this.scene.remove(this.bedOutline);
      this.bedOutline.geometry.dispose();
      (this.bedOutline.material as THREE.Material).dispose();
      this.bedOutline = null;
    }
    if (size) {
      const [hx, hy] = [size[0] / 2, size[1] / 2];
      const g = new THREE.BufferGeometry().setAttribute(
        "position",
        new THREE.Float32BufferAttribute([-hx, -hy, 0.03, hx, -hy, 0.03, hx, hy, 0.03, -hx, hy, 0.03], 3),
      );
      this.bedOutline = new THREE.LineLoop(g, new THREE.LineBasicMaterial({ color: 0xd4a24c }));
      this.scene.add(this.bedOutline);
    }
    this.layoutStage();
    this.dirty = true;
  }

  /** Drawings in the piece's coordinates under a key (null removes them): line segments and balls, all of one colour. */
  setOverlay(key: string, d: OverlayData | null) {
    this.dropOverlay(key);
    if (!d) return;
    const group = new THREE.Group();
    const color = new THREE.Color(d.color);
    const [w, h] = this.viewSize();
    if (d.segments && d.segments.length >= 6) {
      const g = new LineSegmentsGeometry().setPositions(Array.from(d.segments));
      const mat = new LineMaterial({ color: color.getHex(), linewidth: 2.5, depthTest: false, transparent: true });
      mat.resolution.set(w, h);
      this.lineMats.push(mat);
      const l = new LineSegments2(g, mat);
      l.renderOrder = 10;
      group.add(l);
    }
    if (d.balls?.length) {
      const g = new THREE.BufferGeometry().setAttribute("position", new THREE.Float32BufferAttribute(ballRings(d.balls), 3));
      const l = new THREE.LineSegments(g, new THREE.LineBasicMaterial({ color, depthTest: false, transparent: true, opacity: 0.85 }));
      l.renderOrder = 10;
      group.add(l);
    }
    this.putOverlay(key, group);
  }

  private putOverlay(key: string, obj: THREE.Object3D) {
    this.over.add(obj);
    this.overItems.set(key, obj);
    this.dirty = true;
  }

  private dropOverlay(key: string) {
    const old = this.overItems.get(key);
    if (!old) return;
    this.over.remove(old);
    this.overItems.delete(key);
    old.traverse((o) => {
      const m = o as THREE.Mesh;
      m.geometry?.dispose();
      const mat = m.material as THREE.Material | undefined;
      if (mat instanceof LineMaterial) this.lineMats = this.lineMats.filter((x) => x !== mat);
      mat?.dispose();
    });
    this.dirty = true;
  }

  /** Draws the plane the print is cut along, across the piece (null = none). */
  setCutPlane(cut: CutPlane | null) {
    this.cutDef = cut;
    this.rebuildCut();
  }

  private rebuildCut() {
    this.dropOverlay("cut");
    const cut = this.cutDef;
    if (!cut || !this.model || this.box.isEmpty()) return;
    // the piece's bounds in its own coordinates
    const lo = new THREE.Vector3(Infinity, Infinity, Infinity);
    const hi = new THREE.Vector3(-Infinity, -Infinity, -Infinity);
    for (const x of [this.box.min.x, this.box.max.x])
      for (const y of [this.box.min.y, this.box.max.y])
        for (const z of [this.box.min.z, this.box.max.z]) {
          const q = new THREE.Vector3(x, y, z).applyMatrix4(this.frameInv);
          lo.min(q);
          hi.max(q);
        }
    const { quad, arrow } = cutGeometry(cut, [lo.x, lo.y, lo.z], [hi.x, hi.y, hi.z]);
    const group = new THREE.Group();
    const color = 0xe0524d;
    const fill = new THREE.BufferGeometry()
      .setAttribute("position", new THREE.Float32BufferAttribute(quad.flat(), 3))
      .setIndex([0, 1, 2, 0, 2, 3]);
    group.add(new THREE.Mesh(fill, new THREE.MeshBasicMaterial({ color, transparent: true, opacity: 0.16, side: THREE.DoubleSide, depthWrite: false })));
    const border = new THREE.BufferGeometry().setAttribute("position", new THREE.Float32BufferAttribute(quad.flat(), 3));
    group.add(new THREE.LineLoop(border, new THREE.LineBasicMaterial({ color })));
    const stem = new THREE.BufferGeometry().setAttribute("position", new THREE.Float32BufferAttribute(arrow.flat(), 3));
    group.add(new THREE.Line(stem, new THREE.LineBasicMaterial({ color })));
    this.putOverlay("cut", group);
  }

  // ---- dragging on the plate, the rotation rings, painting ----

  private ndc(clientX: number, clientY: number) {
    const r = this.renderer.domElement.getBoundingClientRect();
    return new THREE.Vector2(((clientX - r.left) / r.width) * 2 - 1, -((clientY - r.top) / r.height) * 2 + 1);
  }

  private rayAt(clientX: number, clientY: number): THREE.Ray {
    this.camera.updateMatrixWorld();
    this.rc.setFromCamera(this.ndc(clientX, clientY), this.camera);
    return this.rc.ray.clone();
  }

  /** The pivot of the piece on the plate and the two rotation axes (tilt: scene X; spin: the vertical tilted with the piece). */
  private pivot() {
    const centre = new THREE.Vector3(this.pose.place[0], this.pose.place[1], this.lift);
    const spinAxis = new THREE.Vector3(0, 0, 1).applyAxisAngle(new THREE.Vector3(1, 0, 0), THREE.MathUtils.degToRad(this.pose.tilt));
    return { centre, spinAxis };
  }

  private ringRadius(): number {
    if (this.box.isEmpty()) return 20;
    const base = new THREE.Vector3().setFromMatrixPosition(this.frame);
    let r = 0;
    for (const x of [this.box.min.x, this.box.max.x])
      for (const y of [this.box.min.y, this.box.max.y]) for (const z of [this.box.min.z, this.box.max.z]) r = Math.max(r, base.distanceTo(new THREE.Vector3(x, y, z)));
    return Math.max(8, r * 1.05);
  }

  private updateRings() {
    const show = this.tool.kind === "place" && this.tool.rotate && !!this.model;
    this.rings.visible = show;
    if (!show) return;
    if (!this.rings.children.length) {
      for (const [param, color] of [["tilt", "#ef4444"], ["spin", "#3b82f6"]] as const) {
        const ring = new THREE.Mesh(new THREE.TorusGeometry(1, 0.018, 8, 96), new THREE.MeshBasicMaterial({ color, depthTest: false, transparent: true, opacity: 0.9 }));
        ring.userData = { param };
        ring.renderOrder = 999;
        this.rings.add(ring);
      }
    }
    const { centre, spinAxis } = this.pivot();
    const r = this.ringRadius();
    for (const ring of this.rings.children) {
      const axis = ring.userData.param === "tilt" ? new THREE.Vector3(1, 0, 0) : spinAxis;
      ring.position.copy(centre);
      ring.scale.setScalar(r);
      ring.quaternion.setFromUnitVectors(new THREE.Vector3(0, 0, 1), axis);
    }
    this.dirty = true;
  }

  private ringHit(clientX: number, clientY: number): "tilt" | "spin" | null {
    if (!this.rings.visible) return null;
    const ray = this.rayAt(clientX, clientY);
    const { centre, spinAxis } = this.pivot();
    const r = this.ringRadius();
    let best: { d: number; param: "tilt" | "spin" } | null = null;
    for (const param of ["tilt", "spin"] as const) {
      const axis = param === "tilt" ? new THREE.Vector3(1, 0, 0) : spinAxis;
      const p = ray.intersectPlane(new THREE.Plane().setFromNormalAndCoplanarPoint(axis, centre), new THREE.Vector3());
      if (!p) continue;
      const d = Math.abs(p.distanceTo(centre) - r);
      if (d < Math.max(r * 0.08, 0.5) && (!best || d < best.d)) best = { d, param };
    }
    return best?.param ?? null;
  }

  private ringAngle(d: { centre: THREE.Vector3; axis: THREE.Vector3; u: THREE.Vector3; v: THREE.Vector3 }, clientX: number, clientY: number): number | null {
    const p = this.rayAt(clientX, clientY).intersectPlane(new THREE.Plane().setFromNormalAndCoplanarPoint(d.axis, d.centre), new THREE.Vector3());
    if (!p) return null;
    const w = p.sub(d.centre);
    return Math.atan2(w.dot(d.v), w.dot(d.u));
  }

  private emitPlace(done: boolean) {
    this.onPlace?.({ place: [this.pose.place[0], this.pose.place[1]], spin: this.pose.spin, tilt: this.pose.tilt, done });
  }

  private endDrag() {
    if (!this.drag) return;
    const d = this.drag;
    this.drag = null;
    this.controls.enabled = true;
    if (d.kind === "paint") this.onPaint?.(null);
    else {
      const b = this.basePose;
      const moved = this.pose.place[0] !== b.place[0] || this.pose.place[1] !== b.place[1] || this.pose.spin !== b.spin || this.pose.tilt !== b.tilt;
      if (moved) this.emitPlace(true);
    }
  }

  private paintAt(clientX: number, clientY: number) {
    const hit = this.cast(clientX, clientY);
    if (!hit || (hit.object as THREE.Mesh).material === this.supportMat) return;
    this.onPaint?.(this.toModel(hit.point));
  }

  /** Panning cannot take the model out of view: the orbit target stays within the bounding box grown by one radius. */
  private clampPan() {
    if (!this.model || this.box.isEmpty()) return;
    const t = this.controls.target;
    const s = panShift([t.x, t.y, t.z], [this.box.min.x, this.box.min.y, this.box.min.z], [this.box.max.x, this.box.max.y, this.box.max.z], this.radius);
    if (s[0] === 0 && s[1] === 0 && s[2] === 0) return;
    t.add(new THREE.Vector3(...s));
    this.camera.position.add(new THREE.Vector3(...s));
  }

  /** The wheel zooms towards what is under the cursor (the piece, or else the plane through the orbit target), not the orbit centre. */
  private onWheel = (e: WheelEvent) => {
    if ((e.target as HTMLElement).closest?.("[data-vp-ui]")) return;
    e.preventDefault();
    e.stopPropagation(); // OrbitControls' own wheel zoom goes to the centre
    this.tween = null;
    const target = this.controls.target;
    const ray = this.rayAt(e.clientX, e.clientY);
    const hit = this.cast(e.clientX, e.clientY);
    let point = hit?.point ?? null;
    if (!point) {
      const facing = this.camera.getWorldDirection(new THREE.Vector3());
      point = ray.intersectPlane(new THREE.Plane().setFromNormalAndCoplanarPoint(facing, target), new THREE.Vector3());
    }
    if (!point) return;
    const ortho = this.camera === this.ortho;
    const dist = this.distance();
    const wanted = wheelFactor(e.deltaY, e.deltaMode, e.ctrlKey);
    const r = zoomToward(
      [this.camera.position.x, this.camera.position.y, this.camera.position.z],
      [target.x, target.y, target.z],
      [point.x, point.y, point.z],
      wanted,
      dist,
      this.controls.minDistance,
      this.controls.maxDistance,
    );
    this.camera.position.set(...r.pos);
    target.set(...r.target);
    if (ortho) {
      this.ortho.zoom /= r.factor;
      this.ortho.updateProjectionMatrix();
    }
    this.camera.lookAt(target);
    this.dirty = true;
  };

  private onPointer = (e: PointerEvent) => {
    const t = this.tool;
    if (e.type === "pointerdown") {
      if (e.button !== 0 || e.shiftKey || t.kind === "orbit" || !this.model) return;
      if ((e.target as HTMLElement).closest?.("[data-vp-ui]")) return;
      if (t.kind === "paint") {
        if (!this.cast(e.clientX, e.clientY)) return;
        this.drag = { kind: "paint" };
        this.controls.enabled = false;
        this.host.setPointerCapture?.(e.pointerId);
        this.paintAt(e.clientX, e.clientY);
        return;
      }
      const param = this.ringHit(e.clientX, e.clientY);
      if (param) {
        const { centre, spinAxis } = this.pivot();
        const axis = param === "tilt" ? new THREE.Vector3(1, 0, 0) : spinAxis.clone();
        const helper = Math.abs(axis.z) < 0.9 ? new THREE.Vector3(0, 0, 1) : new THREE.Vector3(1, 0, 0);
        const u = new THREE.Vector3().crossVectors(axis, helper).normalize();
        const v = new THREE.Vector3().crossVectors(axis, u).normalize();
        const angle0 = this.ringAngle({ centre, axis, u, v }, e.clientX, e.clientY);
        if (angle0 === null) return;
        this.drag = { kind: "ring", param, centre, axis, u, v, angle0, value0: this.pose[param] };
      } else {
        const hit = this.cast(e.clientX, e.clientY);
        if (!hit) return;
        this.drag = { kind: "move", start: hit.point.clone(), plane: new THREE.Plane(new THREE.Vector3(0, 0, 1), -hit.point.z), place0: [this.pose.place[0], this.pose.place[1]] };
      }
      this.controls.enabled = false;
      this.host.setPointerCapture?.(e.pointerId);
      return;
    }
    const d = this.drag;
    if (!d) return;
    if (e.type === "pointermove") {
      if (d.kind === "paint") this.paintAt(e.clientX, e.clientY);
      else if (d.kind === "move") {
        const p = this.rayAt(e.clientX, e.clientY).intersectPlane(d.plane, new THREE.Vector3());
        if (!p) return;
        const place: [number, number] = [snap01(d.place0[0] + p.x - d.start.x), snap01(d.place0[1] + p.y - d.start.y)];
        if (place[0] === this.pose.place[0] && place[1] === this.pose.place[1]) return;
        this.pose.place = place;
        this.applyLive();
      } else {
        const a = this.ringAngle(d, e.clientX, e.clientY);
        if (a === null) return;
        const value = ringValue(d.param, d.value0, (angleDelta(d.angle0, a) * 180) / Math.PI);
        if (value === this.pose[d.param]) return;
        this.pose[d.param] = value;
        this.applyLive();
      }
      return;
    }
    // up / cancel
    this.host.releasePointerCapture?.(e.pointerId);
    this.endDrag();
  };

  /** The direction the piece is built upwards, in scene coordinates (for the slope of what is probed). */
  setBuildUp(up: P3) {
    this.up.set(...up).normalize();
  }

  /** Tints the faces that overhang (null = off). */
  setOverhang(o: OverhangView | null) {
    this.overhang = o;
    this.applyOverhang(o);
    this.dirty = true;
  }

  private applyOverhang(o: OverhangView | null) {
    this.overUniforms.uOverOn.value = o ? 1 : 0;
    if (o) {
      this.overUniforms.uOverUp.value.set(...o.up).normalize();
      this.overUniforms.uOverCos.value = Math.cos(THREE.MathUtils.degToRad(o.angle));
    }
  }

  /** Draws where the mesh is broken (null = off): open borders, shared or flipped edges, empty triangles. */
  setHealth(h: Health | null) {
    this.clearDiag();
    if (h) this.addHealth(this.diag, h);
    this.dirty = true;
  }

  private clearDiag() {
    for (const o of [...this.diag.children]) {
      this.diag.remove(o);
      const m = o as THREE.Mesh;
      m.geometry?.dispose();
      const mat = m.material as THREE.Material | undefined;
      if (mat instanceof LineMaterial) this.lineMats = this.lineMats.filter((x) => x !== mat);
      mat?.dispose();
    }
  }

  private addHealth(into: THREE.Object3D, h: Health) {
    const kinds: [[P3, P3][], string][] = [
      [h.open, "#ff3b30"],
      [h.nonManifold, "#d946ef"],
      [h.winding, "#ff9500"],
    ];
    const [w, hh] = this.viewSize();
    for (const [segs, color] of kinds) {
      if (!segs.length) continue;
      const g = new LineSegmentsGeometry().setPositions(segs.flatMap(([a, b]) => [...a, ...b]));
      const mat = new LineMaterial({ color: new THREE.Color(color).getHex(), linewidth: 3, depthTest: false, transparent: true });
      mat.resolution.set(w, hh);
      this.lineMats.push(mat);
      const l = new LineSegments2(g, mat);
      l.renderOrder = 10;
      into.add(l);
    }
    if (h.degenerate.length) {
      const g = new THREE.BufferGeometry().setAttribute("position", new THREE.Float32BufferAttribute(h.degenerate.flat(), 3));
      const pts = new THREE.Points(g, new THREE.PointsMaterial({ color: "#ffd60a", size: 9, sizeAttenuation: false, depthTest: false }));
      pts.renderOrder = 10;
      into.add(pts);
    }
  }

  /** Numbered pins on spots of the piece (null = none). They are HTML over the picture, never part of it. */
  setPins(pins: Pin[] | null) {
    for (const p of this.pins) p.el.remove();
    this.pins = (pins ?? []).map((data) => {
      const el = document.createElement("span");
      el.textContent = data.text;
      Object.assign(el.style, PIN, { background: data.color });
      this.pinLayer.appendChild(el);
      return { data, el };
    });
    this.dirty = true;
  }

  /** Flies the camera to look at a point of the piece (model coordinates), keeping the direction. */
  focus(model: P3) {
    const target = new THREE.Vector3(...model).applyMatrix4(this.frame);
    this.goTo(this.currentDir(), target, true, this.fitDistance() * 0.5);
  }

  /** Draws the points picked with the measure tool (scene coordinates) and returns what they say. */
  setMeasure(points: P3[]): Measurement | null {
    for (const o of [...this.tools.children]) {
      this.tools.remove(o);
      const m = o as THREE.Mesh;
      m.geometry?.dispose();
      const mat = m.material as THREE.Material | undefined;
      if (mat instanceof LineMaterial) this.lineMats = this.lineMats.filter((x) => x !== mat);
      mat?.dispose();
    }
    for (const l of this.measureLabels) l.el.remove();
    this.measureLabels = [];
    this.dirty = true;
    if (!points.length) return null;
    const color = "#00b3ff";
    const r = Math.max(this.radius * 0.012, 0.05);
    for (const p of points) {
      const dot = new THREE.Mesh(new THREE.SphereGeometry(r, 12, 8), new THREE.MeshBasicMaterial({ color, depthTest: false }));
      dot.position.set(...p);
      dot.renderOrder = 11;
      this.tools.add(dot);
    }
    const m = measure(points);
    if (!m) return null;
    const [w, h] = this.viewSize();
    const line = (pts: P3[]) => {
      const g = new LineSegmentsGeometry().setPositions(pts.slice(1).flatMap((q, i) => [...pts[i], ...q]));
      const mat = new LineMaterial({ color: new THREE.Color(color).getHex(), linewidth: 2.5, depthTest: false, transparent: true });
      mat.resolution.set(w, h);
      this.lineMats.push(mat);
      const l = new LineSegments2(g, mat);
      l.renderOrder = 11;
      this.tools.add(l);
    };
    line(points);
    const label = (text: string, at: THREE.Vector3) => {
      const el = document.createElement("span");
      el.textContent = text;
      Object.assign(el.style, LABEL, { borderColor: color });
      this.pinLayer.appendChild(el);
      this.measureLabels.push({ el, at });
    };
    for (let i = 1; i < points.length; i++) {
      const a = new THREE.Vector3(...points[i - 1]);
      const b = new THREE.Vector3(...points[i]);
      label(`${a.distanceTo(b).toFixed(2)} mm`, a.add(b).multiplyScalar(0.5));
    }
    if (m.circle) {
      const { centre, radius, normal } = m.circle;
      // the circle only helps when it is about the size of the piece, not a near-straight line's huge one
      if (radius < this.radius * 6) {
        const c = new THREE.Vector3(...centre);
        const nrm = new THREE.Vector3(...normal);
        const u = new THREE.Vector3(...points[0]).sub(c).normalize();
        const v = nrm.clone().cross(u);
        const ring: P3[] = [];
        for (let i = 0; i <= 64; i++) {
          const t = (i / 64) * Math.PI * 2;
          const q = c.clone().addScaledVector(u, Math.cos(t) * radius).addScaledVector(v, Math.sin(t) * radius);
          ring.push([q.x, q.y, q.z]);
        }
        line(ring);
      }
    }
    return m;
  }

  /** Floor grid, shadow catcher and light follow the model's bounds. */
  private layoutStage() {
    const bed = this.bedSize;
    const span = Math.max(80, Math.ceil((this.radius * 6) / 10) * 10, bed ? Math.ceil((Math.max(bed[0], bed[1]) * 1.4) / 10) * 10 : 0);
    const gx = bed ? 0 : this.center.x;
    const gy = bed ? 0 : this.center.y;
    const floor = this.box.min.z - 0.02;
    this.scene.remove(this.grid);
    this.grid.geometry.dispose();
    this.grid = new THREE.GridHelper(span, span / 5, 0x888888, 0x888888);
    this.grid.rotation.x = Math.PI / 2;
    this.grid.position.set(gx, gy, floor);
    const gm = this.grid.material as THREE.LineBasicMaterial;
    gm.transparent = true;
    gm.opacity = 0.35;
    this.scene.add(this.grid);
    this.applyTheme();

    this.shadow.scale.set(span, span, 1);
    this.shadow.position.set(gx, gy, floor);

    const k = Math.max(1, this.radius / 20);
    this.sun.position.copy(this.center).add(new THREE.Vector3(18, -22, 40).multiplyScalar(k));
    this.sun.target.position.copy(this.center);
    const ext = this.radius * 1.8;
    const cam = this.sun.shadow.camera;
    cam.left = cam.bottom = -ext;
    cam.right = cam.top = ext;
    cam.far = 200 * k;
    cam.updateProjectionMatrix();
    this.applyTheme();
  }

  setView(name: ViewName, animate = true) {
    this.goTo(VIEW_DIR[name].clone().normalize(), this.center, animate);
  }

  fit(animate = true) {
    this.goTo(this.currentDir(), this.center, animate);
  }

  /**
   * A PNG (base64) of the scene with the given overrides, at any size. It changes the viewer for
   * the length of this synchronous call and puts everything back before the browser paints, so
   * the user sees no flicker.
   */
  capture(o: CaptureOptions): Captured {
    if (!this.model) throw new Error("There is nothing to show: the model is empty.");
    if (this.tween) {
      this.applyTween(this.tween, 1);
      this.tween = null;
    }
    const style = this.style;
    const section = this.section;
    const wasOrtho = this.camera === this.ortho;
    const saved = {
      persp: { p: this.persp.position.clone(), q: this.persp.quaternion.clone() },
      ortho: { p: this.ortho.position.clone(), q: this.ortho.quaternion.clone(), zoom: this.ortho.zoom },
      target: this.controls.target.clone(),
      bg: this.renderer.getClearColor(new THREE.Color()).clone(),
      alpha: this.renderer.getClearAlpha(),
      ratio: this.renderer.getPixelRatio(),
    };
    // what the user has switched on for analysis stays out of the picture, unless the caller asks for it
    const diagWas = this.diag.visible;
    const toolsWas = this.tools.visible;
    this.diag.visible = false;
    this.tools.visible = false;
    const overWas = this.over.visible;
    const ringsWas = this.rings.visible;
    this.over.visible = false;
    this.rings.visible = false;
    this.applyOverhang(o.overhang ?? null);
    let extra: THREE.Group | null = null;
    const w = Math.round(THREE.MathUtils.clamp(o.width ?? this.host.clientWidth, 16, 2048));
    const h = Math.round(THREE.MathUtils.clamp(o.height ?? this.host.clientHeight, 16, 2048));
    try {
      if (style) {
        this.setStyle({
          ...style,
          turntable: false,
          metalColor: o.metalColor ?? style.metalColor,
          display: o.shading ?? style.display,
          ortho: o.orthographic ?? style.ortho,
          grid: o.grid ?? style.grid,
          axes: o.axes ?? style.axes,
          dimensions: o.dimensions ?? style.dimensions,
        });
      }
      if (o.section !== undefined) this.setSection(o.section);

      // size first: the fit distance depends on the aspect ratio
      this.capSize = [w, h];
      this.renderer.setPixelRatio(1);
      this.renderer.setSize(w, h, false);
      this.setViewport(w, h);
      if (o.health) {
        extra = new THREE.Group();
        extra.matrixAutoUpdate = false;
        extra.matrix.copy(this.frame);
        this.addHealth(extra, o.health);
        this.scene.add(extra);
      }

      if (o.view || o.azimuth !== undefined || o.elevation !== undefined || o.zoom !== undefined || o.target) {
        const cur = this.currentDir();
        let az = Math.atan2(cur.x, -cur.y);
        let el = Math.asin(THREE.MathUtils.clamp(cur.z, -1, 1));
        if (o.view) {
          const d = VIEW_DIR[o.view].clone().normalize();
          az = Math.atan2(d.x, -d.y);
          el = Math.asin(d.z);
        }
        if (o.azimuth !== undefined) az = THREE.MathUtils.degToRad(o.azimuth);
        if (o.elevation !== undefined) el = THREE.MathUtils.degToRad(THREE.MathUtils.clamp(o.elevation, -89.9, 89.9));
        const dir = new THREE.Vector3(Math.sin(az) * Math.cos(el), -Math.cos(az) * Math.cos(el), Math.sin(el));
        const zoom = o.zoom ?? this.fitDistance() / this.distance();
        const dist = this.fitDistance() / Math.max(zoom, 0.01);
        const target = o.target ? new THREE.Vector3(...o.target) : this.controls.target.clone();
        this.controls.target.copy(target);
        this.camera.position.copy(target).addScaledVector(dir, dist);
        this.ortho.zoom = ORTHO_HALF / (dist * TAN_HALF);
        this.ortho.updateProjectionMatrix();
        this.camera.lookAt(target);
      }
      this.camera.updateMatrixWorld();

      const bg = (o.background ?? "transparent").toLowerCase();
      if (bg === "transparent") this.renderer.setClearColor(0x000000, 0);
      else this.renderer.setClearColor(new THREE.Color(bg), 1);

      this.marks = [];
      this.updateAxes();
      this.renderer.shadowMap.needsUpdate = true;
      this.draw();
      this.updateLabels();

      const out = document.createElement("canvas");
      out.width = w;
      out.height = h;
      const ctx = out.getContext("2d")!;
      ctx.drawImage(this.renderer.domElement, 0, 0, w, h);
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.lineJoin = "round";
      const halo = bg === "transparent" || bg === "white" ? "#ffffffcc" : "#000000aa";
      for (const m of this.marks) {
        ctx.font = `${m.px}px sans-serif`;
        ctx.lineWidth = 3;
        ctx.strokeStyle = halo;
        ctx.strokeText(m.text, m.x, m.y);
        ctx.fillStyle = m.color;
        ctx.fillText(m.text, m.x, m.y);
      }
      const png = out.toDataURL("image/png").split(",")[1];
      let before: string | undefined;
      let diff: string | undefined;
      let changed: number | undefined;
      const altModel = o.alt ? this.buildAlt(o.alt) : null;
      if (altModel && this.model) {
        // the earlier version in place of the current one, same camera and light
        altModel.matrixAutoUpdate = false;
        altModel.matrix.copy(this.frame);
        const prev = document.createElement("canvas");
        prev.width = w;
        prev.height = h;
        this.model.visible = false;
        this.scene.add(altModel);
        try {
          this.renderer.shadowMap.needsUpdate = true;
          this.draw();
          prev.getContext("2d")!.drawImage(this.renderer.domElement, 0, 0, w, h);
        } finally {
          this.scene.remove(altModel);
          altModel.traverse((x) => (x as THREE.Mesh).geometry?.dispose());
          this.model.visible = true;
        }
        before = prev.toDataURL("image/png").split(",")[1];
        const d = diffCanvas(out, prev);
        diff = d.canvas.toDataURL("image/png").split(",")[1];
        changed = d.changed;
      }
      let annotated: string | undefined;
      if (o.pins?.length) {
        // a copy: the picture above is already encoded and stays exactly as rendered
        const copy = document.createElement("canvas");
        copy.width = w;
        copy.height = h;
        const c2 = copy.getContext("2d")!;
        c2.drawImage(out, 0, 0);
        this.drawPins(c2, o.pins, w, h);
        annotated = copy.toDataURL("image/png").split(",")[1];
      }
      return { png, width: w, height: h, annotated, before, diff, changed };
    } finally {
      if (extra) {
        this.scene.remove(extra);
        extra.traverse((x) => {
          const m = x as THREE.Mesh;
          m.geometry?.dispose();
          const mat = m.material as THREE.Material | undefined;
          if (mat instanceof LineMaterial) this.lineMats = this.lineMats.filter((l) => l !== mat);
          mat?.dispose();
        });
      }
      this.diag.visible = diagWas;
      this.tools.visible = toolsWas;
      this.over.visible = overWas;
      this.rings.visible = ringsWas;
      this.applyOverhang(this.overhang);
      this.marks = null;
      this.capSize = null;
      if (style) this.setStyle(style);
      this.setSection(section);
      this.persp.position.copy(saved.persp.p);
      this.persp.quaternion.copy(saved.persp.q);
      this.ortho.position.copy(saved.ortho.p);
      this.ortho.quaternion.copy(saved.ortho.q);
      this.ortho.zoom = saved.ortho.zoom;
      this.controls.target.copy(saved.target);
      if ((this.camera === this.ortho) !== wasOrtho) this.setOrtho(wasOrtho);
      this.renderer.setPixelRatio(saved.ratio);
      this.renderer.setClearColor(saved.bg, saved.alpha);
      this.resize(); // canvas size and projections back to the host's
      this.camera.updateMatrixWorld();
      this.dirty = true;
    }
  }

  /** A throwaway copy of the piece from `mesh`, in the current look (no BVH, no supports). */
  private buildAlt(mesh: MeshBuf): THREE.Group | null {
    const built = shadedMesh(mesh);
    if (!built) return null;
    const body = new THREE.Mesh(built.geometry, this.metalMat);
    body.castShadow = true;
    if (built.edges) {
      const e = new THREE.LineSegments(built.edges, this.edgeMat);
      e.visible = this.style?.display === "edges" || this.style?.display === "xray";
      body.add(e);
    }
    return new THREE.Group().add(body);
  }

  dispose() {
    cancelAnimationFrame(this.raf);
    this.ro.disconnect();
    this.themeObserver.disconnect();
    this.scheme.removeEventListener("change", this.onRetheme);
    for (const type of ["pointerdown", "pointermove", "pointerup", "pointercancel"] as const) this.host.removeEventListener(type, this.onPointer, true);
    this.host.removeEventListener("wheel", this.onWheel, true);
    for (const k of [...this.overItems.keys()]) this.dropOverlay(k);
    this.setBed(null);
    this.controls.dispose();
    this.bvh.dispose();
    this.scene.traverse((o) => {
      const m = o as THREE.Mesh;
      m.geometry?.dispose();
    });
    this.clearParts();
    this.hiddenMat.dispose();
    this.metalMat.dispose();
    this.supportMat.dispose();
    this.sprueMat.dispose();
    this.edgeMat.dispose();
    this.composer?.dispose();
    this.renderer.dispose();
    this.renderer.forceContextLoss();
    this.labelLayer.remove();
    this.tickLayer.remove();
    this.pinLayer.remove();
    this.axesLines?.geometry.dispose();
    this.renderer.domElement.remove();
  }

  // ---- internals ----

  private applyTheme() {
    const css = getComputedStyle(this.host);
    this.edgeMat.color.set(css.getPropertyValue("--text").trim() || "#888888");
    const grid = this.grid.material as THREE.LineBasicMaterial;
    grid.color.set(css.getPropertyValue("--grid").trim() || css.getPropertyValue("--muted").trim() || "#888888");
    grid.opacity = parseFloat(css.getPropertyValue("--grid-opacity")) || 0.35;
  }

  private currentDir() {
    return this.camera.position.clone().sub(this.controls.target).normalize();
  }

  private distance() {
    return this.camera === this.persp
      ? this.camera.position.distanceTo(this.controls.target)
      : ORTHO_HALF / (this.ortho.zoom * TAN_HALF);
  }

  /**
   * The camera may come as close as a third of the piece's radius and go as far as four times the distance that
   * frames it, so zooming out never loses the piece (wheel, pinch and dolly all go through these limits).
   */
  private limitZoom() {
    const min = this.radius * 0.3;
    const max = this.fitDistance() * 4;
    this.controls.minDistance = min;
    this.controls.maxDistance = max;
    this.controls.minZoom = ORTHO_HALF / (max * TAN_HALF);
    this.controls.maxZoom = ORTHO_HALF / (min * TAN_HALF);
  }

  private fitDistance() {
    const aspect = this.persp.aspect;
    const half = Math.atan(TAN_HALF * Math.min(1, aspect)); // limiting half-angle
    return (this.radius * 1.2) / Math.sin(half);
  }

  private goTo(dir: THREE.Vector3, target: THREE.Vector3, animate: boolean, distance?: number) {
    const dist = distance ?? this.fitDistance();
    const zoom = ORTHO_HALF / (dist * TAN_HALF);
    const tw: Tween = {
      t0: performance.now(),
      dur: animate ? 420 : 0,
      fromDir: this.currentDir(),
      toDir: dir,
      fromDist: this.distance(),
      toDist: dist,
      fromTarget: this.controls.target.clone(),
      toTarget: target.clone(),
      fromZoom: this.ortho.zoom,
      toZoom: zoom,
    };
    if (animate) this.tween = tw;
    else this.applyTween(tw, 1);
    this.redraw();
  }

  private applyTween(tw: Tween, t: number) {
    const e = 1 - Math.pow(1 - t, 3);
    const dir = tw.fromDir.clone().applyQuaternion(
      new THREE.Quaternion().slerp(new THREE.Quaternion().setFromUnitVectors(tw.fromDir, tw.toDir), e),
    );
    const dist = THREE.MathUtils.lerp(tw.fromDist, tw.toDist, e);
    this.controls.target.lerpVectors(tw.fromTarget, tw.toTarget, e);
    this.camera.position.copy(this.controls.target).addScaledVector(dir, dist);
    this.ortho.zoom = THREE.MathUtils.lerp(tw.fromZoom, tw.toZoom, e);
    this.ortho.updateProjectionMatrix();
    this.camera.lookAt(this.controls.target);
  }

  private setOrtho(on: boolean) {
    const next = on ? this.ortho : this.persp;
    if (next === this.camera) return;
    const dir = this.currentDir();
    const dist = this.distance();
    const target = this.controls.target.clone();
    if (on) this.ortho.zoom = ORTHO_HALF / (dist * TAN_HALF);
    this.camera = next;
    next.position.copy(target).addScaledVector(dir, dist);
    next.lookAt(target);
    this.controls.object = next;
    this.controls.update();
    this.resize();
  }

  private viewSize(): [number, number] {
    return this.capSize ?? [this.host.clientWidth, this.host.clientHeight];
  }

  private resize() {
    const w = Math.max(1, this.host.clientWidth);
    const h = Math.max(1, this.host.clientHeight);
    this.renderer.setSize(w, h);
    this.setViewport(w, h);
    this.limitZoom();
    this.dirty = true;
  }

  /** Aspect ratio and frustum for a `w` × `h` picture, without touching the canvas. */
  private setViewport(w: number, h: number) {
    for (const m of this.lineMats) m.resolution.set(w, h);
    const a = w / h;
    this.persp.aspect = a;
    this.persp.updateProjectionMatrix();
    this.ortho.left = -ORTHO_HALF * a;
    this.ortho.right = ORTHO_HALF * a;
    this.ortho.top = ORTHO_HALF;
    this.ortho.bottom = -ORTHO_HALF;
    this.ortho.updateProjectionMatrix();
  }

  private hideAxes() {
    if (this.axesLines) this.axesLines.visible = false;
    for (const t of this.ticks) t.style.display = "none";
  }

  /**
   * Axes through the origin like a CAD view: X and Y run along the floor, Z stands up from it,
   * all long enough to cross the stage. Ticks are numbered every 1-2-5 step that follows the
   * zoom, only around what is on screen, and the numbers shrink with distance (perspective).
   * X/Y read in scene coordinates; Z reads as height above the floor.
   */
  private updateAxes() {
    if (!this.style?.axes || !this.model) return this.hideAxes();
    const floor = this.box.min.z;
    const half = Math.max(80, Math.ceil((this.radius * 6) / 10) * 10) / 2;
    const c = this.center;
    const xlo = Math.min(c.x - half, 0), xhi = Math.max(c.x + half, 0);
    const ylo = Math.min(c.y - half, 0), yhi = Math.max(c.y + half, 0);
    const zhi = Math.max(this.box.max.z, floor) + half;

    const raw = this.distance() / 14;
    const pow = Math.pow(10, Math.floor(Math.log10(raw)));
    const f = raw / pow;
    const step = pow * (f < 1.5 ? 1 : f < 3.5 ? 2 : f < 7.5 ? 5 : 10);
    const tg = this.controls.target;
    const win = step * 14;
    const range = (lo: number, hi: number, near: number) => {
      const out: number[] = [];
      const a = Math.max(lo, near - win), b = Math.min(hi, near + win);
      for (let v = Math.ceil(a / step) * step; v <= b + 1e-9 && out.length < 40; v += step) out.push(+v.toFixed(6));
      return out;
    };
    const xs = range(xlo, xhi, tg.x);
    const ys = range(ylo, yhi, tg.y);
    const zs = range(0, zhi - floor, tg.z - floor);

    const key = [step, floor, xs[0], xs.length, ys[0], ys.length, zs[0], zs.length, xlo, xhi, ylo, yhi, zhi].join("|");
    if (key !== this.axesKey) {
      this.axesKey = key;
      const pts: number[] = [];
      const cols: number[] = [];
      const seg = (p: number[], q: number[], col: THREE.Color) => {
        pts.push(...p, ...q);
        cols.push(col.r, col.g, col.b, col.r, col.g, col.b);
      };
      const red = new THREE.Color("#e0524d"), green = new THREE.Color("#52b86a"), blue = new THREE.Color("#4b8fe0");
      const tk = step * 0.1;
      seg([xlo, 0, floor], [xhi, 0, floor], red);
      seg([0, ylo, floor], [0, yhi, floor], green);
      seg([0, 0, floor], [0, 0, zhi], blue);
      for (const v of xs) seg([v, -tk, floor], [v, tk, floor], red);
      for (const v of ys) seg([-tk, v, floor], [tk, v, floor], green);
      for (const v of zs) seg([-tk, 0, floor + v], [tk, 0, floor + v], blue);
      if (!this.axesLines) {
        this.axesLines = new THREE.LineSegments(
          new THREE.BufferGeometry(),
          new THREE.LineBasicMaterial({ vertexColors: true, depthTest: false, transparent: true, opacity: 0.9 }),
        );
        this.axesLines.renderOrder = 10;
        this.scene.add(this.axesLines);
      }
      this.axesLines.geometry.dispose();
      const g = new THREE.BufferGeometry();
      g.setAttribute("position", new THREE.Float32BufferAttribute(pts, 3));
      g.setAttribute("color", new THREE.Float32BufferAttribute(cols, 3));
      this.axesLines.geometry = g;
    }
    this.axesLines!.visible = true;

    const decimals = Math.max(0, -Math.floor(Math.log10(step)));
    const off = step * 0.3;
    const items: { p: THREE.Vector3; text: string; axis: "x" | "y" | "z" }[] = [];
    for (const v of xs) items.push({ p: new THREE.Vector3(v, -off, floor), text: v.toFixed(decimals), axis: "x" });
    for (const v of ys) items.push({ p: new THREE.Vector3(-off, v, floor), text: v.toFixed(decimals), axis: "y" });
    for (const v of zs) if (v > 0) items.push({ p: new THREE.Vector3(-off, 0, floor + v), text: v.toFixed(decimals), axis: "z" });

    const [w, h] = this.viewSize();
    const dTarget = this.distance();
    while (this.ticks.length < items.length) {
      const l = document.createElement("span");
      Object.assign(l.style, TICK);
      this.tickLayer.appendChild(l);
      this.ticks.push(l);
    }
    this.ticks.forEach((l, i) => {
      const it = items[i];
      if (!it) return void (l.style.display = "none");
      const v = it.p.clone().project(this.camera);
      l.style.display = v.z > 1 ? "none" : "";
      l.style.color = AXIS_COLOR[it.axis];
      l.textContent = it.text;
      const depth = this.camera === this.persp ? this.camera.position.distanceTo(it.p) : dTarget;
      const px = THREE.MathUtils.clamp(13 * (dTarget / depth), 7, 22);
      l.style.fontSize = `${px.toFixed(1)}px`;
      l.style.transform = `translate(-50%, -50%) translate(${(v.x * 0.5 + 0.5) * w}px, ${(-v.y * 0.5 + 0.5) * h}px)`;
      if (this.marks && v.z <= 1) {
        const color = AXIS_COLOR[it.axis];
        this.marks.push({ x: (v.x * 0.5 + 0.5) * w, y: (-v.y * 0.5 + 0.5) * h, text: it.text, color, px });
      }
    });
  }

  /** Is the point (scene coordinates) in view, and not hidden behind the piece? */
  private visibleFromCamera(p: THREE.Vector3): boolean {
    if (!this.model) return false;
    if (!this.pickable()) return true;
    const from = this.camera.position;
    const dir = p.clone().sub(from);
    const d = dir.length();
    this.rc.set(from, dir.normalize());
    this.rc.far = d;
    this.rc.near = 0;
    const hit = this.rc.intersectObjects(this.model.children, false)[0];
    this.rc.far = Infinity;
    return !hit || hit.distance > d - Math.max(0.15, this.radius * 0.02);
  }

  /** Puts the pins and the measurement labels over the spots they belong to. */
  private updatePins(occlude = true) {
    const [w, h] = this.viewSize();
    const place = (el: HTMLElement, at: THREE.Vector3) => {
      const v = at.clone().project(this.camera);
      el.style.transform = `translate(-50%, -50%) translate(${(v.x * 0.5 + 0.5) * w}px, ${(-v.y * 0.5 + 0.5) * h}px)`;
      el.style.visibility = v.z > 1 ? "hidden" : "visible";
    };
    for (const p of this.pins) {
      const at = new THREE.Vector3(...p.data.at).applyMatrix4(this.frame);
      place(p.el, at);
      if (occlude) p.el.style.opacity = this.visibleFromCamera(at) ? "1" : "0.35";
    }
    for (const l of this.measureLabels) place(l.el, l.at);
  }

  /** The pins drawn on a copy of the picture: a dot with its number, dimmed when the spot is behind the piece. */
  private drawPins(ctx: CanvasRenderingContext2D, pins: Pin[], w: number, h: number) {
    const taken: [number, number][] = [];
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    for (const pin of pins) {
      const at = new THREE.Vector3(...pin.at).applyMatrix4(this.frame);
      const v = at.clone().project(this.camera);
      if (v.z > 1) continue;
      let x = (v.x * 0.5 + 0.5) * w;
      let y = (-v.y * 0.5 + 0.5) * h;
      // pins landing on top of each other fan out upwards
      while (taken.some(([tx, ty]) => Math.hypot(tx - x, ty - y) < 22)) y -= 22;
      taken.push([x, y]);
      const r = Math.max(10, Math.min(w, h) / 40);
      ctx.save();
      ctx.globalAlpha = this.visibleFromCamera(at) ? 1 : 0.45;
      ctx.beginPath();
      ctx.arc(x, y, r, 0, Math.PI * 2);
      ctx.fillStyle = pin.color;
      ctx.fill();
      ctx.lineWidth = 2.5;
      ctx.strokeStyle = "#ffffff";
      ctx.stroke();
      ctx.fillStyle = "#ffffff";
      ctx.font = `700 ${Math.round(r * 1.1)}px sans-serif`;
      ctx.fillText(pin.text, x, y + 0.5);
      ctx.restore();
    }
  }

  private updateLabels() {
    if (!this.style?.dimensions || !this.model) return;
    const { min, max } = this.box;
    const s = this.box.getSize(new THREE.Vector3());
    const anchors: [THREE.Vector3, number][] = [
      [new THREE.Vector3((min.x + max.x) / 2, min.y, min.z), s.x],
      [new THREE.Vector3(max.x, (min.y + max.y) / 2, min.z), s.y],
      [new THREE.Vector3(min.x, min.y, (min.z + max.z) / 2), s.z],
    ];
    const [w, h] = this.viewSize();
    anchors.forEach(([p, len], i) => {
      const v = p.project(this.camera);
      const l = this.labels[i];
      l.textContent = `${len.toFixed(1)} mm`;
      l.style.transform = `translate(-50%, -50%) translate(${(v.x * 0.5 + 0.5) * w}px, ${(-v.y * 0.5 + 0.5) * h}px)`;
      l.style.visibility = v.z > 1 ? "hidden" : "visible";
      if (this.marks && v.z <= 1) {
        const color = getComputedStyle(this.host).getPropertyValue("--text").trim() || "#333333";
        this.marks.push({ x: (v.x * 0.5 + 0.5) * w, y: (-v.y * 0.5 + 0.5) * h, text: l.textContent ?? "", color, px: 13 });
      }
    });
  }

  private loop() {
    this.raf = requestAnimationFrame(this.loop);
    const now = performance.now();
    if (this.tween) {
      const t = this.tween.dur ? Math.min(1, (now - this.tween.t0) / this.tween.dur) : 1;
      this.applyTween(this.tween, t);
      if (t >= 1) this.tween = null;
      this.redraw();
    }
    const moving = !!this.tween || this.controls.update();
    const turning = this.controls.autoRotate;
    const interacting = moving || turning;
    if (interacting) {
      this.lastMove = now;
      this.settle = true;
    }
    // a heavy piece is drawn cheaper while the camera moves, and in full once it has rested a moment
    const heavy = this.triangles > HEAVY_TRIS;
    const settling = this.settle && !interacting && now - this.lastMove > 150;
    if (!this._dirty && !interacting && !settling) return;
    if (heavy && interacting && !this.lowRes && this.fullRatio > 1) {
      this.lowRes = true;
      this.renderer.setPixelRatio(1);
    } else if (settling && this.lowRes) {
      this.lowRes = false;
      this.renderer.setPixelRatio(this.fullRatio);
    }
    if (settling) this.settle = false;
    this._dirty = false;
    this.updateAxes(); // before drawing: it toggles and rebuilds the axis lines
    if (this.shadowStale) {
      this.renderer.shadowMap.needsUpdate = true;
      this.shadowStale = false;
    }
    this.draw(interacting); // AO only once the camera rests
    this.updateLabels();
    this.updatePins(!(heavy && interacting));
    if (!this.lastQ.equals(this.camera.quaternion)) {
      this.lastQ.copy(this.camera.quaternion);
      this.orientCbs.forEach((cb) => cb(this.lastQ));
    }
  }
}
