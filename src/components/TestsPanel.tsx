import { useEffect, useRef, useState } from "react";
import { ActionIcon, Box, Group, Loader, Stack, Text, UnstyledButton } from "@mantine/core";
import { useTranslation } from "react-i18next";
import { listTests, runTests, stopTests, type TestListing, type TestResult } from "../api";
import { fullKey } from "../files";
import { getPref, setPref } from "../prefs";
import type { SourceFile } from "../types";
import { Icon } from "./Icon";

/** Which tests a run covers: a file, and one test of it (both absent: all). */
interface Filter {
  file?: string;
  name?: string;
}

const covers = (running: Filter | null, file: string, name?: string) =>
  !!running && (!running.file || running.file === file) && (!running.name || !name || running.name === name);

const keyOf = (file: string, name: string) => `${file}\0${name}`;

/**
 * The unit tests of the parts (the NAME.test.<ending> files): run them all, a file or one test and see what passed.
 * They run in the backend; a test file never takes part in the model, so editing one does not re-render it.
 */
export function TestsPanel({ files, onOpen, onPresent }: { files: SourceFile[]; onOpen: (name: string) => void; onPresent?: (on: boolean) => void }) {
  const { t } = useTranslation();
  const key = fullKey(files);
  const [listing, setListing] = useState<TestListing[]>([]);
  const [results, setResults] = useState<Record<string, TestResult>>({});
  const [running, setRunning] = useState<Filter | null>(null);
  const [ranKey, setRanKey] = useState<string | null>(null);
  const [logs, setLogs] = useState<string[]>([]);
  const [cut, setCut] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [open, setOpen] = useState(() => getPref<boolean>("testsOpen") !== false);
  const filesRef = useRef(files);
  filesRef.current = files;

  // which tests the test files have, read again shortly after the files stop changing
  useEffect(() => {
    let live = true;
    const timer = setTimeout(() => {
      listTests(filesRef.current)
        .then((l) => live && setListing(l))
        .catch(() => live && setListing([]));
    }, 300);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [key]);

  const present = listing.length > 0 || !!running;
  useEffect(() => onPresent?.(present), [present, onPresent]);
  if (!present) return null;

  const busy = !!running;
  const run = (filter: Filter = {}) => {
    setRunning(filter);
    setProblem(null);
    const at = key;
    runTests(files, filter.file, filter.name)
      .then((r) => {
        setResults((old) => {
          const next: Record<string, TestResult> = filter.file ? { ...old } : {};
          if (filter.file) {
            for (const k of Object.keys(next)) if (k.startsWith(filter.file + "\0") && (!filter.name || next[k]!.name === filter.name)) delete next[k];
          }
          for (const x of r.tests) next[keyOf(x.file, x.name)] = x;
          return next;
        });
        setLogs(r.logs);
        setCut(r.cutShort);
        setRanKey(at);
      })
      .catch((e) => setProblem(String(e)))
      .finally(() => setRunning(null));
  };
  const all = Object.values(results);
  const failed = all.filter((r) => !r.ok).length;
  const total = listing.reduce((n, l) => n + Math.max(1, l.names.length), 0);
  const stale = ranKey !== null && ranKey !== key;
  const summary = busy
    ? t("tests.running")
    : all.length === 0
      ? t("tests.count", { n: total })
      : failed
        ? t("tests.failed", { failed, passed: all.length - failed })
        : t("tests.passed", { n: all.length });
  const toggle = () => {
    setPref("testsOpen", !open);
    setOpen(!open);
  };

  return (
    <Stack gap={0} bd="0 solid var(--hairline)" style={{ flex: "0 1 auto", minHeight: 0, borderBottomWidth: 1 }}>
      <Group gap={0} wrap="nowrap" px={14} py={9} style={{ flex: "none" }}>
        <UnstyledButton onClick={toggle} aria-expanded={open} className="eyebrow" style={{ flex: 1, minWidth: 0 }}>
          <Group gap={6} wrap="nowrap">
            <Box style={{ display: "flex", transform: open ? undefined : "rotate(-90deg)" }}>
              <Icon name="chevron" size={14} />
            </Box>
            <span>
              {t("tests.title")}{" "}
              <Text span inherit c={failed && !busy ? "red" : "dimmed"} role="status">
                {summary}
                {!busy && all.length > 0 && stale ? " · " + t("tests.stale") : ""}
              </Text>
            </span>
          </Group>
        </UnstyledButton>
        {busy ? (
          <ActionIcon variant="subtle" color="gray" size="sm" onClick={() => void stopTests()} title={t("tests.stop")} aria-label={t("tests.stop")}>
            <Icon name="stop" size={13} />
          </ActionIcon>
        ) : (
          <ActionIcon variant="subtle" color="gray" size="sm" onClick={() => run()} title={t("tests.runAll")} aria-label={t("tests.runAll")}>
            <Icon name="play" size={13} />
          </ActionIcon>
        )}
      </Group>
      {open && (
        <Stack gap={4} px={14} pb={12} style={{ flex: "0 1 auto", minHeight: 0, maxHeight: 280, overflowY: "auto" }}>
          {problem && <Text fz={11.5} c="red" ff="monospace" style={{ overflowWrap: "anywhere" }}>{problem}</Text>}
          {cut && !busy && <Text fz={11.5} c="dimmed">{t("tests.cut", { why: cut })}</Text>}
          {listing.map((l) => {
            const names = results[keyOf(l.file, "(file)")] ? [...l.names, "(file)"] : l.names;
            return (
              <Stack key={l.file} gap={2}>
                <Group gap={4} wrap="nowrap">
                  <UnstyledButton onClick={() => onOpen(l.file)} style={{ minWidth: 0 }}>
                    <Text ff="monospace" fz={12} fw={600} truncate>{l.file}</Text>
                  </UnstyledButton>
                  <ActionIcon
                    variant="subtle"
                    color="gray"
                    size={20}
                    ml="auto"
                    disabled={busy}
                    onClick={() => run({ file: l.file })}
                    title={t("tests.runFile", { file: l.file })}
                    aria-label={t("tests.runFile", { file: l.file })}
                  >
                    {covers(running, l.file) ? <Loader size={11} /> : <Icon name="play" size={12} />}
                  </ActionIcon>
                </Group>
                {l.error && (
                  <Text fz={11.5} c="red" ff="monospace" pl={10} style={{ whiteSpace: "pre-wrap", overflowWrap: "anywhere" }}>
                    {l.line ? t("tests.line", { n: l.line }) + ": " : ""}
                    {l.error}
                  </Text>
                )}
                {names.map((name) => {
                  const r = results[keyOf(l.file, name)];
                  const going = covers(running, l.file, name);
                  return (
                    <Stack key={name} gap={1} pl={10}>
                      <Group gap={6} wrap="nowrap" fz={12}>
                        <Box
                          c={r ? (r.ok ? "teal" : "red") : "dimmed"}
                          style={{ display: "flex", flex: "none", width: 13 }}
                          aria-label={going ? t("tests.running") : r ? t(r.ok ? "tests.pass" : "tests.fail") : t("tests.notRun")}
                        >
                          {going ? <Loader size={11} /> : r ? <Icon name={r.ok ? "check" : "close"} size={13} /> : <Text span inherit>·</Text>}
                        </Box>
                        <Text inherit truncate title={name} opacity={r && stale ? 0.6 : 1} style={{ minWidth: 0 }}>{name}</Text>
                        {r && <Text span inherit c="dimmed" style={{ flex: "none" }}>{r.ms} ms</Text>}
                        <ActionIcon
                          variant="subtle"
                          color="gray"
                          size={20}
                          ml="auto"
                          disabled={busy || name === "(file)"}
                          onClick={() => run({ file: l.file, name })}
                          title={t("tests.runOne", { name })}
                          aria-label={t("tests.runOne", { name })}
                        >
                          <Icon name="play" size={12} />
                        </ActionIcon>
                      </Group>
                      {r && !r.ok && (
                        <Text fz={11.5} c="red" ff="monospace" pl={19} style={{ whiteSpace: "pre-wrap", overflowWrap: "anywhere" }}>
                          {r.line ? t("tests.line", { n: r.line }) + ": " : ""}
                          {r.error}
                        </Text>
                      )}
                    </Stack>
                  );
                })}
              </Stack>
            );
          })}
          {logs.length > 0 && !busy && (
            <Text fz={11} c="dimmed" ff="monospace" style={{ whiteSpace: "pre-wrap", overflowWrap: "anywhere" }}>{logs.slice(-5).join("\n")}</Text>
          )}
        </Stack>
      )}
    </Stack>
  );
}
