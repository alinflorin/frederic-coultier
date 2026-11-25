import { useCallback, useEffect, useRef, useState } from "react";
import { Button, Checkbox, Group, Loader, Modal, NativeSelect, Slider, Stack, Text } from "@mantine/core";
import { useTranslation } from "react-i18next";
import * as THREE from "three";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import { RoomEnvironment } from "three/examples/jsm/environments/RoomEnvironment.js";
import { readAsset, writeAsset, type AssetInfo } from "../api";
import { MAX_TRIANGLES, SculptMesh, parseStl, type Brush, type BrushKind } from "../sculpt/engine";
import { ConfirmDialog } from "./ConfirmDialog";
import { Note } from "./form";

const TOOLS: BrushKind[] = ["draw", "smooth", "grab", "inflate", "flatten"];
const AXES = ["x", "y", "z"] as const;

const errorText = (e: unknown) => (e instanceof Error ? e.message : typeof e === "string" ? e : JSON.stringify(e));

/**
 * Sculpt an imported STL: brushes push, pull, smooth and drag the surface, and Save writes the
 * result back over the asset, so `import("name.stl")` in the model picks it up.
 */
export function SculptDialog({
  assets,
  initial,
  onSaved,
  onClose,
}: {
  assets: AssetInfo[];
  initial: string;
  /** The asset was overwritten: the model has to be rendered again. */
  onSaved: (info: AssetInfo) => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const host = useRef<HTMLDivElement>(null);
  const [name, setName] = useState(initial);
  const [mesh, setMesh] = useState<SculptMesh | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [tool, setTool] = useState<BrushKind>("draw");
  const [radius, setRadius] = useState(8); // percent of the mesh's size
  const [strength, setStrength] = useState(50);
  const [invert, setInvert] = useState(false);
  const [sym, setSym] = useState<[boolean, boolean, boolean]>([false, false, false]);
  const [, setTick] = useState(0);
  const [saving, setSaving] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [tooBig, setTooBig] = useState(false);
  const redraw = useRef<() => void>(() => {});

  // the brush as the pointer handlers see it, without re-creating them on every slider move
  const brushRef = useRef<Brush>({ kind: "draw", radius: 1, strength: 0.5, invert: false, sym: [false, false, false] });
  brushRef.current = { kind: tool, radius: ((mesh?.diag ?? 1) * radius) / 200, strength: strength / 100, invert, sym };

  useEffect(() => {
    let live = true;
    let made: SculptMesh | null = null;
    setLoading(true);
    setError(null);
    setMesh(null);
    readAsset(name)
      .then((buf) => {
        if (!live) return;
        const parsed = parseStl(buf);
        if (!parsed.idx.length) throw new Error(t("sculpt.empty"));
        made = new SculptMesh(parsed);
        setMesh(made);
      })
      .catch((e) => live && setError(errorText(e)))
      .finally(() => live && setLoading(false));
    return () => {
      live = false;
      made?.dispose();
    };
  }, [name, t]);

  // the 3D view
  useEffect(() => {
    const el = host.current;
    if (!el || !mesh) return;
    const renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true });
    renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
    renderer.toneMapping = THREE.ACESFilmicToneMapping;
    Object.assign(renderer.domElement.style, { display: "block", touchAction: "none", width: "100%", height: "100%" });
    el.appendChild(renderer.domElement);

    const scene = new THREE.Scene();
    const pmrem = new THREE.PMREMGenerator(renderer);
    scene.environment = pmrem.fromScene(new RoomEnvironment(), 0.04).texture;
    pmrem.dispose();
    const key = new THREE.DirectionalLight(0xffffff, 1.4);
    scene.add(key);

    const material = new THREE.MeshStandardMaterial({ color: 0xb8b8c0, metalness: 0.25, roughness: 0.55 });
    const body = new THREE.Mesh(mesh.geometry, material);
    scene.add(body);
    mesh.onGeometry = () => {
      body.geometry = mesh.geometry;
      setTick((n) => n + 1);
      draw();
    };

    const ring = new THREE.Mesh(
      new THREE.RingGeometry(0.96, 1, 64),
      new THREE.MeshBasicMaterial({ color: 0xff9a2e, depthTest: false, transparent: true, opacity: 0.9, side: THREE.DoubleSide }),
    );
    ring.renderOrder = 5;
    ring.visible = false;
    scene.add(ring);

    const camera = new THREE.PerspectiveCamera(40, 1, mesh.diag / 500, mesh.diag * 50);
    camera.up.set(0, 0, 1);
    camera.position.copy(mesh.center).add(new THREE.Vector3(0.9, -1.3, 0.8).multiplyScalar(mesh.diag * 0.9));
    camera.lookAt(mesh.center);

    let frame = 0;
    const draw = () => {
      if (frame) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        key.position.copy(camera.position);
        renderer.render(scene, camera);
      });
    };
    redraw.current = draw;

    const ray = new THREE.Raycaster();
    const ndc = new THREE.Vector2();
    const rayAt = (e: PointerEvent) => {
      const r = renderer.domElement.getBoundingClientRect();
      ndc.set(((e.clientX - r.left) / r.width) * 2 - 1, -((e.clientY - r.top) / r.height) * 2 + 1);
      ray.setFromCamera(ndc, camera);
      return ray.ray;
    };

    let stroking = false;
    let last: THREE.Vector3 | null = null;
    let plane: THREE.Plane | null = null;
    let anchor = new THREE.Vector3();
    let controls: OrbitControls;

    // registered before the orbit controls, so a press on the model can switch them off first
    const down = (e: PointerEvent) => {
      if (e.button !== 0 || e.altKey || e.ctrlKey || e.metaKey) return;
      const hit = mesh.pick(rayAt(e));
      if (!hit) return;
      controls.enabled = false;
      stroking = true;
      renderer.domElement.setPointerCapture(e.pointerId);
      mesh.beginStroke();
      const brush = brushRef.current;
      if (brush.kind === "grab") {
        mesh.beginGrab(brush, hit);
        plane = new THREE.Plane().setFromNormalAndCoplanarPoint(camera.getWorldDirection(new THREE.Vector3()), hit.point);
        anchor = hit.point.clone();
      } else {
        mesh.dab(brush, hit);
        last = hit.point.clone();
      }
      draw();
    };
    const move = (e: PointerEvent) => {
      const r = rayAt(e);
      const brush = brushRef.current;
      if (stroking && brush.kind === "grab" && plane) {
        const at = r.intersectPlane(plane, new THREE.Vector3());
        if (at) mesh.moveGrab(at.sub(anchor));
        draw();
        return;
      }
      const hit = mesh.pick(r);
      if (!hit) {
        ring.visible = false;
        draw();
        return;
      }
      ring.visible = true;
      ring.position.copy(hit.point).addScaledVector(hit.normal, mesh.diag * 1e-4);
      ring.quaternion.setFromUnitVectors(new THREE.Vector3(0, 0, 1), hit.normal);
      ring.scale.setScalar(brush.radius);
      if (stroking && last) {
        // dabs are spaced along the path, so a fast stroke is as even as a slow one
        const step = Math.max(brush.radius * 0.2, mesh.diag * 1e-4);
        const gap = hit.point.distanceTo(last);
        const n = Math.floor(gap / step);
        for (let i = 1; i <= n; i++) {
          const p = last.clone().lerp(hit.point, i / n);
          mesh.dab(brush, { point: p, normal: hit.normal });
        }
        if (n > 0) last = hit.point.clone();
      }
      draw();
    };
    const up = (e: PointerEvent) => {
      if (!stroking) return;
      stroking = false;
      last = null;
      plane = null;
      controls.enabled = true;
      if (renderer.domElement.hasPointerCapture(e.pointerId)) renderer.domElement.releasePointerCapture(e.pointerId);
      mesh.endStroke();
      setTick((n) => n + 1);
    };
    const leave = () => {
      if (!stroking) ring.visible = false;
      draw();
    };
    renderer.domElement.addEventListener("pointerdown", down);
    renderer.domElement.addEventListener("pointermove", move);
    renderer.domElement.addEventListener("pointerup", up);
    renderer.domElement.addEventListener("pointercancel", up);
    renderer.domElement.addEventListener("pointerleave", leave);

    controls = new OrbitControls(camera, renderer.domElement);
    controls.target.copy(mesh.center);
    controls.enableDamping = false;
    controls.screenSpacePanning = true;
    // left button is the brush; orbit and pan are right and middle (and a left drag on empty space)
    controls.mouseButtons = { LEFT: THREE.MOUSE.ROTATE, MIDDLE: THREE.MOUSE.DOLLY, RIGHT: THREE.MOUSE.PAN };
    controls.minDistance = mesh.diag * 0.1;
    controls.maxDistance = mesh.diag * 20;
    controls.addEventListener("change", draw);
    // the constructor aimed the camera at the origin; aim it at the mesh now, before the first picture
    controls.update();

    const resize = () => {
      const w = Math.max(el.clientWidth, 1), h = Math.max(el.clientHeight, 1);
      renderer.setSize(w, h, false);
      camera.aspect = w / h;
      camera.updateProjectionMatrix();
      draw();
    };
    const ro = new ResizeObserver(resize);
    ro.observe(el);
    resize();
    return () => {
      cancelAnimationFrame(frame);
      ro.disconnect();
      controls.dispose();
      for (const [ev, fn] of [["pointerdown", down], ["pointermove", move], ["pointerup", up], ["pointercancel", up], ["pointerleave", leave]] as const) {
        renderer.domElement.removeEventListener(ev, fn as EventListener);
      }
      mesh.onGeometry = null;
      ring.geometry.dispose();
      (ring.material as THREE.Material).dispose();
      material.dispose();
      scene.environment?.dispose();
      renderer.dispose();
      renderer.domElement.remove();
      redraw.current = () => {};
    };
  }, [mesh]);

  const undo = useCallback(() => { mesh?.undo(); setTick((n) => n + 1); redraw.current(); }, [mesh]);
  const redo = useCallback(() => { mesh?.redo(); setTick((n) => n + 1); redraw.current(); }, [mesh]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = e.ctrlKey || e.metaKey;
      if (mod && e.key.toLowerCase() === "z") { e.preventDefault(); if (e.shiftKey) redo(); else undo(); }
      else if (mod && e.key.toLowerCase() === "y") { e.preventDefault(); redo(); }
      else if (!mod && e.key === "[") setRadius((r) => Math.max(1, r - 1));
      else if (!mod && e.key === "]") setRadius((r) => Math.min(40, r + 1));
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [undo, redo]);

  const save = async (andClose: boolean) => {
    if (!mesh) return;
    setSaving(true);
    try {
      const info = await writeAsset(name, mesh.toStl());
      mesh.markSaved();
      onSaved(info);
      if (andClose) onClose();
    } catch (e) {
      setError(t("sculpt.saveFailed", { error: errorText(e) }));
    } finally {
      setSaving(false);
    }
  };
  const close = () => (mesh?.changed ? setConfirm(true) : onClose());

  return (
    <>
      <Modal opened onClose={close} fullScreen title={t("sculpt.title", { name })} closeOnEscape={false} padding="sm" styles={{ body: { height: "calc(100% - 60px)", display: "flex", flexDirection: "column" } }}>
        <div style={{ flex: 1, minHeight: 0, display: "flex", gap: 12 }}>
          <Stack gap="sm" w={230} style={{ flexShrink: 0, overflowY: "auto" }}>
            {assets.length > 1 && (
              <NativeSelect
                size="xs"
                aria-label={t("sculpt.mesh")}
                value={name}
                disabled={!!mesh?.changed}
                data={assets.map((a) => a.name)}
                onChange={(e) => setName(e.currentTarget.value)}
              />
            )}
            <Stack gap={4}>
              <Text size="xs" fw={600} c="dimmed">{t("sculpt.brush")}</Text>
              {TOOLS.map((k) => (
                <Button key={k} size="xs" variant={tool === k ? "filled" : "default"} justify="flex-start" onClick={() => setTool(k)}>
                  {t(`sculpt.tools.${k}`)}
                </Button>
              ))}
            </Stack>
            <Stack gap={2}>
              <Text size="xs">{t("sculpt.radius")} · {radius}%</Text>
              <Slider min={1} max={40} value={radius} onChange={setRadius} label={null} />
              <Text size="xs" mt={6}>{t("sculpt.strength")} · {strength}%</Text>
              <Slider min={1} max={100} value={strength} onChange={setStrength} label={null} />
            </Stack>
            <Checkbox size="xs" label={t("sculpt.invert")} checked={invert} disabled={tool !== "draw" && tool !== "inflate"} onChange={(e) => setInvert(e.currentTarget.checked)} />
            <Stack gap={4}>
              <Text size="xs" fw={600} c="dimmed">{t("sculpt.symmetry")}</Text>
              <Group gap="sm">
                {AXES.map((a, i) => (
                  <Checkbox key={a} size="xs" label={a.toUpperCase()} checked={sym[i]} onChange={(e) => { const on = e.currentTarget.checked; setSym((s) => s.map((v, j) => (j === i ? on : v)) as [boolean, boolean, boolean]); }} />
                ))}
              </Group>
            </Stack>
            <Group gap="xs">
              <Button size="xs" variant="default" disabled={!mesh?.canUndo} onClick={undo}>{t("sculpt.undo")}</Button>
              <Button size="xs" variant="default" disabled={!mesh?.canRedo} onClick={redo}>{t("sculpt.redo")}</Button>
            </Group>
            <Button
              size="xs"
              variant="default"
              disabled={!mesh}
              onClick={() => {
                if (!mesh?.subdivide()) setTooBig(true);
                else setTooBig(false);
                setTick((n) => n + 1);
                redraw.current();
              }}
            >
              {t("sculpt.subdivide")}
            </Button>
            {mesh && <Note>{t("sculpt.triangles", { count: mesh.triangles.toLocaleString() })}</Note>}
            {tooBig && <Note>{t("sculpt.tooBig", { max: MAX_TRIANGLES.toLocaleString() })}</Note>}
            <Note>{t("sculpt.help")}</Note>
          </Stack>

          <div style={{ flex: 1, minWidth: 0, position: "relative", borderRadius: 8, overflow: "hidden", background: "var(--mantine-color-default-hover)" }}>
            <div ref={host} style={{ position: "absolute", inset: 0 }} />
            {loading && <Loader size="sm" style={{ position: "absolute", top: 12, left: 12 }} />}
            {error && <Text c="red" size="sm" p="sm" style={{ position: "absolute", top: 0, left: 0 }}>{error}</Text>}
          </div>
        </div>
        <Group gap="xs" mt="sm">
          <Note>{t("sculpt.saveNote")}</Note>
          <span style={{ flex: 1 }} />
          <Button variant="default" onClick={close}>{t("common.close")}</Button>
          <Button variant="default" disabled={!mesh?.changed || saving} loading={saving} onClick={() => void save(false)}>{t("menu.save")}</Button>
          <Button disabled={!mesh || saving} loading={saving} onClick={() => void (mesh?.changed ? save(true) : onClose())}>{t("sculpt.done")}</Button>
        </Group>
      </Modal>
      {confirm && (
        <ConfirmDialog
          name={name}
          onCancel={() => setConfirm(false)}
          onDiscard={onClose}
          onSave={() => { setConfirm(false); void save(true); }}
        />
      )}
    </>
  );
}
