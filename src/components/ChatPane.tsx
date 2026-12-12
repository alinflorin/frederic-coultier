import { useEffect, useMemo, useRef, useState, type Dispatch, type ReactNode, type SetStateAction } from "react";
import { SketchDialog } from "./SketchDialog";
import { ActionIcon, Box, Button, Checkbox, CloseButton, Collapse, Group, Image, Indicator, Loader, Menu, Modal, NativeSelect, Popover, Progress, Stack, Text, Textarea, Title, Tooltip, UnstyledButton, type BoxProps } from "@mantine/core";
import { useTranslation } from "react-i18next";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import type { EngineInfo, ModelInfo } from "../chat/engines";
import type { Live } from "../chat/useAgentChat";
import { cutText, isCodeTool, summarizeCode, toolTitle } from "../chat/toolSummary";
import { highlightJs } from "../chat/highlight";
import { rawLogFileName, rawLogJson } from "../chat/rawLog";
import { saveRawLog } from "../api";
import type { Attached, ChatLog, Limit, ChatMessage, Step, ToolCall } from "../types";
import { Icon } from "./Icon";
import { setChimeOn, useChime } from "../chime";
import { AUTO_COMPACT_AT, STEP_LIMIT_NOTE } from "../chat/useAgentChat";

/** The agent's words, with their Markdown shown; links open outside the app. */
function Say({ text }: { text: string }) {
  return (
    <Box className="md" fz="inherit" style={{ overflowWrap: "anywhere", maxWidth: "100%" }}>
      <Markdown remarkPlugins={[remarkGfm]} components={{ a: ({ node: _, ...p }) => <a {...p} target="_blank" rel="noreferrer" /> }}>
        {text}
      </Markdown>
    </Box>
  );
}

/** The colours that tell the kinds of block apart: thinking, tool calls, the answer itself. */
const TONES = { thought: "#8b5cf6", tool: "#e0902b", say: "var(--accent)" } as const;
const tint = (c: string, pct: number) => `color-mix(in srgb, ${c} ${pct}%, var(--surface))`;

/** A block of the answer: a rounded card with a coloured edge and icon. */
function Block({ tone, icon, head, children, ...rest }: { tone: string; icon?: string; head?: ReactNode; children: ReactNode } & BoxProps) {
  return (
    <Box
      mb={8}
      bg={tint(tone, 7)}
      bd={`1px solid ${tint(tone, 28)}`}
      {...rest}
      style={{ minWidth: 0, overflow: "hidden", borderRadius: 12, borderLeft: `3px solid ${tone}`, ...rest.style }}
    >
      {head && (
        <Group gap={7} wrap="nowrap" px={10} pt={7} pb={0} fz={11.5} fw={600} c={tone} style={{ letterSpacing: 0.2, textTransform: "uppercase" }}>
          {icon && <Icon name={icon} size={13} />}
          {head}
        </Group>
      )}
      {children}
    </Box>
  );
}

/** A heading that folds its content up until clicked. */
function Fold({ head, open, tone, icon, children, ...rest }: { head: ReactNode; open?: boolean; tone: string; icon: string; children: ReactNode | ((shown: boolean) => ReactNode) } & BoxProps) {
  const [shown, setShown] = useState(!!open);
  useEffect(() => setShown(!!open), [open]);
  return (
    <Block tone={tone} {...rest}>
      <UnstyledButton onClick={() => setShown((v) => !v)} aria-expanded={shown} c={tone} style={{ display: "flex", gap: 7, alignItems: "center", minWidth: 0, width: "100%", textAlign: "left", padding: "7px 10px" }}>
        <Icon name={icon} size={14} />
        {head}
        <Box ml="auto" c="dimmed" style={{ flex: "none", display: "flex", transform: shown ? "rotate(180deg)" : undefined, transition: "transform .15s" }}><Icon name="chevron" size={13} /></Box>
      </UnstyledButton>
      <Collapse expanded={shown}>{typeof children === "function" ? children(shown) : children}</Collapse>
    </Block>
  );
}

/** The text of a thought, kept scrolled to its end as it grows and when it is opened. */
function ThoughtBody({ text, shown }: { text: string; shown: boolean }) {
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = box.current;
    if (el && shown) el.scrollTop = el.scrollHeight;
  }, [text, shown]);
  return (
    <Box ref={box} px={12} pb={10} pt={2} fs="italic" c="var(--text-dim, inherit)" style={{ maxHeight: 240, overflow: "auto" }}>
      <Say text={text} />
    </Box>
  );
}

/** What the agent thought, folded up until clicked (open while it is still thinking). */
function Thought({ text, open }: { text: string; open?: boolean }) {
  const { t } = useTranslation();
  const body = text.trim();
  if (!body) return null;
  return (
    <Fold tone={TONES.thought} icon="bulb" fz={12} open={open} head={<Text span inherit fw={600} style={{ letterSpacing: 0.2, textTransform: "uppercase", fontSize: 11.5 }}>{t("chat.thoughts")}</Text>}>
      {(shown) => <ThoughtBody text={body} shown={shown} />}
    </Fold>
  );
}

/** Code of a tool call, coloured when it is JavaScript. */
function Code({ code, js, style }: { code: string; js: boolean; style: React.CSSProperties }) {
  const spans = useMemo(() => (js ? highlightJs(code) : null), [code, js]);
  return (
    <Box component="pre" style={style}>
      {spans ? spans.map((s, i) => (s.cls ? <span key={i} className={s.cls}>{s.text}</span> : s.text)) : code}
    </Box>
  );
}

/** One tool call: a line saying what it did and how it went, folded up until clicked; inside, the code, what it printed (cut when long) and its pictures. */
function ToolCard({ c, onPicture }: { c: ToolCall; onPicture: (src: string) => void }) {
  const { t } = useTranslation();
  const [all, setAll] = useState(false);
  const isCode = isCodeTool(c.name);
  const out = { margin: 0, padding: "6px 8px", fontSize: 11.5, whiteSpace: "pre-wrap", overflowWrap: "anywhere", maxHeight: 260, overflow: "auto", borderTop: "1px solid color-mix(in srgb, var(--text) 12%, transparent)" } as const;
  const steps = isCode && c.input ? summarizeCode(c.input).reduce((k, s) => k + s.count, 0) : 0;
  const texts = c.output.filter((p) => p.type === "text").map((p) => p.text).join("\n");
  const shown = all ? { text: texts, cut: false } : cutText(texts);
  const pictures = c.output.filter((p) => p.type === "image");
  return (
    <Fold
      tone={c.error ? "var(--bad)" : TONES.tool}
      icon={!c.done ? "play" : c.error ? "warn" : "check"}
      mb={0}
      head={
        <>
          <Text span inherit ff="monospace" fw={600} style={{ flex: "none" }}>{isCode ? t("chat.toolCode") : c.name}</Text>
          {c.input && <Text span inherit ff="monospace" c="dimmed" truncate="end" style={{ minWidth: 0 }}>{isCode ? toolTitle(c.input) : c.input.split("\n")[0]}</Text>}
          {steps > 1 && <Text span inherit c="dimmed" style={{ flex: "none" }}>{t("chat.toolSteps", { count: steps })}</Text>}
          <Text span inherit c="dimmed" style={{ flex: "none" }}>{!c.done ? t("chat.toolRunning") : c.error ? t("chat.toolFailed") : ""}</Text>
        </>
      }
    >
      {c.input && <Code code={c.input} js={isCode} style={out} />}
      {texts && (
        <Box>
          <Box component="pre" style={{ ...out, color: c.error ? "var(--bad)" : undefined }}>{shown.text}{shown.cut ? "\n…" : ""}</Box>
          {(shown.cut || (all && texts.length > 1500)) && (
            <Button size="compact-xs" variant="subtle" onClick={() => setAll((v) => !v)}>{all ? t("chat.toolLess") : t("chat.toolAll", { count: texts.length })}</Button>
          )}
        </Box>
      )}
      {pictures.length > 0 && (
        <Group gap={6} p={6} wrap="wrap" bd="0 solid var(--border)" style={{ borderTopWidth: 1 }}>
          {pictures.map((p, j) => {
            const src = `data:${p.mime};base64,${p.data}`;
            return (
              <UnstyledButton key={j} onClick={() => onPicture(src)} aria-label={t("chat.picture")} title={t("chat.picture")}>
                <Image alt={t("chat.picture")} src={src} h={96} w="auto" fit="contain" style={{ borderRadius: 6 }} />
              </UnstyledButton>
            );
          })}
        </Group>
      )}
    </Fold>
  );
}

/** The tool calls of one answer. Long runs show the latest few and fold the earlier ones away. */
const RECENT = 4;
function Tools({ tools }: { tools: ToolCall[] }) {
  const { t } = useTranslation();
  const [older, setOlder] = useState(false);
  const [zoom, setZoom] = useState<string | null>(null);
  const hidden = !older && tools.length > RECENT + 1 ? tools.length - RECENT : 0;
  const list = hidden ? tools.slice(hidden) : tools;
  return (
    <Stack gap={4} mb={8} fz={12} style={{ minWidth: 0, whiteSpace: "normal" }}>
      {hidden > 0 && (
        <Button size="compact-xs" variant="subtle" color="gray" onClick={() => setOlder(true)}>{t("chat.toolEarlier", { count: hidden })}</Button>
      )}
      {list.map((c, i) => <ToolCard key={c.id || i} c={c} onPicture={setZoom} />)}
      <Modal opened={zoom !== null} onClose={() => setZoom(null)} size="auto" centered withCloseButton={false} padding={4}>
        {zoom && <Image alt={t("chat.picture")} src={zoom} mah="80vh" maw="80vw" fit="contain" />}
      </Modal>
    </Stack>
  );
}

/** What the agent did while answering, in order: each stretch of thinking, then the tools it called. */
function Steps({ steps, thinking }: { steps: Step[]; thinking?: boolean }) {
  // runs of tool calls share one list
  const groups: ({ thought: string } | { say: string } | { tools: ToolCall[] })[] = [];
  for (const s of steps) {
    const last = groups[groups.length - 1];
    if (s.type === "thought") groups.push({ thought: s.text });
    else if (s.type === "text") groups.push({ say: s.text });
    else if (last && "tools" in last) last.tools.push(s.call);
    else groups.push({ tools: [s.call] });
  }
  return (
    <>
      {groups.map((g, i) =>
        "thought" in g ? (
          <Thought key={i} text={g.thought} open={thinking && i === groups.length - 1} />
        ) : "say" in g ? (
          <Block key={i} tone={TONES.say} icon="sparkle"><Box px={12} py={9}><Say text={g.say} /></Box></Block>
        ) : (
          <Tools key={i} tools={g.tools} />
        ),
      )}
    </>
  );
}

/** The agent's mark next to its messages. */
function Avatar({ busy }: { busy?: boolean }) {
  return (
    <Box c="var(--accent)" mt={1} style={{ display: "flex", flex: "none", width: 26, height: 26, alignItems: "center", justifyContent: "center", borderRadius: 9, background: "var(--accent-soft)", opacity: busy ? 0.8 : 1 }}>
      <Icon name="sparkle" size={14} />
    </Box>
  );
}

const MAX_FILE = 15_000_000;

const readFile = (f: File) =>
  new Promise<Attached>((resolve, reject) => {
    const r = new FileReader();
    r.onerror = () => reject(r.error);
    r.onload = () => {
      const url = String(r.result);
      resolve({ name: f.name || "image", mime: f.type, data: url.slice(url.indexOf(",") + 1) });
    };
    r.readAsDataURL(f);
  });

/** What was attached to a message: pictures as thumbnails, other files as names. */
function Files({ files, onRemove }: { files: Attached[]; onRemove?: (i: number) => void }) {
  const { t } = useTranslation();
  return (
    <Group gap={6}>
      {files.map((f, i) => (
        <Group key={i} gap={5} wrap="nowrap" px={6} py={2} fz={12} maw={160} bd="1px solid var(--border)" title={f.name} style={{ borderRadius: 6, display: "inline-flex" }}>
          {f.data && f.mime.startsWith("image/") ? (
            <Image alt={f.name} src={`data:${f.mime};base64,${f.data}`} w={28} h={28} radius={3} fit="cover" />
          ) : (
            <Icon name="code" size={13} />
          )}
          <Text span inherit truncate="end">{f.name}</Text>
          {onRemove && (
            <CloseButton size="xs" aria-label={t("chat.remove")} title={t("chat.remove")} onClick={() => onRemove(i)} />
          )}
        </Group>
      ))}
    </Group>
  );
}

/** A small bar with a number: how much of something is used up. */
function Meter({ label, percent, title }: { label: string; percent: number; title: string }) {
  const p = Math.max(0, Math.min(100, percent));
  return (
    <Group gap={5} wrap="nowrap" title={title}>
      <span>{label}</span>
      <Progress w={56} size={5} value={p} color={p >= 95 ? "var(--bad)" : p >= 80 ? "#d9a400" : "var(--accent)"} />
      <span>{Math.round(percent)}%</span>
    </Group>
  );
}

export function ChatPane({
  conversations,
  activeId,
  messages,
  live,
  working,
  error,
  agent,
  engines,
  engineId,
  onEngine,
  context,
  limits,
  unavailable,
  canCompact,
  autoCompact,
  onAutoCompact,
  models,
  model,
  modelDefault,
  effortDefault,
  efforts,
  effort,
  onModel,
  onEffort,
  pdf,
  files,
  setFiles,
  onSend,
  onStop,
  onCompact,
  onSelect,
  onNew,
  onDelete,
}: {
  conversations: ChatLog[];
  activeId: string;
  messages: ChatMessage[];
  live: Live | null;
  working: "answer" | "compact" | null;
  error: string | null;
  /** Who answers, e.g. "Claude". */
  agent: string | null;
  /** Every agent the app knows, usable or not. */
  engines: EngineInfo[];
  engineId: string;
  /** Switches the agent for the whole app, not just this project. */
  onEngine: (id: string) => void;
  /** How full the conversation is, if the agent said. */
  context?: ChatLog["context"];
  /** The account's plan limits, if the agent said. */
  limits: Limit[];
  /** Why nobody can answer, if so. */
  unavailable: string | null;
  canCompact: boolean;
  /** Whether this conversation compacts itself when its memory fills up. */
  autoCompact: boolean;
  onAutoCompact: (on: boolean) => void;
  models: ModelInfo[];
  /** The picked model, "" for the agent's own choice. */
  model: string;
  /** Name of the model Preferences picked, "" if it leaves the choice to the agent. */
  modelDefault: string;
  /** Likewise for the thinking level that applies to the model on show. */
  effortDefault: string;
  efforts: string[];
  effort: string;
  onModel: (id: string) => void;
  onEffort: (level: string) => void;
  /** Whether the agent can read PDF files. */
  pdf: boolean;
  /** What is attached to the message being written (kept by the app, so the preview can add to it). */
  files: Attached[];
  setFiles: Dispatch<SetStateAction<Attached[]>>;
  onSend: (text: string, files?: Attached[]) => void;
  onStop: () => void;
  onCompact: () => void;
  onSelect: (id: string) => void;
  onNew: () => void;
  onDelete: () => void;
}) {
  const { t } = useTranslation();
  const [draft, setDraft] = useState("");
  const [sure, setSure] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const [over, setOver] = useState(false);
  const picker = useRef<HTMLInputElement>(null);
  const endRef = useRef<HTMLDivElement>(null);
  const chime = useChime();
  const busy = working !== null;
  const activeLog = conversations.find((c) => c.id === activeId);
  const state = unavailable ? "unavailable" : working === "compact" ? "compacting" : working ? "working" : error ? "error" : "idle";
  useEffect(() => {
    endRef.current?.scrollIntoView({ block: "end" });
  }, [messages, live, error]);
  useEffect(() => {
    if (!sure) return;
    const timer = setTimeout(() => setSure(false), 4000);
    return () => clearTimeout(timer);
  }, [sure]);

  function submit() {
    const text = draft.trim();
    if ((!text && files.length === 0) || busy || unavailable) return;
    onSend(text || files.map((f) => f.name).join(", "), files);
    setDraft("");
    setFiles([]);
    setProblem(null);
  }

  const [sketching, setSketching] = useState(false);

  async function attach(list: File[]) {
    const ok: File[] = [];
    let bad: string | null = null;
    for (const f of list) {
      if (f.size > MAX_FILE) bad = t("chat.tooBig", { name: f.name });
      else if (f.type === "application/pdf" && !pdf) bad = t("chat.noPdf", { agent: agent ?? "" });
      else ok.push(f);
    }
    setProblem(bad);
    try {
      const read = await Promise.all(ok.map(readFile));
      setFiles((cur) => [...cur, ...read]);
    } catch {
      setProblem(t("chat.attach"));
    }
  }

  const usedContext = context && context.engine === engineId && context.window > 0 ? context : null;
  // a window that has started over since the agent last said is no use
  const shownLimits = limits.filter((l) => !l.resetsAt || l.resetsAt * 1000 > Date.now());

  const suggestions = [t("chat.s1"), t("chat.s2"), t("chat.s3")];
  const stateColor = state === "error" || state === "unavailable" ? "var(--bad)" : state === "idle" ? "var(--ok)" : "var(--accent)";
  const active = conversations.find((c) => c.id === activeId);
  const select = (value: string, onChange: (v: string) => void, data: { value: string; label: string; disabled?: boolean }[], label: string) => (
    <NativeSelect size="xs" label={label} value={value} disabled={busy} data={data} onChange={(e) => onChange(e.currentTarget.value)} styles={{ label: { fontSize: 11, color: "var(--muted)", marginBottom: 3 } }} />
  );
  const canSend = (draft.trim() || files.length > 0) && !unavailable;

  return (
    <Stack className="pane" component="section" gap={0} aria-label={t("chat.title")}>
      <Group className="pane-head" gap={6} wrap="nowrap">
        <Box c="var(--accent)" p={5} style={{ display: "flex", borderRadius: 8, background: "var(--accent-soft)", flex: "none" }}>
          <Icon name="sparkle" size={14} />
        </Box>
        <Menu position="bottom-start" offset={6} width={280} disabled={busy}>
          <Menu.Target>
            <UnstyledButton px={6} py={4} fw={600} fz={13} style={{ minWidth: 0, display: "flex", alignItems: "center", gap: 6, borderRadius: 8 }} aria-label={t("chat.conversation")}>
              <Text inherit truncate="end">{active?.title || t("chat.untitled")}</Text>
              <Box c="dimmed" style={{ display: "flex", flex: "none" }}><Icon name="chevron" size={13} /></Box>
            </UnstyledButton>
          </Menu.Target>
          <Menu.Dropdown>
            {conversations.map((c) => (
              <Menu.Item key={c.id} onClick={() => onSelect(c.id)} c={c.id === activeId ? "var(--accent)" : undefined} bg={c.id === activeId ? "var(--accent-soft)" : undefined}>
                <Text inherit truncate="end">{c.title || t("chat.untitled")}</Text>
              </Menu.Item>
            ))}
          </Menu.Dropdown>
        </Menu>
        <Group gap={5} wrap="nowrap" fz={11.5} c="dimmed" role="status" title={error ?? unavailable ?? undefined} style={{ whiteSpace: "nowrap", flex: "none" }}>
          <Indicator inline size={7} color={stateColor} processing={state === "working" || state === "compacting"} offset={0} position="middle-center" withBorder={false}>
            <span style={{ display: "block", width: 7, height: 7 }} />
          </Indicator>
          <span className="hide-narrow">{t(`chat.state.${state}`)}</span>
        </Group>
        <Box flex={1} />
        <Tooltip label={t("chat.new")}>
          <ActionIcon variant="subtle" color="gray" disabled={busy || messages.length === 0} onClick={onNew} aria-label={t("chat.new")}>
            <Icon name="plus" size={16} />
          </ActionIcon>
        </Tooltip>
        <Popover position="bottom-end" offset={6} width={300} trapFocus={false}>
          <Popover.Target>
            <ActionIcon variant="subtle" color="gray" aria-label={t("preview.display")}>
              <Icon name="gear" size={16} />
            </ActionIcon>
          </Popover.Target>
          <Popover.Dropdown p="md">
            <Stack gap="sm">
              {engines.length > 1 && engineId && select(engineId, onEngine, engines.map((e) => ({ value: e.id, label: e.label, disabled: !e.available })), t("chat.agent"))}
              {models.length > 0 &&
                select(model, onModel, [{ value: "", label: modelDefault ? t("chat.defaultNamed", { name: modelDefault }) : t("chat.default") }, ...models.map((m) => ({ value: m.id, label: m.label }))], t("chat.model"))}
              {efforts.length > 0 &&
                select(effort, onEffort, [{ value: "", label: effortDefault ? t("chat.defaultNamed", { name: effortDefault }) : t("chat.effortDefault") }, ...efforts.map((l) => ({ value: l, label: l }))], t("chat.effort"))}
              <Checkbox size="xs" label={t("chat.autoCompact")} title={t("chat.autoCompactHint", { percent: Math.round(AUTO_COMPACT_AT * 100) })} checked={autoCompact} onChange={(e) => onAutoCompact(e.currentTarget.checked)} />
              <Checkbox size="xs" label={t("chat.chime")} title={t("chat.chimeHint", { secs: chime.secs })} checked={chime.on} onChange={(e) => setChimeOn(e.currentTarget.checked)} />
              <Group gap={6} grow>
                <Button size="compact-sm" variant="default" fw={500} disabled={busy || !canCompact} onClick={onCompact} title={t("chat.compactHint")}>
                  {t("chat.compact")}
                </Button>
                <Button
                  size="compact-sm"
                  variant="default"
                  fw={500}
                  c={sure ? "var(--bad)" : undefined}
                  bd={sure ? "1px solid var(--bad)" : undefined}
                  disabled={busy || (messages.length === 0 && conversations.length === 1)}
                  onClick={() => {
                    if (!sure) return setSure(true);
                    setSure(false);
                    onDelete();
                  }}
                >
                  {sure ? t("chat.deleteSure") : t("chat.delete")}
                </Button>
              </Group>
              <Button size="compact-sm" variant="default" fw={500} disabled={!activeLog || activeLog.messages.length === 0} onClick={() => activeLog && void saveRawLog(rawLogFileName(activeLog), rawLogJson(activeLog))} title={t("chat.downloadLogHint")}>
                {t("chat.downloadLog")}
              </Button>
            </Stack>
          </Popover.Dropdown>
        </Popover>
      </Group>
      {(usedContext || shownLimits.length > 0) && (
        <Group gap="4px 14px" px={14} py={6} fz={11.5} c="dimmed" bd="0 solid var(--border)" style={{ flex: "none", borderBottomWidth: 1 }}>
          {usedContext && (
            <Meter
              label={t("chat.context")}
              percent={(usedContext.used / usedContext.window) * 100}
              title={t("chat.contextHint", { used: usedContext.used.toLocaleString(), window: usedContext.window.toLocaleString() })}
            />
          )}
          {shownLimits.map((l) => (
            <Meter
              key={l.label}
              label={l.label === "5h" ? t("chat.limit5h") : l.label === "weekly" ? t("chat.limitWeek") : l.label}
              percent={l.percent}
              title={l.resetsAt ? t("chat.resets", { when: new Date(l.resetsAt * 1000).toLocaleString() }) : t("chat.limit")}
            />
          ))}
        </Group>
      )}
      <Stack gap={16} p={16} role="log" aria-live="polite" style={{ flex: 1, overflowY: "auto", minHeight: 0 }}>
        {messages.length === 0 && !live && (
          <Stack align="center" gap="xs" m="auto" maw={380} ta="center" className="fade-up">
            <Box c="var(--accent)" p={12} mb={4} style={{ display: "flex", borderRadius: 16, background: "var(--accent-soft)" }}>
              <Icon name="sparkle" size={26} />
            </Box>
            <Title order={3} fz={18} fw={650} lts="-0.01em" c="var(--text)">{t("chat.emptyTitle")}</Title>
            <Text c="dimmed" fz={13} lh={1.5}>{t("chat.emptyHint")}</Text>
            {!unavailable && (
              <Stack gap={8} mt={14} w="100%">
                {suggestions.map((s) => (
                  <UnstyledButton
                    key={s}
                    className="lift"
                    onClick={() => !busy && onSend(s)}
                    px={14}
                    py={10}
                    fz={13}
                    ta="left"
                    bd="1px solid var(--border)"
                    style={{ borderRadius: 12, background: "var(--surface-2)", display: "flex", gap: 10, alignItems: "center", opacity: busy ? 0.5 : 1 }}
                  >
                    <Box c="var(--accent)" style={{ display: "flex", flex: "none" }}><Icon name="sparkle" size={13} /></Box>
                    {s}
                  </UnstyledButton>
                ))}
              </Stack>
            )}
          </Stack>
        )}
        {messages.map((m) =>
          m.role === "note" && m.text === STEP_LIMIT_NOTE ? (
            <Group key={m.id} gap={8} justify="center" wrap="wrap" style={{ alignSelf: "center" }}>
              <Text className="chip">{t("chat.stepLimit", { count: m.limit ?? 0 })}</Text>
              {m === messages[messages.length - 1] && !busy && (
                <Button size="compact-xs" variant="light" onClick={() => onSend(t("chat.continueText"))}>{t("chat.continue")}</Button>
              )}
            </Group>
          ) : m.role === "note" ? (
            <Text key={m.id} className="chip" style={{ alignSelf: "center" }}>
              {m.text === "compacted" ? t("chat.compacted") : m.text}
            </Text>
          ) : m.role === "user" ? (
            <Group key={m.id} wrap="nowrap" justify="flex-end" style={{ minWidth: 0 }} className="fade-up">
              <Box
                maw="88%"
                px={14}
                py={9}
                fz={13.5}
                lh={1.5}
                c="var(--accent-text)"
                style={{ minWidth: 0, borderRadius: 16, borderBottomRightRadius: 5, background: "var(--accent-grad)", boxShadow: "0 2px 10px color-mix(in srgb, var(--accent) 28%, transparent)", whiteSpace: "pre-wrap", overflowWrap: "anywhere" }}
              >
                {m.files && m.files.length > 0 && <Box mb={6} c="var(--text)"><Files files={m.files} /></Box>}
                {m.text}
              </Box>
            </Group>
          ) : (
            <Group key={m.id} wrap="nowrap" align="flex-start" gap={10} style={{ minWidth: 0 }} className="fade-up">
              <Avatar />
              <Box fz={13.5} style={{ minWidth: 0, flex: 1, overflowWrap: "anywhere" }}>
                {m.steps ? (
                  <Steps steps={m.steps} />
                ) : (
                  <>
                    {m.thinking && <Thought text={m.thinking} />}
                    {m.tools && <Tools tools={m.tools.filter((c) => typeof c === "object")} />}
                  </>
                )}
                {!m.steps && m.text && <Block tone={TONES.say}><Box px={12} py={9}><Say text={m.text} /></Box></Block>}
                {m.change && (
                  <Group gap={6} mt={8} px={9} py={4} fz={12} ff="monospace" bg="var(--surface-2)" bd="1px solid var(--border)" w="fit-content" wrap="nowrap" style={{ borderRadius: 8 }}>
                    <Icon name="code" size={13} /> {t("source.files")}
                    <Text span inherit c="var(--ok)">+{m.change.added}</Text>
                    <Text span inherit c="var(--bad)">−{m.change.removed}</Text>
                  </Group>
                )}
              </Box>
            </Group>
          ),
        )}
        {live && (
          <Group wrap="nowrap" align="flex-start" gap={10} style={{ minWidth: 0 }}>
            {working === "compact" ? (
              <Text className="chip" style={{ alignSelf: "center", margin: "0 auto" }}>{t("chat.compacting")}</Text>
            ) : (
              <>
                <Avatar busy />
                <Box fz={13.5} aria-label={t("chat.thinking")} style={{ minWidth: 0, flex: 1, overflowWrap: "anywhere" }}>
                  <Steps steps={live.steps} thinking />
                  {live.steps.length === 0 && <Loader type="dots" size="sm" color="dimmed" />}
                </Box>
              </>
            )}
          </Group>
        )}
        {error && <Text role="alert" fz={13} c="var(--bad)" px={12} py={9} bg="color-mix(in srgb, var(--bad) 10%, transparent)" bd="1px solid color-mix(in srgb, var(--bad) 35%, transparent)" style={{ borderRadius: 10, overflowWrap: "anywhere" }}>{error}</Text>}
        <div ref={endRef} />
      </Stack>
      {unavailable && <Text fz={13} c="var(--bad)" mx={12} mb={8} px={12} py={9} bg="color-mix(in srgb, var(--bad) 10%, transparent)" style={{ borderRadius: 10, overflowWrap: "anywhere" }}>{unavailable}</Text>}
      <Box p={12} pt={4} style={{ flex: "none" }}>
        <Stack
          component="form"
          gap={4}
          p={8}
          bd="1px solid var(--border)"
          style={{
            borderRadius: 16,
            background: "var(--surface-2)",
            transition: "border-color .15s, box-shadow .15s",
            ...(over ? { borderColor: "var(--accent)", borderStyle: "dashed" } : {}),
          }}
          onFocusCapture={(e) => ((e.currentTarget as HTMLElement).style.boxShadow = "0 0 0 3px var(--accent-soft)")}
          onBlurCapture={(e) => ((e.currentTarget as HTMLElement).style.boxShadow = "none")}
          onDragOver={(e) => {
            if (unavailable || !e.dataTransfer.types.includes("Files")) return;
            e.preventDefault();
            setOver(true);
          }}
          onDragLeave={() => setOver(false)}
          onDrop={(e) => {
            setOver(false);
            if (unavailable || e.dataTransfer.files.length === 0) return;
            e.preventDefault();
            attach([...e.dataTransfer.files]);
          }}
          onSubmit={(e) => {
            e.preventDefault();
            submit();
          }}
        >
          {files.length > 0 && <Box px={4} pt={2}><Files files={files} onRemove={(i) => setFiles((cur) => cur.filter((_, j) => j !== i))} /></Box>}
          {problem && <Text fz={12.5} c="var(--bad)" px={6} style={{ overflowWrap: "anywhere" }}>{problem}</Text>}
          <Textarea
            variant="unstyled"
            value={draft}
            autosize
            minRows={2}
            maxRows={8}
            disabled={!!unavailable}
            placeholder={t("chat.placeholder")}
            styles={{ input: { padding: "4px 8px", fontSize: 13.5 } }}
            onChange={(e) => setDraft(e.currentTarget.value)}
            onPaste={(e) => {
              const pasted = [...e.clipboardData.files];
              if (pasted.length === 0) return;
              e.preventDefault();
              attach(pasted);
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                submit();
              }
            }}
          />
          <Group gap={4} wrap="nowrap">
            <input
              ref={picker}
              type="file"
              multiple
              hidden
              onChange={(e) => {
                attach([...(e.currentTarget.files ?? [])]);
                e.currentTarget.value = "";
              }}
            />
            <Menu position="top-start" offset={6} disabled={!!unavailable}>
              <Tooltip label={t("chat.attach")}>
                <Menu.Target>
                  <ActionIcon type="button" variant="subtle" color="gray" disabled={!!unavailable} aria-label={t("chat.attach")}>
                    <Icon name="attach" size={16} />
                  </ActionIcon>
                </Menu.Target>
              </Tooltip>
              <Menu.Dropdown>
                <Menu.Item leftSection={<Icon name="upload" size={14} />} onClick={() => picker.current?.click()}>{t("chat.upload")}</Menu.Item>
                <Menu.Item leftSection={<Icon name="pen" size={14} />} onClick={() => setSketching(true)}>{t("chat.sketch")}</Menu.Item>
              </Menu.Dropdown>
            </Menu>
            {sketching && (
              <SketchDialog
                onClose={() => setSketching(false)}
                onDone={(png) => {
                  setSketching(false);
                  void attach([new File([png], `sketch-${Date.now() % 100000}.png`, { type: "image/png" })]);
                }}
              />
            )}
            <Text visibleFrom="md" className="hide-narrow" flex={1} fz={11} c="dimmed" pl={4}>{t("chat.hint")}</Text>
            <Box flex={1} hiddenFrom="md" />
            {busy ? (
              <Button type="button" size="compact-md" variant="default" radius="xl" onClick={onStop} leftSection={<Box w={9} h={9} bg="currentColor" style={{ borderRadius: 2 }} />}>
                {t("chat.stop")}
              </Button>
            ) : (
              <ActionIcon type="submit" size={34} radius="xl" disabled={!canSend} aria-label={t("chat.send")} title={t("chat.send")} style={canSend ? undefined : { background: "var(--surface-3)", border: "1px solid var(--border)", boxShadow: "none" }}>
                <Icon name="send" size={16} />
              </ActionIcon>
            )}
          </Group>
        </Stack>
      </Box>
    </Stack>
  );
}
