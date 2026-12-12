import type { ChatLog, ChatMessage, Step, ToolCall } from "../types";

/** Marks a picture's bytes left out of the log: the picture is referred to by name, mime and size. */
export interface PictureRef {
  name: string;
  mime: string;
  bytes: number;
}

const pictureRef = (name: string, mime: string, b64: string | undefined): PictureRef => ({
  name,
  mime,
  bytes: b64 ? Math.floor((b64.length * 3) / 4) : 0,
});

function toolOf(c: ToolCall) {
  return {
    id: c.id,
    name: c.name,
    /** The call as the agent made it: the JavaScript of a `code` call, or the command line. */
    input: c.input,
    error: c.error,
    done: c.done,
    result: c.output.map((p) => (p.type === "text" ? { type: "text" as const, text: p.text } : { type: "picture" as const, ...pictureRef("tool-picture", p.mime, p.data) })),
  };
}

function stepOf(s: Step) {
  return s.type === "tool" ? { type: "tool" as const, call: toolOf(s.call) } : s;
}

function messageOf(m: ChatMessage) {
  return {
    id: m.id,
    role: m.role,
    text: m.text,
    files: m.files?.map((f) => pictureRef(f.name, f.mime, f.data)),
    thinking: m.thinking,
    tools: m.tools?.filter((c) => typeof c === "object").map(toolOf),
    steps: m.steps?.map(stepOf),
    change: m.change,
  };
}

/**
 * Everything the app kept of a conversation, as one JSON document: each message in order with the
 * agent's thinking, its tool calls (code or command, what they printed, pictures by name and size),
 * the compaction summary and notes, the agent's session and how full its memory was. No picture bytes.
 */
export function rawLogJson(chat: ChatLog, app = { name: "fc", exportedAt: new Date().toISOString() }): string {
  return JSON.stringify(
    {
      app,
      conversation: {
        id: chat.id,
        title: chat.title,
        updated: new Date(chat.updated).toISOString(),
        session: chat.session,
        usage: chat.context,
        compactionSummary: chat.summary,
        autoCompact: chat.autoCompact,
      },
      messages: chat.messages.map(messageOf),
    },
    null,
    2,
  );
}

export function rawLogFileName(chat: ChatLog): string {
  const slug = chat.title
    .trim()
    .replace(/[^\p{L}\p{N}]+/gu, "-")
    .replace(/^-|-$/g, "")
    .slice(0, 40);
  return `fc-chat-${slug || chat.id}.json`;
}
