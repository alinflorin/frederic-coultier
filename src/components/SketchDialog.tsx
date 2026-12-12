import { useEffect, useRef, useState } from "react";
import { ActionIcon, Box, Button, ColorInput, Group, Modal, Slider, Tooltip } from "@mantine/core";
import { useTranslation } from "react-i18next";
import { Icon } from "./Icon";
import {
  addStroke,
  clear,
  emptyHistory,
  paint,
  paperSize,
  PENCIL_BLUE,
  redo,
  SWATCHES,
  undo,
  type Point,
  type SketchStroke,
  type SketchTool,
} from "../sketch";

const TOOLS: { tool: SketchTool; icon: string }[] = [
  { tool: "pen", icon: "pen" },
  { tool: "line", icon: "line" },
  { tool: "rect", icon: "rect" },
  { tool: "ellipse", icon: "ellipse" },
  { tool: "eraser", icon: "eraser" },
];

/** Full-screen sketch pad: blue pencil on white paper. Gives back the finished sketch as a PNG file. */
export function SketchDialog({ onClose, onDone }: { onClose: () => void; onDone: (png: File) => void }) {
  const { t } = useTranslation();
  return (
    <Modal opened onClose={onClose} fullScreen title={t("sketch.title")} closeButtonProps={{ "aria-label": t("common.close") }} styles={{ body: { display: "flex", flexDirection: "column", height: "calc(100dvh - 60px)", padding: 0 } }}>
      <SketchPad onDone={onDone} />
    </Modal>
  );
}

function SketchPad({ onDone }: { onDone: (png: File) => void }) {
  const { t } = useTranslation();
  const canvas = useRef<HTMLCanvasElement>(null);
  const [size] = useState(() => paperSize(window.innerWidth, window.innerHeight));
  const [history, setHistory] = useState(emptyHistory);
  const [tool, setTool] = useState<SketchTool>("pen");
  const [width, setWidth] = useState(4);
  const [color, setColor] = useState(PENCIL_BLUE);
  const [grid, setGrid] = useState(false);
  const live = useRef<SketchStroke | null>(null);
  const frame = useRef(0);
  // the pointer that is drawing (a second finger or a resting palm is ignored) and whether a pen was ever used
  const activePointer = useRef<number | null>(null);
  const penSeen = useRef(false);

  const repaint = () => {
    const g = canvas.current?.getContext("2d");
    if (g) paint(g, size.w, size.h, live.current ? [...history.done, live.current] : history.done, grid);
  };
  // keep the latest repaint reachable from the animation frame
  const latest = useRef(repaint);
  useEffect(() => {
    latest.current = repaint;
    repaint();
  });
  useEffect(() => () => cancelAnimationFrame(frame.current), []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey)) return;
      const k = e.key.toLowerCase();
      if (k === "z" && !e.shiftKey) setHistory(undo);
      else if ((k === "z" && e.shiftKey) || k === "y") setHistory(redo);
      else return;
      e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const pos = (e: { clientX: number; clientY: number }): Point => {
    const r = canvas.current!.getBoundingClientRect();
    return [((e.clientX - r.left) / r.width) * size.w, ((e.clientY - r.top) / r.height) * size.h];
  };
  const schedule = () => {
    cancelAnimationFrame(frame.current);
    frame.current = requestAnimationFrame(() => latest.current());
  };
  const done = () => {
    canvas.current?.toBlob((blob) => {
      if (blob) onDone(new File([blob], "sketch.png", { type: "image/png" }));
    }, "image/png");
  };
  const pick = (c: string) => {
    setColor(c);
    if (tool === "eraser") setTool("pen");
  };

  const tip = Math.min(width, 28);
  const none = history.done.length === 0;
  return (
    <>
      <Group gap="xs" px="sm" py={6} wrap="wrap" role="toolbar" aria-label={t("sketch.title")} style={{ borderBottom: "1px solid var(--border)" }}>
        <Group gap={2} role="radiogroup" aria-label={t("sketch.tool")} wrap="nowrap">
          {TOOLS.map(({ tool: id, icon }) => (
            <Tooltip key={id} label={t(`sketch.tools.${id}`)}>
              <ActionIcon type="button" variant={tool === id ? "light" : "subtle"} color={tool === id ? undefined : "gray"} role="radio" aria-checked={tool === id} aria-label={t(`sketch.tools.${id}`)} onClick={() => setTool(id)}>
                <Icon name={icon} size={16} />
              </ActionIcon>
            </Tooltip>
          ))}
        </Group>
        <Group gap={4} role="radiogroup" aria-label={t("sketch.color")} wrap="nowrap">
          {SWATCHES.map((c) => (
            <button
              key={c}
              type="button"
              role="radio"
              aria-checked={c === color}
              aria-label={c}
              onClick={() => pick(c)}
              style={{ background: c, width: 22, height: 22, borderRadius: "50%", border: "1px solid var(--border)", padding: 0, cursor: "pointer", outline: c === color ? "2px solid var(--accent)" : "none", outlineOffset: 1 }}
            />
          ))}
          <ColorInput size="xs" w={104} value={color} onChange={pick} format="hex" withEyeDropper={false} aria-label={t("sketch.customColor")} />
        </Group>
        <Group gap={8} wrap="nowrap">
          <Box aria-hidden title={t("sketch.width", { px: width })} style={{ display: "flex", width: 28, height: 28, alignItems: "center", justifyContent: "center" }}>
            <span style={{ width: tip, height: tip, borderRadius: "50%", background: tool === "eraser" ? "transparent" : color, border: tool === "eraser" ? "1px solid currentColor" : undefined }} />
          </Box>
          <Slider w={110} min={1} max={40} step={1} value={width} onChange={setWidth} label={null} aria-label={t("sketch.width", { px: width })} />
        </Group>
        <Group gap={2} wrap="nowrap">
          <Tooltip label={`${t("sketch.undo")} (Ctrl+Z)`}>
            <ActionIcon type="button" variant="subtle" color="gray" aria-label={t("sketch.undo")} disabled={none} onClick={() => setHistory(undo)}><Icon name="undo" size={16} /></ActionIcon>
          </Tooltip>
          <Tooltip label={`${t("sketch.redo")} (Ctrl+Shift+Z)`}>
            <ActionIcon type="button" variant="subtle" color="gray" aria-label={t("sketch.redo")} disabled={history.undone.length === 0} onClick={() => setHistory(redo)}><Icon name="redo" size={16} /></ActionIcon>
          </Tooltip>
          <Tooltip label={t("sketch.clear")}>
            <ActionIcon type="button" variant="subtle" color="gray" aria-label={t("sketch.clear")} disabled={none} onClick={() => setHistory(clear)}><Icon name="trash" size={16} /></ActionIcon>
          </Tooltip>
          <Tooltip label={t("sketch.grid")}>
            <ActionIcon type="button" variant={grid ? "light" : "subtle"} color={grid ? undefined : "gray"} aria-label={t("sketch.grid")} aria-pressed={grid} onClick={() => setGrid((g) => !g)}><Icon name="grid" size={16} /></ActionIcon>
          </Tooltip>
        </Group>
        <Box flex={1} />
        <Button type="button" size="compact-md" onClick={done} disabled={none} leftSection={<Icon name="check" size={14} />}>
          {t("sketch.attach")}
        </Button>
      </Group>
      <Box style={{ display: "flex", flex: 1, minHeight: 0, alignItems: "center", justifyContent: "center", padding: 12, background: "var(--surface-2, var(--surface-3))" }}>
        <canvas
          ref={canvas}
          width={size.w}
          height={size.h}
          aria-label={t("sketch.paper")}
          style={{ maxHeight: "100%", maxWidth: "100%", cursor: "crosshair", touchAction: "none", userSelect: "none", borderRadius: 3, background: "#fff", boxShadow: "0 4px 20px rgba(0,0,0,.25)", aspectRatio: `${size.w} / ${size.h}` }}
          onPointerDown={(e) => {
            if (e.pointerType === "pen") penSeen.current = true;
            // one pointer at a time; once a pen is in use, touches are palms
            if (e.button !== 0 || activePointer.current !== null) return;
            if (e.pointerType === "touch" && penSeen.current) return;
            activePointer.current = e.pointerId;
            e.currentTarget.setPointerCapture(e.pointerId);
            live.current = { tool, width, color, points: [pos(e)] };
            schedule();
          }}
          onPointerMove={(e) => {
            const s = live.current;
            if (!s || e.pointerId !== activePointer.current) return;
            const events = e.nativeEvent.getCoalescedEvents?.() ?? [];
            for (const c of events.length ? events : [e.nativeEvent]) s.points.push(pos(c));
            schedule();
          }}
          onContextMenu={(e) => e.preventDefault()}
          onPointerUp={(e) => {
            if (e.pointerId !== activePointer.current) return;
            activePointer.current = null;
            const s = live.current;
            live.current = null;
            if (s) setHistory((h) => addStroke(h, s));
          }}
          onPointerCancel={(e) => {
            if (e.pointerId !== activePointer.current) return;
            activePointer.current = null;
            live.current = null;
            schedule();
          }}
        />
      </Box>
    </>
  );
}
