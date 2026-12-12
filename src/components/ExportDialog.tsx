import { useState } from "react";
import { Button, Group, List, SimpleGrid, Text, UnstyledButton } from "@mantine/core";
import { useTranslation } from "react-i18next";
import { EXPORT_FORMATS, type PrintLayout } from "../api";
import type { ExportFormat, FcProject } from "../types";
import { Dialog } from "./Dialog";
import { Check, Section } from "./form";
import { exportPick, type ExportPick, type ExportPresetId } from "../exportPick";
import { resinMissing } from "../print/resin";

export type { ExportPick } from "../exportPick";

export function ExportDialog({
  project,
  name,
  triangles,
  layout,
  onExport,
  onSlice,
  onPrinting,
  onClose,
}: {
  project: FcProject;
  name: string;
  triangles: number | null;
  /** The print layout, when there is one, for the "fits the plate" check. */
  layout: PrintLayout | null;
  onExport: (format: ExportFormat, pick: ExportPick) => void;
  /** Slices for the project's printer with the slicer engine; hollowing is the pick's, supports and sprue are the project's. */
  onSlice: (pick: ExportPick) => void;
  /** Opens Project settings on the Printing tab, where the printer and resin are chosen or imported. */
  onPrinting: () => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const canSupports = project.settings.printing.supports.enabled && project.supports.list.length > 0;
  const [preset, setPreset] = useState<ExportPresetId>("printer");
  const [format, setFormat] = useState<ExportFormat>("stl-bin");
  const [pick, setPick] = useState<ExportPick>(() => exportPick(project, "printer", canSupports));
  const choose = (id: ExportPresetId) => {
    setPreset(id);
    setFormat("stl-bin");
    setPick(exportPick(project, id, canSupports));
  };
  // what to check before sending to the printer
  const pr = project.settings.printing;
  const bed = pr.printerDef.bed.join(" × ");
  const checks: { ok: boolean | null; key: string; values?: Record<string, unknown> }[] = [
    { ok: layout ? layout.fits : null, key: "fits", values: { bed } },
    { ok: canSupports, key: "supports", values: { n: project.supports.list.length } },
    ...(pr.tilt !== 0 ? [{ ok: true, key: "tilt", values: { tilt: pr.tilt } }] : []),
    { ok: resinMissing(pr.resin).length === 0, key: "resin" },
    ...(project.settings.material.process === "casting" ? [{ ok: pick.sprue, key: "sprue" }] : []),
  ];
  const sliceable = !!pr.printerDef.toml;
  const f = EXPORT_FORMATS.find((x) => x.id === format)!;

  // Binary STL is exact (84 + 50 bytes per triangle); the others are rough guides.
  let size = "";
  if (triangles) {
    const bytes = format === "stl-bin" ? 84 + triangles * 50 : format === "stl-ascii" ? triangles * 250 : format === "obj" ? triangles * 45 : triangles * 25;
    size = `~${bytes > 1e6 ? `${(bytes / 1e6).toFixed(1)} MB` : `${Math.round(bytes / 1e3)} kB`}`;
  }

  const card = (on: boolean) => ({ className: "choice", "data-on": on }) as const;

  return (
    <Dialog
      title={t("export.title")}
      onClose={onClose}
      footer={
        <>
          <Text c="dimmed">
            {triangles ? `${name}.${f.ext} · ${triangles.toLocaleString()} ${t("preview.tris")} · ${size}` : t("export.noModel")}
          </Text>
          <Group gap="xs" wrap="nowrap" ml="auto" style={{ minWidth: 0 }}>
          <Button variant="default" onClick={onClose} style={{ flex: "none" }}>{t("common.cancel")}</Button>
          <Button
            variant="default"
            style={{ minWidth: 0 }}
            styles={{ label: { overflow: "hidden", textOverflow: "ellipsis" } }}
            title={sliceable ? undefined : t("export.sliceNoProfile", { printer: pr.printerDef.name })}
            disabled={!triangles || !sliceable}
            onClick={() => onSlice({ ...pick, supports: canSupports })}
          >
            {t("export.slice", { printer: pr.printerDef.name })}
          </Button>
          <Button style={{ flex: "none" }} disabled={!triangles} onClick={() => onExport(format, { ...pick, supports: canSupports && pick.supports })}>
            {t("export.action")}
          </Button>
          </Group>
        </>
      }
    >
      <Section first>{t("export.printer")}</Section>
      <Group gap={8} wrap="wrap">
        <Text fw={700} fz={13}>{pr.printerDef.name}</Text>
        <Text c="dimmed" fz={13} flex={1}>{bed} mm</Text>
      </Group>
      <Group gap={8} wrap="wrap">
        <Text fw={700} fz={13}>{pr.resin.name || t("library.noResin")}</Text>
        {pr.resin.name && <Text c="dimmed" fz={13}>{pr.resin.layerHeight} mm · {pr.resin.exposure} s</Text>}
      </Group>
      <Button variant="subtle" size="compact-xs" px={0} onClick={onPrinting}>{t("export.changePrinter")}</Button>
      <Section>{t("export.presetTitle")}</Section>
      <SimpleGrid cols={{ base: 1, sm: 2 }} spacing={8} role="radiogroup" aria-label={t("export.presetTitle")}>
        <UnstyledButton role="radio" aria-checked={preset === "printer"} {...card(preset === "printer")} onClick={() => choose("printer")}>
          <Text fw={700} inherit>{pr.printerDef.name}</Text>
          <Text c="dimmed" inherit>{t("export.preset.printer.about")}</Text>
        </UnstyledButton>
        <UnstyledButton role="radio" aria-checked={preset === "custom"} {...card(preset === "custom")} onClick={() => choose("custom")}>
          <Text fw={700} inherit>{t("export.preset.custom.name")}</Text>
          <Text c="dimmed" inherit>{t("export.preset.custom.about")}</Text>
        </UnstyledButton>
      </SimpleGrid>
      {preset === "printer" && (
      <>
      <List listStyleType="none" aria-label={t("export.preflight")} mt={10} mb={4} spacing={3} fz={13}>
        {checks.map((c) => (
          <List.Item key={c.key} c={c.ok === null ? "dimmed" : c.ok ? undefined : "var(--bad)"}>
            {c.ok === null ? "•" : c.ok ? <Text span inherit c="var(--ok)">✓</Text> : "!"} {t(`export.check.${c.key}.${c.ok === null ? "unknown" : c.ok ? "ok" : "warn"}`, { printer: pr.printerDef.name, ...c.values })}
          </List.Item>
        ))}
      </List>
      <List mt={6} fz={12.5} c="dimmed" pl={4}>
        {["layer", "orientation", "slicer"].map((h) => (
          <List.Item key={h}>{t(`export.hint.${h}`, { printer: pr.printerDef.name })}</List.Item>
        ))}
      </List>
      </>
      )}

      <Section>{t("export.format")}</Section>
      <SimpleGrid cols={{ base: 1, sm: 2 }} spacing={8} role="radiogroup" aria-label={t("export.format")}>
        {EXPORT_FORMATS.map((x) => (
          <UnstyledButton key={x.id} role="radio" aria-checked={format === x.id} {...card(format === x.id)} onClick={() => setFormat(x.id)}>
            <Text fw={700} inherit>{t(`export.fmt.${x.id}`)}</Text>
            <Text c="dimmed" inherit>{t(`export.fmtHint.${x.id}`)}</Text>
          </UnstyledButton>
        ))}
      </SimpleGrid>

      <Section>{t("export.options")}</Section>
      <Check
        disabled={!canSupports}
        checked={canSupports && pick.supports}
        onChange={(v) => setPick({ ...pick, supports: v })}
        label={
          <>
            {t("export.opt.supports")}
            {!canSupports && <Text span inherit c="dimmed"> {t("export.noSupports")}</Text>}
          </>
        }
      />
      <Check checked={pick.simplify} onChange={(v) => setPick({ ...pick, simplify: v })} label={<>{t("export.opt.simplify")} <Text span inherit c="dimmed">({project.settings.optimization.keepPercent}%)</Text></>} />
      <Check checked={pick.sprue} onChange={(v) => setPick({ ...pick, sprue: v })} label={t("export.opt.sprue")} />
      <Check checked={pick.hollow} onChange={(v) => setPick({ ...pick, hollow: v })} label={<>{t("export.opt.hollow")} <Text span inherit c="dimmed">({project.settings.printing.hollow.wall} mm)</Text></>} />
    </Dialog>
  );
}
