/**
 * What a `code` call does, in a few words for the chat: the fc commands and file edits it contains, in order
 * ("edit ring.scad", "shot ×3", "check"). Read from the code text, so it also works while the code streams.
 */
const STEP = /\bfc(?:\.(safe|read|edit|write))?\(\s*(['"`])((?:\\.|(?!\2)[^\\])*)\2/g;
const TWO_WORDS = new Set(["src", "img", "kb", "supports", "zone", "print", "mesh"]);

export interface CodeStep {
  label: string;
  count: number;
}

export function summarizeCode(code: string): CodeStep[] {
  const steps: CodeStep[] = [];
  for (const m of code.matchAll(STEP)) {
    const kind = m[1];
    const arg = m[3] ?? "";
    let label: string;
    if (kind === "read" || kind === "edit" || kind === "write") label = `${kind} ${arg}`;
    else {
      const words = arg.trim().split(/\s+/);
      if (!words[0] || words[0].startsWith("${")) continue;
      label = TWO_WORDS.has(words[0]) && words[1] && !words[1].startsWith("-") ? `${words[0]} ${words[1]}` : words[0];
    }
    const last = steps[steps.length - 1];
    if (last?.label === label) last.count++;
    else steps.push({ label, count: 1 });
  }
  return steps;
}

/** `text` cut to `max` characters (at a line end when one is near), and whether anything was cut. */
export function cutText(text: string, max = 1500): { text: string; cut: boolean } {
  if (text.length <= max) return { text, cut: false };
  const nl = text.lastIndexOf("\n", max);
  return { text: text.slice(0, nl > max * 0.6 ? nl : max), cut: true };
}

/** The tool is the JavaScript one (named `code`, or `mcp__fc__code`). */
export const isCodeTool = (name: string) => name === "code" || name.endsWith("__code");

/** One line for the folded call: the steps, or the first line of the code when none could be read. */
export function toolTitle(code: string): string {
  const steps = summarizeCode(code);
  if (!steps.length) return code.trim().split("\n")[0] ?? "";
  return steps.map((s) => (s.count > 1 ? `${s.label} ×${s.count}` : s.label)).join(" · ");
}
