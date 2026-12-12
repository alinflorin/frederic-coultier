import { useState } from "react";
import { ActionIcon, Button, FileButton, Group, NativeSelect, Stack, Text, TextInput } from "@mantine/core";
import type { Control } from "react-hook-form";
import { useTranslation } from "react-i18next";
import { findPrinter, findResin, importText, importUrl, removePrinter, removeResin, resetLibrary, useLibrary } from "../print/library";
import { resinMissing } from "../print/resin";
import type { ProjectSettings } from "../types";
import { Icon } from "./Icon";
import { Note, NumField, Section } from "./form";

const msg = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : String(e));

/** The project's printer and resin, side by side (a pick copies the library entry into the project), and the resin's numbers. */
export function PrinterResin({ control, printing, set }: { control: Control<ProjectSettings>; printing: ProjectSettings["printing"]; set: (path: string, value: unknown) => void }) {
  const { t } = useTranslation();
  const lib = useLibrary();
  const missing = resinMissing(printing.resin);
  const resinKnown = !printing.resin.name || lib.resins.some((r) => r.name === printing.resin.name);
  const d = printing.printerDef;
  const printers = lib.printers.some((p) => p.id === d.id) ? lib.printers : [d, ...lib.printers];
  const pickPrinter = (id: string) => {
    const def = printers.find((p) => p.id === id) ?? findPrinter(id);
    if (!def) return;
    set("printing.printer", def.id);
    set("printing.printerDef", def);
  };
  const pickResin = (name: string) => {
    const r = findResin(name);
    if (r) set("printing.resin", { ...r });
  };
  return (
    <>
      <Section first>{t("library.projectTitle")}</Section>
      <Group gap={12} align="flex-start" wrap="wrap" grow>
        <NativeSelect
          size="xs"
          label={t("settings.printer")}
          data={printers.map((p) => ({ value: p.id, label: p.name }))}
          value={d.id}
          onChange={(e) => pickPrinter(e.currentTarget.value)}
        />
        <NativeSelect
          size="xs"
          label={t("library.resin")}
          data={[{ value: "", label: t("library.noResin") }, ...(resinKnown ? [] : [{ value: printing.resin.name, label: printing.resin.name }]), ...lib.resins.map((r) => ({ value: r.name, label: r.name }))]}
          value={printing.resin.name}
          onChange={(e) => (e.currentTarget.value ? pickResin(e.currentTarget.value) : set("printing.resin", { ...printing.resin, name: "" }))}
        />
      </Group>
      <Text c="dimmed" fz={12} mt={6}>
        {d.toml ? `${d.bed.join(" × ")} mm · .${d.output ?? "?"}` : t("library.noProfile", { bed: d.bed.join(" × ") })}
        {!missing.length && !printing.resin.name ? ` · ${t("library.resinHint")}` : ""}
      </Text>
      {missing.length > 0 && (
        <Text c="dimmed" fz={12} mt={6}>
          {t("library.resinMissing", { what: missing.map((m) => t(m.endsWith(".name") ? "library.resin" : `library.${m.split(".").pop()}`)).join(", ") })}
        </Text>
      )}
      <Section>{t("library.resinNumbers")}</Section>
      <NumField control={control} name="printing.resin.layerHeight" label={t("library.layerHeight")} step={0.005} unit="mm" />
      <NumField control={control} name="printing.resin.exposure" label={t("library.exposure")} step={0.5} unit="s" />
      <NumField control={control} name="printing.resin.bottomExposure" label={t("library.bottomExposure")} step={1} unit="s" />
      <NumField control={control} name="printing.resin.bottomLayers" label={t("library.bottomLayers")} step={1} />
      <NumField control={control} name="printing.resin.liftDistance" label={t("library.liftDistance")} step={0.5} unit="mm" />
      <NumField control={control} name="printing.resin.liftSpeed" label={t("library.liftSpeed")} step={5} unit="mm/min" />
      <NumField control={control} name="printing.resin.retractSpeed" label={t("library.retractSpeed")} step={5} unit="mm/min" />

    </>
  );
}

/** The printers and resins on this device: remove one, import a settings file or an https link. */
export function LibrarySection() {
  const { t } = useTranslation();
  const lib = useLibrary();
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<{ text: string; bad?: boolean } | null>(null);
  const run = async (fn: () => Promise<string> | string) => {
    setBusy(true);
    setNote(null);
    try {
      setNote({ text: t("library.imported", { what: await fn() }) });
    } catch (e) {
      setNote({ text: msg(e), bad: true });
    } finally {
      setBusy(false);
    }
  };
  return (
    <>
      <Section>{t("library.deviceTitle")}</Section>
      <Text c="dimmed" fz={12} mb={6}>{t("library.deviceHint")}</Text>
      <Stack gap={2}>
        {lib.printers.map((p) => (
          <Group key={p.id} gap={6} wrap="nowrap">
            <Text flex={1} fz={13} truncate>{p.name} <Text span c="dimmed" inherit>{p.bed.join(" × ")} mm{p.toml ? ` · .${p.output ?? "?"}` : ""}</Text></Text>
            <ActionIcon variant="subtle" size="sm" aria-label={t("library.remove", { name: p.name })} onClick={() => removePrinter(p.id)}><Icon name="close" /></ActionIcon>
          </Group>
        ))}
        {lib.resins.map((r) => (
          <Group key={r.name} gap={6} wrap="nowrap">
            <Text flex={1} fz={13} truncate>{r.name} <Text span c="dimmed" inherit>{r.layerHeight} mm · {r.exposure} s</Text></Text>
            <ActionIcon variant="subtle" size="sm" aria-label={t("library.remove", { name: r.name })} onClick={() => removeResin(r.name)}><Icon name="close" /></ActionIcon>
          </Group>
        ))}
      </Stack>
      <Group gap={6} mt={10} wrap="nowrap">
        <TextInput size="xs" flex={1} spellCheck={false} placeholder={t("library.urlPlaceholder")} value={url} onChange={(e) => setUrl(e.currentTarget.value)} />
        <Button variant="default" size="xs" disabled={busy || !url.trim()} onClick={() => run(async () => importUrl(url.trim()))}>{t("library.fromUrl")}</Button>
      </Group>
      <Group gap={6} mt={6}>
        <FileButton accept=".toml,.json,.ini,text/plain,application/json" onChange={(f) => f && run(async () => importText(await f.text(), f.name))}>
          {(props) => <Button {...props} variant="default" size="xs" disabled={busy}>{t("library.fromFile")}</Button>}
        </FileButton>
        <Button variant="default" size="xs" disabled={busy} onClick={resetLibrary}>{t("library.reset")}</Button>
      </Group>
      {note && <Text fz={12} mt={6} c={note.bad ? "var(--bad)" : "dimmed"} role="status" style={{ overflowWrap: "anywhere" }}>{note.text}</Text>}
      <Note>{t("library.note")}</Note>
    </>
  );
}
