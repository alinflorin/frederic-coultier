import { useEffect, useRef, useState } from "react";
import { ActionIcon, Box, Button, Group, Menu, Stack, Text, TextInput, Tooltip } from "@mantine/core";
import { useTranslation } from "react-i18next";
import { Compartment, EditorState, StateEffect, StateField, type Extension } from "@codemirror/state";
import { javascript } from "@codemirror/lang-javascript";
import { python } from "@codemirror/lang-python";
import { Decoration, EditorView, keymap } from "@codemirror/view";
import { indentWithTab } from "@codemirror/commands";
import { basicSetup } from "codemirror";
import { openscadLanguage, tokenHighlighting } from "./openscad";
import { scultaLanguage } from "./sculta";
import { Icon } from "./Icon";
import { ParamsPanel } from "./ParamsPanel";
import { TestsPanel } from "./TestsPanel";
import { ENGINES, canUseAssets, isTestFile, partColor, engineOf, testNameOf, languageOf, mentionsAsset, nameProblem, withAssetLine, type SourceEngine } from "../files";
import { listAssets, type AssetInfo } from "../api";
import type { SourceFile } from "../types";

const setErrorLine = StateEffect.define<number | null>();

/** Marks the line the renderer complained about. */
const errorLineField = StateField.define({
  create: () => Decoration.none,
  update(deco, tr) {
    deco = deco.map(tr.changes);
    for (const e of tr.effects) {
      if (!e.is(setErrorLine)) continue;
      const n = e.value;
      deco =
        n && n >= 1 && n <= tr.state.doc.lines
          ? Decoration.set([Decoration.line({ class: "cm-errorLine" }).range(tr.state.doc.line(n).from)])
          : Decoration.none;
    }
    return deco;
  },
  provide: (f) => EditorView.decorations.from(f),
});

const setHit = StateEffect.define<{ from: number; to: number } | null>();

/** The statement a spot of the piece comes from (see the "find in source" tool). */
const hitField = StateField.define({
  create: () => Decoration.none,
  update(deco, tr) {
    deco = deco.map(tr.changes);
    for (const e of tr.effects) {
      if (!e.is(setHit)) continue;
      const r = e.value;
      const len = tr.state.doc.length;
      deco = r && r.to > r.from && r.to <= len ? Decoration.set([Decoration.mark({ class: "cm-sourceHit" }).range(r.from, r.to)]) : Decoration.none;
    }
    return deco;
  },
  provide: (f) => EditorView.decorations.from(f),
});

const theme = EditorView.theme({
  "&": { height: "100%", background: "transparent", color: "var(--text)", fontSize: "12.5px" },
  ".cm-scroller": { fontFamily: 'ui-monospace, "JetBrains Mono", Menlo, Consolas, monospace', lineHeight: "1.6" },
  ".cm-content": { caretColor: "var(--accent)" },
  ".cm-cursor": { borderLeftColor: "var(--accent)" },
  ".cm-gutters": { background: "transparent", color: "var(--muted)", border: "none", opacity: 0.7 },
  ".cm-lineNumbers .cm-gutterElement": { padding: "0 10px 0 14px" },
  ".cm-line": { padding: "0 14px 0 6px" },
  ".cm-activeLine": { background: "color-mix(in srgb, var(--accent) 7%, transparent)" },
  ".cm-activeLineGutter": { background: "transparent", color: "var(--text)" },
  "&.cm-focused": { outline: "none" },
  "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, ::selection": { background: "var(--accent-soft)" },
  ".cm-selectionMatch": { background: "var(--accent-soft)" },
  ".cm-errorLine": { background: "color-mix(in srgb, var(--bad) 22%, transparent)", boxShadow: "inset 3px 0 0 var(--bad)" },
  ".cm-sourceHit": { background: "color-mix(in srgb, var(--accent) 28%, transparent)", borderBottom: "2px solid var(--accent)" },
  ".cm-panels": { background: "var(--float-bg)", color: "var(--text)", borderColor: "var(--border)" },
  ".cm-tooltip": { background: "var(--float-bg)", border: "1px solid var(--border)", color: "var(--text)" },
});

const languageFor = (name: string): Extension => {
  const l = languageOf(name);
  return l === "scad" ? openscadLanguage : l === "js" ? javascript() : l === "py" ? [python(), tokenHighlighting] : l === "sculta" ? scultaLanguage : [];
};

export function SourcePane({
  files,
  active,
  errorLine,
  highlight,
  onSelect,
  onChange,
  onAdd,
  onAddTest,
  onRename,
  onRemove,
  assetRev,
  metalColor,
  partColors,
}: {
  files: SourceFile[];
  /** The name of the file being edited. */
  active: string;
  errorLine?: number | null;
  /** A range of the active file to mark and scroll to (editor offsets), or null for none. */
  highlight?: { from: number; to: number } | null;
  onSelect: (name: string) => void;
  onChange: (name: string, text: string) => void;
  onAdd: (engine: SourceEngine) => void;
  /** Makes the unit test file of `subject` (`ring.scad` -> `ring.test.scad`). */
  onAddTest: (subject: string) => void;
  onRename: (from: string, to: string) => void;
  onRemove: (name: string) => void;
  /** Changes whenever the imported meshes do, so the list is read again. */
  assetRev: number;
  /** Colour of the first part, and whether the parts are drawn in their own colours (else the tabs get no dot). */
  metalColor: string;
  partColors: boolean;
}) {
  const { t } = useTranslation();
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  const language = useRef(new Compartment());
  const activeRef = useRef(active);
  activeRef.current = active;
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;
  const [copied, setCopied] = useState(false);
  const [renaming, setRenaming] = useState<{ name: string; value: string } | null>(null);
  const [removing, setRemoving] = useState<string | null>(null);
  const [assets, setAssets] = useState<AssetInfo[]>([]);
  useEffect(() => {
    let live = true;
    listAssets().then((a) => live && setAssets(a)).catch(() => live && setAssets([]));
    return () => {
      live = false;
    };
  }, [assetRev]);
  const file = files.find((f) => f.name === active);
  const source = file?.text ?? "";

  useEffect(() => {
    const v = new EditorView({
      parent: host.current!,
      state: EditorState.create({
        doc: source,
        extensions: [
          basicSetup,
          keymap.of([indentWithTab]),
          language.current.of(languageFor(active)),
          EditorView.lineWrapping,
          errorLineField,
          hitField,
          theme,
          EditorView.updateListener.of((u) => {
            if (u.docChanged) onChangeRef.current(activeRef.current, u.state.doc.toString());
          }),
        ],
      }),
    });
    view.current = v;
    return () => {
      v.destroy();
      view.current = null;
    };
    // The editor owns its document after creation; `source` is synced in the effect below.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Another file was picked: its language and its text replace the document.
  useEffect(() => {
    view.current?.dispatch({ effects: language.current.reconfigure(languageFor(active)) });
  }, [active]);

  // Source changed from outside the editor (e.g. the AI edited it, or another file was picked): replace the document.
  useEffect(() => {
    const v = view.current;
    if (v && v.state.doc.toString() !== source) {
      v.dispatch({ changes: { from: 0, to: v.state.doc.length, insert: source } });
    }
  }, [source, active]);

  useEffect(() => {
    view.current?.dispatch({ effects: setErrorLine.of(errorLine ?? null) });
  }, [errorLine, source, active]);

  useEffect(() => {
    const v = view.current;
    if (!v) return;
    const r = highlight && highlight.to <= v.state.doc.length ? highlight : null;
    v.dispatch({
      effects: [setHit.of(r), ...(r ? [EditorView.scrollIntoView(r.from, { y: "center" })] : [])],
    });
    // the highlight is about the source as it was when the spot was clicked
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [highlight]);

  function copy() {
    navigator.clipboard?.writeText(source).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1200);
    });
  }

  const finishRename = () => {
    if (!renaming) return;
    const to = renaming.value.trim();
    if (to && to !== renaming.name && !nameProblem(files, to, renaming.name)) onRename(renaming.name, to);
    setRenaming(null);
  };
  const problem = renaming ? nameProblem(files, renaming.value, renaming.name) : null;
  const params = file && languageOf(file.name) !== "text" && !isTestFile(file.name);
  // Parameters and tests share one place, one at a time, like in Owl: tabs appear when both have something to show
  const [panelTab, setPanelTab] = useState<"params" | "tests">("params");
  const [paramCount, setParamCount] = useState(0);
  const [hasTests, setHasTests] = useState(false);
  const paramsOn = !!params && paramCount > 0;
  const both = paramsOn && hasTests;
  const shownTab = both ? panelTab : paramsOn ? "params" : "tests";

  return (
    <Stack className="pane" component="section" gap={0} aria-label={t("source.title")}>
      <Group component="header" className="pane-head" wrap="nowrap" gap={4} style={{ overflow: "hidden" }}>
        <Group
          className="tab-strip"
          wrap="nowrap"
          gap={4}
          style={{ flex: "1 1 0", minWidth: 0 }}
          onWheel={(ev) => {
            if (ev.deltaY) ev.currentTarget.scrollLeft += ev.deltaY;
          }}
        >
        <Box c="var(--accent)" style={{ display: "flex" }}><Icon name="code" size={15} /></Box>
        {files.map((f) => {
          const on = f.name === active;
          const e = engineOf(f.name);
          return renaming?.name === f.name ? (
            <TextInput
              key={f.name}
              size="xs"
              autoFocus
              value={renaming.value}
              error={problem ? t(`source.problem.${problem}`) : undefined}
              onChange={(ev) => setRenaming({ name: f.name, value: ev.currentTarget.value })}
              onBlur={finishRename}
              onKeyDown={(ev) => {
                if (ev.key === "Enter") finishRename();
                if (ev.key === "Escape") setRenaming(null);
              }}
              styles={{ input: { fontFamily: "monospace", fontSize: 12.5, height: 24, minHeight: 24 } }}
            />
          ) : (
            <Group
              key={f.name}
              gap={2}
              wrap="nowrap"
              px={7}
              py={2}
              bg={on ? "var(--surface-2)" : undefined}
              bd={on ? "1px solid var(--border)" : "1px solid transparent"}
              style={{ borderRadius: 7, flex: "none", cursor: "pointer" }}
              ref={on ? (el: HTMLDivElement | null) => el?.scrollIntoView({ block: "nearest", inline: "nearest" }) : undefined}
              onClick={() => onSelect(f.name)}
              onDoubleClick={() => setRenaming({ name: f.name, value: f.name })}
              title={e ? e.label : t("source.noEngine")}
            >
              {partColors && files.length > 1 && partColor(files, f.name, metalColor) && (
                <Box w={8} h={8} style={{ borderRadius: "50%", background: partColor(files, f.name, metalColor)!, flex: "none" }} />
              )}
              <Text fw={on ? 600 : 400} fz={12.5} ff="monospace" c={e ? undefined : "dimmed"}>{f.name}</Text>
              {files.length > 1 && on && (
                <Tooltip label={removing === f.name ? t("source.removeAsk") : t("source.remove")}>
                  <ActionIcon
                    variant="subtle"
                    color={removing === f.name ? "red" : "gray"}
                    size="xs"
                    aria-label={t("source.remove")}
                    onClick={(ev) => {
                      ev.stopPropagation();
                      if (removing === f.name) {
                        setRemoving(null);
                        onRemove(f.name);
                      } else setRemoving(f.name);
                    }}
                    onBlur={() => setRemoving(null)}
                  >
                    <Icon name="close" size={12} />
                  </ActionIcon>
                </Tooltip>
              )}
            </Group>
          );
        })}
        <Menu position="bottom-start" withinPortal>
          <Menu.Target>
            <Tooltip label={t("source.add")}>
              <ActionIcon variant="subtle" color="gray" size="sm" aria-label={t("source.add")} style={{ flex: "none" }}>
                <Icon name="plus" size={14} />
              </ActionIcon>
            </Tooltip>
          </Menu.Target>
          <Menu.Dropdown>
            {ENGINES.map((e) => (
              <Menu.Item key={e.id} onClick={() => onAdd(e)}>
                {e.label} <Text span c="dimmed" ff="monospace" fz={11}>{e.ext}</Text>
              </Menu.Item>
            ))}
            <Menu.Divider />
            {ENGINES.filter((e) => !e.ext.endsWith(".py")).map((e) => {
              // a test of the open file when it is of this engine, else of a part to come (`part.test…`)
              const subject = file && !isTestFile(file.name) && engineOf(file.name)?.id === e.id ? file.name : `part${e.ext}`;
              const name = testNameOf(subject);
              return (
                <Menu.Item key={`test-${e.id}`} disabled={!name || files.some((f) => f.name === name)} onClick={() => onAddTest(subject)}>
                  {t("source.addTestFor", { engine: e.label })} <Text span c="dimmed" ff="monospace" fz={11}>{name}</Text>
                </Menu.Item>
              );
            })}
          </Menu.Dropdown>
        </Menu>
        </Group>
        {assets.length > 0 && (
          <Menu position="bottom-end" withinPortal closeOnItemClick={false}>
            <Menu.Target>
              <Tooltip label={t("source.assets")}>
                <ActionIcon variant="subtle" color="gray" size="sm" aria-label={t("source.assets")} style={{ flex: "none" }}>
                  <Icon name="cube" size={14} />
                </ActionIcon>
              </Tooltip>
            </Menu.Target>
            <Menu.Dropdown>
              {!(file && canUseAssets(file.name)) && <Menu.Label>{t("source.assetsUnsupported")}</Menu.Label>}
              {file && canUseAssets(file.name) && assets.map((a) => {
                const used = !!file && mentionsAsset(file.text, a.name);
                return (
                  <Menu.Item
                    key={a.name}
                    disabled={!file || !canUseAssets(file.name)}
                    onClick={() => file && onChange(file.name, withAssetLine(file.text, file.name, a.name, !used))}
                    leftSection={<input type="checkbox" readOnly checked={used} style={{ pointerEvents: "none" }} />}
                  >
                    {t("source.useMesh", { name: a.name, file: file.name })}
                  </Menu.Item>
                );
              })}
            </Menu.Dropdown>
          </Menu>
        )}
        <Tooltip label={t("source.copy")}>
          <ActionIcon variant="subtle" color="gray" ml="auto" onClick={copy} aria-label={t("source.copy")} style={{ flex: "none" }}>
            <Icon name={copied ? "check" : "copy"} size={15} />
          </ActionIcon>
        </Tooltip>
      </Group>
      {both && (
        <Group gap={4} px={10} py={4} wrap="nowrap" style={{ flex: "none", borderBottom: "1px solid var(--hairline)" }} role="tablist">
          {(["params", "tests"] as const).map((id) => (
            <Button key={id} variant={shownTab === id ? "light" : "subtle"} color="gray" size="compact-xs" role="tab" aria-selected={shownTab === id} onClick={() => setPanelTab(id)}>
              {id === "params" ? t("params.title") : t("tests.title")}
            </Button>
          ))}
        </Group>
      )}
      <Box style={{ display: shownTab === "params" ? "flex" : "none", flexDirection: "column", flex: "0 1 auto", minHeight: 0 }}>
        {params && <ParamsPanel source={source} py={file ? ["py", "sculta"].includes(languageOf(file.name)) : false} onChange={(text) => onChange(active, text)} onCount={setParamCount} />}
      </Box>
      <Box style={{ display: shownTab === "tests" ? "flex" : "none", flexDirection: "column", flex: "0 1 auto", minHeight: 0 }}>
        <TestsPanel files={files} onOpen={onSelect} onPresent={setHasTests} />
      </Box>
      <Box ref={host} style={{ flex: 1, minHeight: 160, overflow: "hidden" }} />
    </Stack>
  );
}
