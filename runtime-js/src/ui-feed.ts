// The conversation feed for the Flutter UI (plan 1c Task 3): the selected conversation's structural view (`watch`),
// shaped into compact entries and live state and pushed to Rust through `ui_conversation`, each push naming its
// conversation (plan 1d Task 10). Rust caps, merges and assembles
// it; it is the authority for every cap. The caps are applied here too (ruling R1), before anything is serialized, so a
// megabyte tool output is not stringified again on every push.
import type { PendingSend, SendState } from "./composer-sends.ts";
import { refKey } from "./image-budget.ts";
import type {
  Conversation,
  ConversationView,
  ConversationWatch,
  ConversationWindow,
  Cursor,
  EntryId,
  EntryRecord,
  LiveState,
  NestedToolSlot,
  TaskId,
} from "@earendil-works/pi-durable";
import type { Message } from "@earendil-works/pi-ai";
import { calculateContextTokens, estimateMessageTokens } from "@earendil-works/pi-ai/utils/estimate";
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import { hostCall } from "./host.ts";
import { EXCHANGE_KIND, EXT_RUN_END_KIND, EXT_RUN_ENTRY_KIND, answerText, exchangeOf } from "./runs/index.ts";
import type { Exchange, RunEnd } from "./runs/index.ts";
import { afterSkillBlock } from "./core/skills/block.ts";

/** Longest text field, in UTF-8 bytes (Rust's `MAX_UI_TEXT`). */
export const MAX_UI_TEXT = 256 * 1024;
/** Longest serialized `args`/`details`, in bytes (Rust's `MAX_UI_JSON`); larger ones are dropped. */
export const MAX_UI_JSON = 64 * 1024;
/** Longest call id, tool name or status, in UTF-8 bytes (Rust's `MAX_UI_ID`). */
export const MAX_UI_ID = 256;
/** Most tool calls of one assistant entry (Rust's `MAX_TOOL_CALLS`); later ones are left out. */
export const MAX_TOOL_CALLS = 128;
/** Most live tool slots (Rust's `MAX_SLOTS`); later ones are left out. */
export const MAX_SLOTS = 64;
/** Most nested task ids of one slot (Rust's `MAX_NESTED_TASKS`); later ones are left out. */
export const MAX_NESTED_TASKS = 128;
/** Most calls a codemode slot's synthesized `details.calls` lists, to bound what each push of a long script carries. */
export const MAX_SLOT_CALLS = 64;
/** The codemode tool's name (pi-durable 1.8.0 `CODEMODE_TOOL_NAME`, `dist/codemode/codemode.js` L19). */
const CODEMODE = "codemode";
/** Upstream's cut of a nested call's arguments in its details row (`codemode.js` L49 `ARGS_PREVIEW_CHARS`). */
const ARGS_PREVIEW_CHARS = 200;
/** Longest subject of a nested call in the feed. */
const SUBJECT_CHARS = 200;
/** How long the listener waits after each push; the watch folds commits meanwhile (the only throttle). */
export const UI_PUSH_MS = 100;

/** `truncatedBytes`: what the caps cut or dropped from this call, counted on its own row, not on its entry. */
export type FeedToolCall = { id: string; name: string; args?: unknown; truncatedBytes?: number };
/**
 * `truncatedBytes`: the bytes the caps cut or dropped from this entry (absent when none). An assistant entry's
 * `thinking` is its shown reasoning ({@link joinThinking}); `thinkingRedacted` is set when the provider redacted some.
 */
export type FeedEntry =
  | {
      id: string;
      role: "user";
      text: string;
      origin?: "action" | "error" | "scheduled" | "extension";
      /** A `scheduled` entry that is a reminder that fired: it starts no run. */
      reminder?: true;
      /** The extension whose `sendUserMessage` this is (`origin` is then `extension`). */
      ext?: string;
      skill?: string;
      template?: string;
      /** When it entered the conversation (Unix ms, pi-ai's `timestamp`): a queued message, when it was placed. */
      atMs?: number;
      truncatedBytes?: number;
    }
  | {
      id: string;
      role: "assistant";
      /** The task that wrote the entry. */
      task?: string;
      text: string;
      thinking?: string;
      thinkingRedacted?: true;
      toolCalls: FeedToolCall[];
      error?: string;
      /** When the response ended (pi-ai's `timestamp` plus `durationMs`; its start when it reports no duration). */
      atMs?: number;
      truncatedBytes?: number;
    }
  /** A line of the app's own about something that happened in the conversation. */
  | {
      id: string;
      role: "note";
      text: string;
      truncatedBytes?: number;
    }
  /** A tool's question and what the user did with it (`runs/exchange.ts`); without `answer`, they dismissed it. */
  | {
      id: string;
      role: "exchange";
      /** Who asked, when that is more than the assistant. */
      asker?: string;
      question: string;
      answer?: Exchange["answer"];
      /** When the user answered (Unix ms). */
      atMs: number;
      truncatedBytes?: number;
    }
  | {
      id: string;
      role: "runEnd";
      taskId: string;
      outcome: RunEnd;
      truncatedBytes?: number;
    }
  | {
      id: string;
      role: "run";
      taskId: string;
      ext: string;
      command?: string;
      args?: string;
      action?: string;
      truncatedBytes?: number;
    }
  | {
      id: string;
      role: "toolResult";
      callId: string;
      name: string;
      text: string;
      details?: unknown;
      isError: boolean;
      ext?: string;
      ver?: string;
      truncatedBytes?: number;
    };
/**
 * `nestedTaskIds`: the task ids (`String(taskId)`) of the slot's unfinished nested descendants (`pi.live.nestedTools`,
 * by `parentTaskId`), in task order; the UI attaches their approval cards to the slot's row (plan 2c Task 8).
 */
export type FeedSlot = {
  callId: string;
  taskId?: string;
  nestedTaskIds: string[];
  name: string;
  status: string;
  output?: string;
  details?: unknown;
  ext?: string;
  ver?: string;
  truncatedBytes?: number;
};
/** The shown conversation's model and context use (Task 6); `contextWindow` is pi-ai's `Model.contextWindow`. */
export type FeedAgent = {
  provider: string;
  modelId: string;
  modelName: string;
  thinkingLevel: string;
  contextTokens?: number;
  contextWindow?: number;
  /** Whether the model takes images (pi-ai's `Model.input`); absent for a model not in the catalog. */
  images?: boolean;
  /** The conversation's folder (`pi.agent`'s `cwd`), when one is stored. */
  folder?: string;
};
export type ModelDescriber = (provider: string, modelId: string) => { name: string; contextWindow: number; images: boolean } | undefined;
/** `thinking`: the streaming partial's reasoning so far ({@link joinThinking}). */
/** A composer send not yet in the transcript (src/composer-sends.ts). */
export type FeedSend = {
  id: string;
  state: SendState;
  text: string;
  /** File names. */
  attachments: string[];
  skill?: string;
  template?: string;
};
export type FeedLive = { waiting?: FeedSend[]; busy: boolean; streaming?: string; thinking?: string; retryAt?: number; failure?: string; slots: FeedSlot[]; agent?: FeedAgent };

let describer: ModelDescriber | undefined;
/** Sets how a model is named and sized (`boot` passes pi-ai's catalog); undefined: stats carry the id as the name. */
export function setModelDescriber(describe: ModelDescriber | undefined): void {
  describer = describe;
}

const USER = "pi.user";
/**
 * A user input with attachments (plan 1d Task 11, `core/attachments`): placed as this entry kind with
 * `data.attachments`; its model message is the user message (text with the attachments' path lines and notes, then the
 * fitted images), shown as a user entry. With `data.skill` (plan 2d Task 4, a skill invoked from the composer) the
 * message starts with the skill's block, which is not shown: the entry carries `skill` and the text after the block.
 * With `data.template` (plan 2f Task 2, a prompt template picked in the composer) the message is the template's
 * expansion (after the skill block when both), shown as the text: the entry carries `template` too.
 */
const USER_INPUT = "pidroid.user-input";

/** The skill name of a `pidroid.user-input` entry's `data.skill`, if any. */
function skillOf(e: EntryRecord): string | undefined {
  const name = (e.data as { skill?: { name?: unknown } } | null | undefined)?.skill?.name;
  return typeof name === "string" ? name : undefined;
}

/** The template name of a `pidroid.user-input` entry's `data.template`, if any. */
function templateOf(e: EntryRecord): string | undefined {
  const name = (e.data as { template?: { name?: unknown } } | null | undefined)?.template?.name;
  return typeof name === "string" ? name : undefined;
}

/** A surface's action turn (plan 1d Task 16, core/a2ui): a user item showing `userMessage`, else `Action: <name>`. */
export const UI_ACTION_KIND = "pidroid.ui-action";
/** The core's word on a review this conversation proposed (`noteReview`). */
export const REVIEW_NOTE_KIND = "pidroid.review-note";
/** A surface's renderer error turn (Task 16): a user item `Surface error: <code>`. */
export const UI_ERROR_KIND = "pidroid.ui-error";
/**
 * A scheduled action delivered into the conversation (core/schedule): an admitted input whose model content is the
 * agent's prompt. Shown from its entry data, never from that content.
 */
export const SCHEDULED_INPUT_KIND = "pidroid.scheduled-input";
/** A scheduled reminder that fired: a passive entry with no model content, shown like the input. */
export const SCHEDULED_NOTICE_KIND = "pidroid.scheduled-notice";
const ASSISTANT = "pi.assistant";
const TOOL_RESULT = "pi.tool-result";

/**
 * An extension run's row (kind `EXT_RUN_ENTRY_KIND`, src/runs) as a feed entry: data `{taskId, ext, command, args}` for a
 * command, `{taskId, ext, action}` for a tap's run. The model does not see it; the row holds the run's approval cards.
 * `undefined` for data of another shape.
 */
function runEntry(e: EntryRecord, cut: Cut): FeedEntry | undefined {
  const d = e.data as Record<string, unknown> | null | undefined;
  if (d === null || typeof d !== "object" || typeof d.taskId !== "string" || typeof d.ext !== "string") return undefined;
  const base = { id: String(e.id), role: "run" as const, taskId: cut.id(d.taskId), ext: cut.id(d.ext) };
  if (typeof d.command === "string" && typeof d.args === "string") {
    return { ...base, command: cut.id(d.command), args: cut.text(d.args), ...cut.field };
  }
  if (typeof d.action === "string") return { ...base, action: cut.id(d.action), ...cut.field };
  return undefined;
}

/** How a run ended (kind `EXT_RUN_END_KIND`, data `{taskId, outcome}`), which the app shows on the run's row. */
function runEndEntry(e: EntryRecord, cut: Cut): FeedEntry | undefined {
  const d = e.data as Record<string, unknown> | null | undefined;
  if (d === null || typeof d !== "object" || typeof d.taskId !== "string") return undefined;
  if (d.outcome !== "failed" && d.outcome !== "stopped") return undefined;
  return { id: String(e.id), role: "runEnd", taskId: cut.id(d.taskId), outcome: d.outcome, ...cut.field };
}

/** The asker of a question that no extension's tool asked (`ui_runs.rs`). */
const ASSISTANT_ASKER = "Assistant";

/** The question and answer `e` holds as a feed entry; `undefined` for anything `exchangeOf` refuses. */
function exchangeEntry(e: EntryRecord, cut: Cut): FeedEntry | undefined {
  const x = exchangeOf(e);
  if (x === undefined) return undefined;
  const { answer } = x;
  return {
    id: String(e.id),
    role: "exchange",
    ...(x.asker === ASSISTANT_ASKER ? {} : { asker: cut.id(x.asker) }),
    question: cut.text(x.question),
    ...(answer === undefined
      ? {}
      : {
          answer: {
            fields: answer.fields.map(f => ({
              ...(f.label === undefined ? {} : { label: cut.text(f.label) }),
              value: cut.text(f.value),
            })),
            ...(answer.button === undefined ? {} : { button: cut.text(answer.button) }),
          },
        }),
    atMs: x.atMs,
    ...cut.field,
  };
}

const LONE_SURROGATE = /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/g;
/** A JSON text holding a lone surrogate escape, which Rust's JSON parser refuses. */
const LONE_SURROGATE_ESCAPE = /\\ud[89ab][0-9a-f]{2}(?!\\ud[c-f][0-9a-f]{2})|(?<!\\ud[89ab][0-9a-f]{2})\\ud[c-f][0-9a-f]{2}/i;

/**
 * The caps {@link shapeEntry} applies: `text`, the longest text field in UTF-8 bytes; `json`, the longest serialized
 * `args`/`details` (larger ones are dropped). The feed uses {@link FEED_CAPS}; the Markdown export its own
 * (`export-md.ts` `EXPORT_CAPS`, plan 2f Decision 6).
 */
export type ShapeCaps = { text: number; json: number };
/** The feed's caps (Rust's `MAX_UI_TEXT` and `MAX_UI_JSON`). */
export const FEED_CAPS: ShapeCaps = { text: MAX_UI_TEXT, json: MAX_UI_JSON };

/** Counts what the caps cut from one entry or slot. */
export class Cut {
  bytes = 0;
  private readonly caps: ShapeCaps;

  constructor(caps: ShapeCaps = FEED_CAPS) {
    this.caps = caps;
  }

  /** The longest serialized `args`/`details`, in bytes. */
  get jsonCap(): number {
    return this.caps.json;
  }

  /** `s` made well-formed and cut to `max` UTF-8 bytes at a character boundary. */
  text(s: string, max = this.caps.text): string {
    const t = s.replace(LONE_SURROGATE, "�");
    // Fast path: no character takes more than 3 UTF-8 bytes per UTF-16 unit.
    if (t.length * 3 <= max) return t;
    let bytes = 0;
    let end = -1;
    for (let i = 0; i < t.length; i++) {
      const c = t.charCodeAt(i);
      let n: number;
      if (c < 0x80) n = 1;
      else if (c < 0x800) n = 2;
      else if (c >= 0xd800 && c <= 0xdbff) {
        n = 4;
        i++;
      } else n = 3;
      if (end < 0 && bytes + n > max) end = c >= 0xd800 && c <= 0xdbff ? i - 1 : i;
      bytes += n;
    }
    if (end < 0) return t;
    const kept = t.slice(0, end);
    this.bytes += bytes - utf8Length(kept);
    return kept;
  }

  /** An id, name or status: cut to `MAX_UI_ID` bytes. */
  id(s: string): string {
    return this.text(s, MAX_UI_ID);
  }

  /** `v` unless its JSON is over the `json` cap (or unparseable in Rust): then dropped and counted. */
  json(v: unknown): unknown {
    if (v === undefined) return undefined;
    let s: string | undefined;
    try {
      s = JSON.stringify(v);
    } catch {
      return undefined;
    }
    if (s === undefined) return undefined;
    // Only escapes and ASCII would keep this under the cap per UTF-16 unit; count exactly once it might not be.
    const n = s.length * 3 <= this.caps.json ? s.length : utf8Length(s);
    if (n > this.caps.json || LONE_SURROGATE_ESCAPE.test(s)) {
      this.bytes += n;
      return undefined;
    }
    return v;
  }

  /** `truncatedBytes` for the shape: present only when something was cut. */
  get field(): { truncatedBytes?: number } {
    return this.bytes > 0 ? { truncatedBytes: this.bytes } : {};
  }
}

export function utf8Length(s: string): number {
  let n = 0;
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c < 0x80) n += 1;
    else if (c < 0x800) n += 2;
    else if (c >= 0xd800 && c <= 0xdbff && i + 1 < s.length) {
      n += 4;
      i++;
    } else n += 3;
  }
  return n;
}

/**
 * The built-in stamp of `details` (`_pidroid: {ext, ver}`, src/core/install.ts) as `ext` and `ver`, when both are
 * strings. Read before `cut.json` can drop the details (F13), so a row whose details are over the cap keeps its view.
 */
function stampOf(details: unknown, cut: Cut): { ext?: string; ver?: string } {
  const stamp = (details as { _pidroid?: { ext?: unknown; ver?: unknown } } | null | undefined)?._pidroid;
  if (typeof stamp?.ext !== "string" || typeof stamp.ver !== "string") return {};
  return { ext: cut.id(stamp.ext), ver: cut.id(stamp.ver) };
}

/**
 * `details` without the built-in stamp (`_pidroid`), which is PiDroid's own and not for the row (app-test item 2);
 * an object left empty becomes `undefined`. Applied after {@link stampOf} has read the stamp.
 */
function withoutStamp(details: unknown): unknown {
  if (details === null || typeof details !== "object" || Array.isArray(details) || !("_pidroid" in details)) {
    return details;
  }
  const { _pidroid: _, ...rest } = details as Record<string, unknown>;
  return Object.keys(rest).length === 0 ? undefined : rest;
}

type Block = { type: string; text?: string; thinking?: string; redacted?: boolean };

/**
 * The joined text blocks of `content`; an image block, or a stored image reference (`image-budget`), becomes `[image]`
 * when `images`, else is dropped; other blocks are dropped.
 */
export function joinText(content: string | readonly Block[], images: boolean): string {
  if (typeof content === "string") return content;
  const image = images ? "[image]" : "";
  return content
    .map(b => (b.type === "image" || refKey(b) !== undefined ? image : b.type === "text" ? (b.text ?? "") : ""))
    .join("");
}

/**
 * The reasoning of `content` as pi-coding-agent 1.8.0 shows it (`dist/modes/interactive/components/assistant-message.js`
 * L119–141): each thinking block trimmed, empty ones skipped, joined with a blank line. A redacted block (pi-ai 1.8.0
 * `dist/api/anthropic-messages.js` L633–641: `redacted: true`, placeholder text) is left out and sets `redacted`.
 */
function joinThinking(content: readonly Block[]): { thinking: string; redacted: boolean } {
  const parts: string[] = [];
  let redacted = false;
  for (const b of content) {
    if (b.type !== "thinking") continue;
    if (b.redacted === true) {
      redacted = true;
      continue;
    }
    const t = (b.thinking ?? "").trim();
    if (t) parts.push(t);
  }
  return { thinking: parts.join("\n\n"), redacted };
}

/**
 * The feed text of a surface's action or error turn, from its entry data (the content the model sees is the framed
 * message, not shown); `undefined` for data of another shape.
 */
function uiTurnText(e: EntryRecord): string | undefined {
  const data = e.data as { name?: unknown; userMessage?: unknown; code?: unknown } | null | undefined;
  if (e.kind === UI_ACTION_KIND) {
    if (typeof data?.userMessage === "string" && data.userMessage !== "") return data.userMessage;
    return typeof data?.name === "string" ? `Action: ${data.name}` : undefined;
  }
  return typeof data?.code === "string" ? `Surface error: ${data.code}` : undefined;
}

/**
 * The feed text of a scheduled entry, `Scheduled: <label>` (then ` (late)` when it was delivered late) and the message
 * after a blank line, from its entry data; `undefined` for data of another shape.
 */
function scheduledText(e: EntryRecord): string | undefined {
  const data = e.data as { label?: unknown; message?: unknown; lateMs?: unknown; due?: unknown; skipped?: unknown } | null | undefined;
  if (typeof data?.label !== "string") return undefined;
  const message = typeof data.message === "string" && data.message !== "" ? `\n\n${data.message}` : "";
  const due = typeof data.due === "string" ? `, due ${data.due}` : "";
  const late = data.skipped === true ? "" : typeof data.lateMs === "number" ? ` (late${due})` : "";
  return `Scheduled: ${data.label}${late}${message}`;
}

/** The schedule of a scheduled entry, `undefined` for other entries. */
function scheduleOf(e: EntryRecord): string | undefined {
  if (e.kind !== SCHEDULED_INPUT_KIND && e.kind !== SCHEDULED_NOTICE_KIND) return undefined;
  const id = (e.data as { scheduleId?: unknown } | null | undefined)?.scheduleId;
  return typeof id === "string" ? id : undefined;
}

/** Whether `e` is the line that says a scheduled run waits (core/schedule). */
function isWaitingLine(e: EntryRecord): boolean {
  return e.kind === SCHEDULED_NOTICE_KIND && (e.data as { waiting?: unknown } | null | undefined)?.waiting === true;
}

/**
 * The waiting lines of `entries` (oldest first) that the feed leaves out: a later entry of the same schedule, in
 * `entries` or among the schedules `later`, says what became of the run.
 */
function staleWaiting(entries: readonly EntryRecord[], later: ReadonlySet<string> = new Set()): Set<EntryId> {
  const followed = new Set(later);
  const stale = new Set<EntryId>();
  for (let i = entries.length - 1; i >= 0; i--) {
    const e = entries[i]!;
    const schedule = scheduleOf(e);
    if (schedule === undefined) continue;
    if (isWaitingLine(e) && followed.has(schedule)) stale.add(e.id);
    followed.add(schedule);
  }
  return stale;
}

/**
 * Codemode's view summary: `"1 tool call"` or `"<n> tool calls"`, then `", <m> failed"` when calls failed, so the
 * script's line says so without expanding.
 */
function callSummary(calls: readonly unknown[]): string {
  const n = calls.length;
  const failed = calls.filter(c => (c as { status?: unknown } | null | undefined)?.status === "error").length;
  return `${n === 1 ? "1 tool call" : `${n} tool calls`}${failed === 0 ? "" : `, ${failed} failed`}`;
}

/** `s` with lone surrogates as U+FFFD, or `s` itself when it is not a string. */
function wellFormed(s: unknown): unknown {
  return typeof s === "string" ? s.replace(LONE_SURROGATE, "\uFFFD") : s;
}

/** A tool's `subject` (pi-durable `ToolRegistration.subject`) as its values in order. `""` when there is none. */
function subjectText(subject: unknown): string {
  if (subject === null || typeof subject !== "object") return "";
  return Object.values(subject)
    .map(v => (typeof v === "string" ? v : JSON.stringify(v)))
    .join(" ");
}

/**
 * A call's subject on one line, cut in the middle past `SUBJECT_CHARS` so a path keeps its file name. `""` when it has
 * none.
 */
function subjectLine(subject: unknown): string {
  let t = subjectText(subject).replace(/\s+/g, " ").trim();
  if (t.length > SUBJECT_CHARS) {
    const half = (SUBJECT_CHARS - 3) >> 1;
    t = `${t.slice(0, half)}...${t.slice(t.length - (SUBJECT_CHARS - 3 - half))}`;
  }
  // A cut may split a surrogate pair.
  return t.replace(LONE_SURROGATE, "\uFFFD");
}

/** Which call rows are kept when not all can be, lowest first; the newest first within each. */
function keepRank(status: unknown): number {
  switch (status) {
    case "sleeping":
    case "waiting":
      return 0;
    case "running":
      return 1;
    case "error":
      return 2;
    case "pending":
      return 3;
    case "cancelled":
      return 4;
    default:
      return 5;
  }
}

/**
 * `details` with at most `maxRows` of its `calls`, as many of those as keep its JSON within `maxBytes`: calls parked on
 * an approval first, then running, failed, pending, cancelled and the rest ({@link keepRank}). The kept rows stay in call order, each with
 * `at`, its place among all the calls, and `_omittedCalls` counts the others. Details that already fit, or without a
 * `calls` list, are returned as they are. `dropped`: the bytes of the rows left out; of more than `maxRows` calls, only
 * those of the first `maxRows` by rank are measured and counted.
 */
function fitCalls(details: unknown, maxBytes: number, maxRows = Infinity): { details: unknown; dropped: number } {
  const calls = (details as { calls?: unknown } | null | undefined)?.calls;
  if (!Array.isArray(calls)) return { details, dropped: 0 };
  const size = (i: number) => utf8Length(JSON.stringify(calls[i]) ?? "null");
  const sizes = new Map<number, number>();
  if (calls.length <= maxRows) {
    for (let i = 0; i < calls.length; i++) sizes.set(i, size(i));
    const bare = utf8Length(JSON.stringify({ ...(details as object), calls: [] }));
    // One comma between rows.
    const whole = [...sizes.values()].reduce((sum, n) => sum + n + 1, bare);
    if (whole <= maxBytes) return { details, dropped: 0 };
  }
  const status = (i: number) => (calls[i] as { status?: unknown } | null | undefined)?.status;
  const ranked = calls
    .map((_, i) => i)
    .sort((a, b) => keepRank(status(a)) - keepRank(status(b)) || b - a)
    .slice(0, maxRows);
  for (const i of ranked) if (!sizes.has(i)) sizes.set(i, size(i));
  let bytes = utf8Length(JSON.stringify({ ...(details as object), calls: [], _omittedCalls: calls.length }));
  const kept: number[] = [];
  for (const i of ranked) {
    // The row's `at` and comma.
    const n = sizes.get(i)! + `,"at":${i}`.length + 1;
    if (bytes + n > maxBytes) break;
    bytes += n;
    kept.push(i);
  }
  kept.sort((a, b) => a - b);
  const dropped = [...sizes.values()].reduce((sum, n) => sum + n, 0) - kept.reduce((sum, i) => sum + sizes.get(i)!, 0);
  const rows = kept.map(i => ({ ...(calls[i] as object), at: i }));
  return { details: { ...(details as object), calls: rows, _omittedCalls: calls.length - kept.length }, dropped };
}

/**
 * A codemode result's details with `callSummary` added, counting `details.calls` (pi-durable 1.8.0
 * `CodemodeToolDetails`, written with the result); details without a `calls` list are returned as they are. A row keeps
 * its `args`, and its `subject` becomes a line of text (`subjectLine`), the shape the chat's call rows read (spec §7.6).
 * Upstream's `cut` (`codemode.js` L53–56) can end a row's `args` or `error` on half a surrogate pair, which would make
 * `Cut.json` drop the whole details, so lone surrogates in them become U+FFFD.
 */
function withCallSummary(details: unknown): unknown {
  const calls = (details as { calls?: unknown } | null | undefined)?.calls;
  if (!Array.isArray(calls)) return details;
  const rows = calls.map(c => {
    if (c === null || typeof c !== "object" || Array.isArray(c)) return c;
    const { subject, ...row } = c as Record<string, unknown>;
    const line = subjectLine(subject);
    if (line !== "") row.subject = line;
    if ("args" in row) row.args = wellFormed(row.args);
    if ("error" in row) row.error = wellFormed(row.error);
    return row;
  });
  return { ...(details as object), calls: rows, callSummary: callSummary(calls) };
}

/**
 * `text` cut as upstream cuts a details row's arguments (`codemode.js` L53–56 `cut`: 197 units and `...`), except that
 * a cut that would end on the high half of a surrogate pair ends one unit earlier (review Minor 1).
 */
function previewArgs(text: string): string {
  if (text.length <= ARGS_PREVIEW_CHARS) return text;
  let end = ARGS_PREVIEW_CHARS - 3;
  const last = text.charCodeAt(end - 1);
  if (last >= 0xd800 && last <= 0xdbff) end--;
  return `${text.slice(0, end)}...`;
}

/** A nested call's compact JSON arguments, or `""` when they do not serialize. */
function argsJson(args: unknown): string {
  try {
    return JSON.stringify(args, (_, v: unknown) => wellFormed(v)) ?? "";
  } catch {
    return "";
  }
}

/** `s` as `max` units or fewer: cut in the middle (so a path keeps its file name), never through a surrogate pair. */
function middleCut(s: string, max: number): string {
  if (s.length <= max) return s;
  let head = (max - 3) >> 1;
  let tail = s.length - (max - 3 - head);
  if (/[\uD800-\uDBFF]/.test(s.charAt(head - 1))) head--;
  if (/[\uDC00-\uDFFF]/.test(s.charAt(tail))) tail++;
  return `${s.slice(0, head)}...${s.slice(tail)}`;
}

/** The shortest a long string value is cut to before the arguments are cut as text instead. */
const MIN_VALUE_CHARS = 8;

/**
 * A live call's arguments for its row: compact JSON of at most `ARGS_PREVIEW_CHARS`. Longer ones keep their shape and
 * stay JSON, so the row can still read them: every string value over a common length is cut to it (`middleCut`), the
 * longest length that fits. `argsCut` says something was cut. Arguments too large even so (many keys, long lists) are
 * cut as text (`previewArgs`), as upstream cuts a result's rows.
 */
function liveArgs(args: unknown): { args: string; argsCut?: true } {
  const whole = argsJson(args);
  if (whole.length <= ARGS_PREVIEW_CHARS) return { args: whole };
  // Parsed once, so every pass below cuts plain JSON values.
  const value: unknown = JSON.parse(whole);
  let best: string | undefined;
  let low = MIN_VALUE_CHARS;
  let high = ARGS_PREVIEW_CHARS;
  while (low <= high) {
    const max = (low + high) >> 1;
    const text = JSON.stringify(value, (_, v: unknown) => (typeof v === "string" ? middleCut(v, max) : v));
    if (text.length <= ARGS_PREVIEW_CHARS) {
      best = text;
      low = max + 1;
    } else high = max - 1;
  }
  return { args: best ?? previewArgs(whole), argsCut: true };
}

/** Most values of a running nested call's `details` its row carries, and the longest of them. */
const MAX_LIVE_DETAILS = 8;
const LIVE_DETAIL_CHARS = 120;

/**
 * What a running nested call's row says of its `details`: the top-level numbers and short strings, which are all that a
 * tool view's `summary` can name. Nothing when there are none, or once the call is done.
 */
function liveDetails(n: NestedToolSlot): { details?: Record<string, string | number> } {
  const { details } = n;
  if (n.status === "done" || details === null || typeof details !== "object" || Array.isArray(details)) return {};
  const shown: [string, string | number][] = [];
  for (const [key, v] of Object.entries(details as Record<string, unknown>)) {
    if (shown.length === MAX_LIVE_DETAILS) break;
    if (key.startsWith("_") || key.length > LIVE_DETAIL_CHARS) continue;
    if (typeof v === "number") shown.push([key, v]);
    else if (typeof v === "string" && v.length <= LIVE_DETAIL_CHARS) shown.push([key, wellFormed(v) as string]);
  }
  return shown.length === 0 ? {} : { details: Object.fromEntries(shown) };
}

/**
 * Details for a running codemode slot, which reports none (upstream writes `details.calls` only with the result,
 * `CodemodeToolDetails`): its nested calls as upstream's rows (`name`, `args` compact JSON of at most 200 characters
 * with `argsCut` when shortened (`liveArgs`), `status`: `ok`/`error` once done, else the live status, `error`), each with its `taskId` so the chat can tell which
 * one an approval waits on, and what its tool reports while it runs (`liveDetails`); at most `MAX_SLOT_CALLS` of them within `MAX_UI_JSON` ({@link fitCalls}), and
 * `callSummary` counting all of them. `children`: the slot's own nested calls (not their descendants), in task order.
 */
function codemodeDetails(children: readonly NestedToolSlot[]): unknown {
  const rows = children.map(n => ({
    name: n.name,
    ...liveArgs(n.arguments),
    status: n.status === "done" ? (n.summary?.isError ? "error" : "ok") : n.status,
    taskId: String(n.taskId),
    ...(n.summary?.error === undefined ? {} : { error: wellFormed(n.summary.error) }),
    ...liveDetails(n),
  }));
  return fitCalls({ calls: rows, callSummary: callSummary(rows) }, MAX_UI_JSON, MAX_SLOT_CALLS).details;
}

/** `atMs` for message `m`: its `timestamp`, plus how long the response took; nothing for a message without one. */
function sentAt(m: { timestamp?: number; durationMs?: number } | undefined): { atMs?: number } {
  if (m?.timestamp === undefined) return {};
  return { atMs: Math.round(m.timestamp + (m.durationMs ?? 0)) };
}

/** The extension that sent user entry `e` with `sendUserMessage`; undefined for the user's own words. */
function extensionOf(e: EntryRecord): string | undefined {
  const data = e.data as { origin?: unknown; ext?: unknown } | undefined;
  return data?.origin === "extension" && typeof data.ext === "string" ? data.ext : undefined;
}

/** One entry shaped for the feed (or, with other `caps`, the Markdown export); undefined for kinds it does not show. */
export function shapeEntry(e: EntryRecord, caps: ShapeCaps = FEED_CAPS): FeedEntry | undefined {
  const cut = new Cut(caps);
  if (e.kind === EXT_RUN_ENTRY_KIND) return runEntry(e, cut);
  if (e.kind === EXT_RUN_END_KIND) return runEndEntry(e, cut);
  if (e.kind === EXCHANGE_KIND) return exchangeEntry(e, cut);
  if (e.kind === REVIEW_NOTE_KIND) {
    const line = (e.data as { line?: unknown } | undefined)?.line;
    return typeof line === "string" ? { id: String(e.id), role: "note", text: cut.text(line), ...cut.field } : undefined;
  }
  if (e.kind === SCHEDULED_INPUT_KIND || e.kind === SCHEDULED_NOTICE_KIND) {
    const text = scheduledText(e);
    if (text === undefined) return undefined;
    const at = sentAt(e.model?.[0]);
    const reminder = e.kind === SCHEDULED_NOTICE_KIND ? { reminder: true as const } : {};
    const skipped = (e.data as { skipped?: unknown } | null | undefined)?.skipped === true ? { skipped: true as const } : {};
    return { id: String(e.id), role: "user", text: cut.text(text), origin: "scheduled", ...reminder, ...skipped, ...at, ...cut.field };
  }
  const m = e.model?.[0];
  if (!m) return undefined;
  if ((e.kind === UI_ACTION_KIND || e.kind === UI_ERROR_KIND) && m.role === "user") {
    const text = uiTurnText(e);
    if (text === undefined) return undefined;
    const origin = e.kind === UI_ACTION_KIND ? "action" : "error";
    return { id: String(e.id), role: "user", text: cut.text(text), origin, ...sentAt(m), ...cut.field };
  }
  if ((e.kind === USER || e.kind === USER_INPUT) && m.role === "user") {
    // With attachments, the text's path lines name every image, so the image blocks are not marked again.
    const joined = joinText(m.content, e.kind === USER);
    const from = extensionOf(e);
    const sender = from === undefined ? {} : { origin: "extension" as const, ext: cut.id(from) };
    const skill = e.kind === USER_INPUT ? skillOf(e) : undefined;
    const name = e.kind === USER_INPUT ? templateOf(e) : undefined;
    const template = name === undefined ? {} : { template: cut.id(name) };
    if (skill !== undefined) {
      const text = cut.text(afterSkillBlock(joined));
      return { id: String(e.id), role: "user", text, skill: cut.id(skill), ...template, ...sender, ...sentAt(m), ...cut.field };
    }
    const text = cut.text(joined);
    return { id: String(e.id), role: "user", text, ...template, ...sender, ...sentAt(m), ...cut.field };
  }
  if (e.kind === ASSISTANT && m.role === "assistant") {
    const text = cut.text(joinText(m.content as readonly Block[], false));
    const reasoning = joinThinking(m.content as readonly Block[]);
    const thinking = reasoning.thinking === "" ? {} : { thinking: cut.text(reasoning.thinking) };
    const redacted = reasoning.redacted ? { thinkingRedacted: true as const } : {};
    const toolCalls: FeedToolCall[] = [];
    for (const b of m.content) {
      if (b.type !== "toolCall" || toolCalls.length >= MAX_TOOL_CALLS) continue;
      const call = new Cut(caps);
      const args = call.json(b.arguments);
      const id = call.id(b.id);
      const name = call.id(b.name);
      toolCalls.push({ id, name, ...(args === undefined ? {} : { args }), ...call.field });
    }
    const error =
      m.stopReason === "error" ? cut.text(m.errorMessage ?? "error") : m.stopReason === "aborted" ? "stopped" : undefined;
    return {
      id: String(e.id),
      role: "assistant",
      text,
      ...thinking,
      ...redacted,
      toolCalls,
      ...(error === undefined ? {} : { error }),
      // The generation that wrote it: a request's automatic retries share one.
      ...(e.byTaskId === undefined ? {} : { task: String(e.byTaskId) }),
      ...sentAt(m),
      ...cut.field,
    };
  }
  if (e.kind === TOOL_RESULT && m.role === "toolResult") {
    const text = cut.text(joinText(m.content, true));
    const stamp = stampOf(m.details, cut);
    const own = withoutStamp(m.details);
    const codemode = m.toolName === CODEMODE ? withCallSummary(own) : undefined;
    // A codemode result over the cap lists the calls that fit beside the rest of its details.
    const fitted =
      codemode === undefined ? { details: own, dropped: 0 } : fitCalls(listable(codemode, cut), caps.json);
    cut.bytes += fitted.dropped;
    let details = cut.json(fitted.details);
    // Details still over the cap are dropped; a codemode result keeps its call count for the row's summary, and the
    // surfaces its script drew (`renders`, core/a2ui), which the chat shows.
    const summary = (codemode as { callSummary?: unknown } | undefined)?.callSummary;
    const renders = (codemode as { renders?: unknown } | undefined)?.renders;
    const keep = keepVisible(own);
    if (details === undefined && typeof summary === "string") {
      const rows = Array.isArray(renders) ? cut.json({ callSummary: summary, renders, ...keep }) : undefined;
      details = rows ?? { callSummary: summary, ...keep };
    }
    details ??= keep;
    return {
      id: String(e.id),
      role: "toolResult",
      callId: cut.id(m.toolCallId),
      name: cut.id(m.toolName),
      text,
      ...(details === undefined ? {} : { details }),
      isError: m.isError,
      ...stamp,
      ...cut.field,
    };
  }
  return undefined;
}

/**
 * A codemode result's `details` as its `calls` are fitted: without `renders` when the feed cannot carry them even beside
 * no call rows, so that they do not take the rows, the failed ones among them, with them. Counts what it leaves out.
 */
function listable(details: unknown, cut: Cut): unknown {
  const { calls, renders, ...rest } = (details ?? {}) as { calls?: unknown; renders?: unknown };
  if (!Array.isArray(calls) || renders === undefined) return details;
  const probe = new Cut({ text: MAX_UI_TEXT, json: cut.jsonCap });
  if (probe.json({ ...rest, renders, calls: [], _omittedCalls: calls.length }) !== undefined) return details;
  cut.bytes += utf8Length(JSON.stringify(renders) ?? "");
  return { ...rest, calls };
}

/** What is left of details too large for the feed, so that a call that stays in view in the chat still does. */
function keepVisible(details: unknown): { _keepVisible: true } | undefined {
  return (details as { _keepVisible?: unknown } | undefined)?._keepVisible === true ? { _keepVisible: true } : undefined;
}

/**
 * User, assistant, tool-result, question and run-row entries, shaped and capped; other kinds, other roles and stale waiting
 * lines are skipped.
 */
export function shapeEntries(entries: readonly EntryRecord[]): FeedEntry[] {
  const out: FeedEntry[] = [];
  const stale = staleWaiting(entries);
  for (const e of entries) {
    const f = stale.has(e.id) ? undefined : shapeEntry(e);
    if (f) out.push(f);
  }
  return out;
}

/** Stop reasons whose assistant messages Durable leaves out of the model context (`harness/context.js`). */
const EXCLUDED_STOP_REASONS = new Set(["aborted", "error", "deferred"]);

/**
 * Size of the request the conversation's next turn would send, as Pi Durable's `estimateContext(view, [])` computes it
 * (`harness/compaction.js`, used for its compaction thresholds; not exported, so mirrored with pi-ai's
 * `utils/estimate`): the context is the newest head marker (a compaction or reset) followed by the entries from the one
 * it keeps (`head`) on, minus assistant messages that stopped `aborted`, `error` or `deferred` (Durable's `contribute()`
 * drops them); the newest assistant message after the marker with `calculateContextTokens` > 0 gives its usage, plus
 * `estimateMessageTokens` of every message after it; without one, the estimates of every message.
 * Not mirrored: context edits (`omit`/`replace`) and the tool results Durable synthesizes for calls without one, so the
 * value may differ slightly where those occur (PiDroid writes no edits today); reordering tool results normally leaves
 * the sum unchanged.
 * The watch window bounds the input. The value is exact when the newest measured reply and everything after it are in
 * the window (the steady state). It can undercount only while no measured reply is in the window (e.g. right after a
 * compaction whose kept span exceeds the window) and corrects itself at the next measured reply. It is a display value.
 */
function contextTokens(entries: readonly EntryRecord[]): number {
  let marker = -1;
  for (let i = entries.length - 1; i >= 0 && marker < 0; i--) if (entries[i]!.head !== undefined) marker = i;
  let first = 0;
  if (marker >= 0) {
    const keptAt = entries.findIndex(e => e.id === entries[marker]!.head);
    if (keptAt >= 0) first = keptAt;
  }
  const messages: Message[] = [];
  const kept = (e: EntryRecord) => (e.model ?? []).filter(m => m.role !== "assistant" || !EXCLUDED_STOP_REASONS.has(m.stopReason));
  const add = (e: EntryRecord) => messages.push(...kept(e));
  if (marker >= 0) add(entries[marker]!);
  for (let i = first; i < entries.length; i++) if (i !== marker && entries[i]!.head === undefined) add(entries[i]!);
  let measured: Message | undefined;
  for (let i = entries.length - 1; i > marker && measured === undefined; i--) {
    measured = kept(entries[i]!).findLast(m => m.role === "assistant" && !!m.usage && calculateContextTokens(m.usage) > 0);
  }
  const from = measured === undefined ? 0 : messages.lastIndexOf(measured) + 1;
  let tokens = measured?.role === "assistant" ? calculateContextTokens(measured.usage) : 0;
  for (const m of messages.slice(from)) tokens += estimateMessageTokens(m);
  return tokens;
}

/**
 * `pi.agent`'s model (absent: undefined) and level (absent: "off"); `contextTokens`: the conversation's context size
 * (`contextTokens()`).
 */
export function shapeAgent(
  view: { docs: Readonly<Record<string, unknown>>; entries: readonly EntryRecord[] },
  describe: ModelDescriber | undefined,
): FeedAgent | undefined {
  const agent = view.docs["pi.agent"] as
    | { model?: { provider?: unknown; modelId?: unknown }; thinkingLevel?: unknown; cwd?: unknown }
    | undefined;
  const provider = agent?.model?.provider;
  const modelId = agent?.model?.modelId;
  if (typeof provider !== "string" || typeof modelId !== "string") return undefined;
  const info = describe?.(provider, modelId);
  const out: FeedAgent = {
    provider,
    modelId,
    modelName: info?.name ?? modelId,
    thinkingLevel: typeof agent?.thinkingLevel === "string" ? agent.thinkingLevel : "off",
  };
  out.contextTokens = contextTokens(view.entries);
  if (info && Number.isFinite(info.contextWindow)) out.contextWindow = info.contextWindow;
  if (info) out.images = info.images;
  if (typeof agent?.cwd === "string") out.folder = agent.cwd;
  return out;
}

/**
 * The nested calls below tool task `taskId`, transitively, in list order: `pi.live.nestedTools` holds parents before
 * their children, in ascending task ID order (pi-durable 1.8.0 `dist/harness/live.js` `removeNestedSlots`, `nestedSlot`).
 */
function descendants(nested: readonly NestedToolSlot[], taskId: TaskId): NestedToolSlot[] {
  const below = new Set<TaskId>([taskId]);
  const out: NestedToolSlot[] = [];
  for (const n of nested) {
    if (!below.has(n.parentTaskId)) continue;
    below.add(n.taskId);
    out.push(n);
  }
  return out;
}

/** The live state the feed shows: busy, the streaming partial, a retry, the last failure and the tool round. */
export function shapeLive(live: LiveState | undefined): FeedLive {
  const top = new Cut();
  const out: FeedLive = { busy: live?.run !== undefined, slots: [] };
  const partial = live?.generation?.message;
  if (partial) {
    out.streaming = top.text(joinText(partial.content as readonly Block[], false));
    const { thinking } = joinThinking(partial.content as readonly Block[]);
    if (thinking !== "") out.thinking = top.text(thinking);
  }
  const retryAt = live?.generation?.retry?.at;
  if (typeof retryAt === "number" && Number.isFinite(retryAt)) out.retryAt = retryAt;
  const failure = live?.runFailure;
  if (failure) out.failure = top.text(failure.detail ? `${failure.reason}: ${failure.detail}` : failure.reason);
  const nestedTools = live?.nestedTools ?? [];
  for (const s of (live?.tools ?? []).slice(0, MAX_SLOTS)) {
    const cut = new Cut();
    const slot: FeedSlot = { callId: cut.id(s.callId), name: cut.id(s.name), status: cut.id(s.status), nestedTaskIds: [] };
    // Durable's task ID is a number; the broker stores `String(taskId)` (C3).
    if (s.taskId !== undefined) {
      slot.taskId = String(s.taskId);
      slot.nestedTaskIds = descendants(nestedTools, s.taskId)
        .filter(n => n.status !== "done")
        .slice(0, MAX_NESTED_TASKS)
        .map(n => String(n.taskId));
    }
    if (s.output !== undefined) slot.output = cut.text(s.output);
    Object.assign(slot, stampOf(s.details, cut));
    const own = s.details === undefined && s.name === CODEMODE;
    const children = own && s.taskId !== undefined ? nestedTools.filter(n => n.parentTaskId === s.taskId) : [];
    const shown = own ? codemodeDetails(children) : withoutStamp(s.details);
    const details = cut.json(shown) ?? keepVisible(shown);
    if (details !== undefined) slot.details = details;
    out.slots.push({ ...slot, ...cut.field });
  }
  return out;
}

/** A live tool task as the waiting rule reads it: its task ID (as Rust names it, `String(taskId)`) and its status. */
export type LiveTask = { readonly taskId: string; readonly status: string };

/**
 * Whether tool task `task` waits only on the user (plan 2c Task 6, preflight F6; Task 7 reuses it for
 * `isWaitingOnUser`), recursively over its live (not `done`) children, every one of which must wait too:
 * - `sleeping` or `waiting` (parked, pi-durable 1.8.0 `dist/harness/live.d.ts` `SlotProgress.status`): it waits once
 *   its live children do. A tool may start nested calls with `wait: false` and then park on them (README "Parallel
 *   children"; `dist/harness/tool.js` sets the slot `waiting`, and its nested slots stay until it settles), so a
 *   parked call whose nested fetch still runs is working (review I1).
 * - `running`: it also needs at least one live child or to be in `blocked` (a host call of it waits on an approval
 *   card, Rust's `waitingChanged` set); a running task with neither is working, never vacuously parked.
 * - anything else (`pending`, `done`): no.
 * `children` lists a task's nested calls (`parentTaskId`, `NestedToolSlot`), or whatever relation the caller reads.
 */
export function waitsOnUser(
  task: LiveTask,
  children: (taskId: string) => readonly LiveTask[],
  blocked: ReadonlySet<string>,
): boolean {
  const parked = task.status === "sleeping" || task.status === "waiting";
  if (!parked && task.status !== "running") return false;
  const live = children(task.taskId).filter(c => c.status !== "done");
  if (!parked && live.length === 0 && !blocked.has(task.taskId)) return false;
  return live.every(c => waitsOnUser(c, children, blocked));
}

/** `live`'s nested calls by their caller's task ID (`String(parentTaskId)`), from `pi.live.nestedTools`. */
function nestedChildren(live: Readonly<LiveState>): (taskId: string) => readonly LiveTask[] {
  const byParent = new Map<string, LiveTask[]>();
  for (const n of live.nestedTools ?? []) {
    const parent = String(n.parentTaskId);
    const list = byParent.get(parent) ?? [];
    list.push({ taskId: String(n.taskId), status: n.status });
    byParent.set(parent, list);
  }
  return taskId => byParent.get(taskId) ?? [];
}

/**
 * Whether a conversation's run is parked (F11, plan 1d Task 10): its `pi.live` has a run and no generation, every
 * tool slot is `done` or waits only on the user (`waitsOnUser` with `blocked`, plan 2c Task 6: parked with no working
 * nested call, or `running` but waiting on a card or on parked nested calls), and at least one is not `done`
 * (pi-durable `dist/harness/live.d.ts`: a parked slot; a call parked at its `beforeTool` gate is `sleeping`, README
 * "Gates before a tool runs"; a call awaiting a parked nested call keeps running, README "Parallel children"). Nothing
 * in it can go on until a signal (an approval answer) or its sleep comes due. A slot in `rerunning` sleeps only to run
 * its call phase again at once (the `mcp-http` built-in's gate, plan 2e Task 6), so it is not parked.
 */
export function isParked(
  live: Readonly<LiveState> | undefined,
  blocked: ReadonlySet<string> = new Set(),
  rerunning: ReadonlySet<string> = new Set(),
): boolean {
  if (live?.run === undefined || live.generation !== undefined) return false;
  const children = nestedChildren(live);
  let parked = false;
  for (const s of live.tools ?? []) {
    if (s.status === "done") continue;
    // A slot with no task yet (`ToolSlot.taskId` absent before it starts) has no nested calls and no card.
    const taskId = s.taskId === undefined ? "" : String(s.taskId);
    if (rerunning.has(taskId)) return false;
    if (!waitsOnUser({ taskId, status: s.status }, children, blocked)) return false;
    parked = true;
  }
  return parked;
}

const MESSAGE_KINDS = new Set([
  USER,
  USER_INPUT,
  UI_ACTION_KIND,
  UI_ERROR_KIND,
  REVIEW_NOTE_KIND,
  SCHEDULED_INPUT_KIND,
  SCHEDULED_NOTICE_KIND,
  ASSISTANT,
  TOOL_RESULT,
  EXT_RUN_ENTRY_KIND,
  EXT_RUN_END_KIND,
  EXCHANGE_KIND,
]);

/** Whether `e` shapes to a feed entry. */
function isMessage(e: EntryRecord): boolean {
  return MESSAGE_KINDS.has(e.kind) && shapeEntry(e) !== undefined;
}

/**
 * The newest message-kind entry at or before `id` (ruling R2: the `before` Rust compares with what it holds), or
 * `null` when there is none.
 */
async function messageAtOrBefore(conversation: Conversation, id: EntryId): Promise<string | null> {
  let cursor: Cursor | undefined;
  do {
    const page = await conversation.entries({ order: "descending", maxEntryId: id }, 20, cursor, BACKGROUND_CONTEXT);
    for (const e of page.items) if (isMessage(e)) return String(e.id);
    cursor = page.next;
  } while (cursor);
  return null;
}

/** The schedules that have an entry at or after entry `id`. */
async function schedulesFrom(conversation: Conversation, id: EntryId): Promise<Set<string>> {
  const found = new Set<string>();
  let cursor: Cursor | undefined;
  do {
    const page = await conversation.entries({ order: "ascending", minEntryId: id }, 100, cursor, BACKGROUND_CONTEXT);
    for (const e of page.items) {
      const schedule = scheduleOf(e);
      if (schedule !== undefined) found.add(schedule);
    }
    cursor = page.next;
  } while (cursor);
  return found;
}

/**
 * The `limit` newest shaped entries before entry `id`, oldest first, and whether any shaped entry is older still.
 */
export async function entriesBeforeIn(
  conversation: Conversation,
  id: string,
  limit: number,
): Promise<{ entries: FeedEntry[]; more: boolean }> {
  // Entry IDs are integers; the feed carries them as strings.
  const max = entryNumber(id);
  const found: FeedEntry[] = [];
  let cursor: Cursor | undefined;
  // The schedules with an entry newer than the one at hand: found at the first waiting line, then kept up to date.
  let followed: Set<string> | undefined;
  const passed: EntryRecord[] = [];
  scan: do {
    const page = await conversation.entries({ order: "descending", maxEntryId: max }, 100, cursor, BACKGROUND_CONTEXT);
    for (const e of page.items) {
      if (e.id === max) continue;
      if (isWaitingLine(e)) {
        followed ??= await schedulesFrom(conversation, max);
        for (const p of passed.splice(0)) followed.add(scheduleOf(p)!);
        if (followed.has(scheduleOf(e) ?? "")) continue;
      }
      if (scheduleOf(e) !== undefined) passed.push(e);
      const f = shapeEntry(e);
      if (!f) continue;
      found.push(f);
      if (found.length > limit) break scan;
    }
    cursor = page.next;
  } while (cursor);
  const more = found.length > limit;
  return { entries: found.slice(0, limit).reverse(), more };
}

/** `(id, the entry number)`; throws `BadHandle: …` for anything but a decimal safe integer. */
function entryNumber(id: string): EntryId {
  const n = Number(id);
  if (!/^[0-9]+$/.test(id) || !Number.isSafeInteger(n)) throw new Error(`BadHandle: bad entry id ${JSON.stringify(id)}`);
  return n as EntryId;
}

/**
 * The `limit` shaped entries after entry `id`, oldest first, and whether any shaped entry is newer still.
 */
export async function entriesAfterIn(
  conversation: Conversation,
  id: string,
  limit: number,
): Promise<{ entries: FeedEntry[]; more: boolean }> {
  const min = entryNumber(id);
  const found: FeedEntry[] = [];
  let cursor: Cursor | undefined;
  scan: do {
    const page = await conversation.entries({ order: "ascending", minEntryId: min }, 100, cursor, BACKGROUND_CONTEXT);
    for (const e of page.items) {
      if (e.id === min) continue;
      // A waiting line whose schedule has a newer entry is stale.
      if (isWaitingLine(e) && (await schedulesFrom(conversation, (e.id + 1) as EntryId)).has(scheduleOf(e) ?? "")) continue;
      const f = shapeEntry(e);
      if (!f) continue;
      found.push(f);
      if (found.length > limit) break scan;
    }
    cursor = page.next;
  } while (cursor);
  return { entries: found.slice(0, limit), more: found.length > limit };
}

/** The most UTF-16 units of one piece of {@link entryTextIn}. */
export const ENTRY_TEXT_UNITS = 64 * 1024;
/** Nothing cut: the whole of an entry, for reading it. */
const WHOLE_CAPS: ShapeCaps = { text: Number.POSITIVE_INFINITY, json: Number.POSITIVE_INFINITY };

/** The titled parts of entry `entry` that an item of it shows; `callId`: the item is that call's row. */
function parts(entry: FeedEntry, callId: string | undefined): [string, string][] {
  const json = (v: unknown) => (v === undefined ? "" : JSON.stringify(v, null, 2));
  switch (entry.role) {
    case "user":
      return [["Message", entry.text]];
    case "assistant": {
      // A call's row carries the reply's reasoning only when the reply has no row of its own.
      const own = callId === undefined || (entry.text === "" && entry.error === undefined);
      const call = entry.toolCalls.find(c => c.id === callId);
      return [
        ["Reasoning", own ? (entry.thinking ?? "") : ""],
        ["Message", own ? entry.text : ""],
        ["Error", own ? (entry.error ?? "") : ""],
        ["Arguments", json(call?.args)],
      ];
    }
    case "toolResult":
      return [
        ["Output", entry.text],
        ["Details", json(entry.details)],
      ];
    case "note":
      return [["Note", entry.text]];
    case "exchange":
      return [
        ["Question", entry.question],
        ["Answer", answerText(entry) ?? ""],
      ];
    case "run":
      return [["Arguments", entry.args ?? ""]];
    case "runEnd":
      return [];
  }
}

/**
 * A piece of the whole text of the item whose entries are `ids` (a tool row: its call's entry, then its result's), from
 * UTF-16 unit `offset`: at most {@link ENTRY_TEXT_UNITS}, never splitting a surrogate pair; `next` is where the
 * following piece starts. Several parts are each under a plain heading. Unknown entry: `NotFound: …`.
 */
export async function entryTextIn(
  conversation: Conversation,
  ids: readonly string[],
  callId: string | undefined,
  offset: number,
): Promise<{ text: string; next?: number }> {
  const all: [string, string][] = [];
  for (const id of ids) {
    const n = entryNumber(id);
    const page = await conversation.entries({ order: "ascending", minEntryId: n, maxEntryId: n }, 1, undefined, BACKGROUND_CONTEXT);
    const shaped = page.items[0] === undefined ? undefined : shapeEntry(page.items[0], WHOLE_CAPS);
    if (!shaped) throw new Error(`NotFound: no entry ${JSON.stringify(id)}`);
    all.push(...parts(shaped, callId));
  }
  const shown = all.filter(([, text]) => text !== "");
  const whole = shown.length === 1 ? shown[0]![1] : shown.map(([title, text]) => `${title}\n\n${text}`).join("\n\n");
  const from = Number.isSafeInteger(offset) && offset > 0 ? offset : 0;
  let to = Math.min(whole.length, from + ENTRY_TEXT_UNITS);
  const last = whole.charCodeAt(to - 1);
  if (to < whole.length && last >= 0xd800 && last <= 0xdbff) to -= 1;
  return { text: whole.slice(from, to), ...(to < whole.length ? { next: to } : {}) };
}

/** The running feed: its conversation, watch and push; stopped by `stopUiFeed`. */
let feed: { conversation: Conversation; watch: ConversationWatch; push(view: ConversationView): Promise<void> } | undefined;

/** The conversation the feed shows, if any. */
export function feedConversation(): Conversation | undefined {
  return feed?.conversation;
}

/**
 * Starts pushing `conversation`'s view to Rust (stopping the feed of any other conversation first), each push carrying
 * its `conversationId`: `entries` only when the window's shaped entry ids changed since the last
 * push, `live` every time, then a pause of `UI_PUSH_MS`. `window`: Durable's default (newest 50, at most 100) unless
 * given.
 */
export function startUiFeed(conversation: Conversation, window?: ConversationWindow): Promise<void> {
  return switchUiFeed(async () => conversation, window);
}

/**
 * `startUiFeed` on the conversation `pick` resolves (a lookup that may throw: then the feed is unchanged), as one step
 * of the feed's queue: overlapping switches run in call order, each stopping the watch before it starts its own.
 */
export function switchUiFeed(pick: () => Promise<Conversation>, window?: ConversationWindow): Promise<void> {
  return serial(async () => {
    const conversation = await pick();
    await stopFeed();
    await runFeed(conversation, window);
  });
}

/**
 * Feed switches, one at a time: overlapping selections (a double tap, a route and a tap) would otherwise each stop
 * the old watch and start their own, leaving a watch nobody stops.
 */
let queue: Promise<unknown> = Promise.resolve();

function serial<T>(f: () => Promise<T>): Promise<T> {
  const run = queue.then(f, f);
  queue = run.catch(() => {});
  return run;
}

async function runFeed(conversation: Conversation, window?: ConversationWindow): Promise<void> {
  const watch = await conversation.watch(BACKGROUND_CONTEXT, window);
  const conversationId = String(conversation.id);
  // Shaped entries by id: entries never change once committed, so each is shaped (and capped) once.
  let cache = new Map<EntryId, FeedEntry | null>();
  let lastIds: string | undefined;
  let before: string | null = null;
  /** Pushes `view`: its entries only when their ids changed since the last push. Never throws. */
  const pushView = async (view: ConversationView): Promise<void> => {
    try {
      const next = new Map<EntryId, FeedEntry | null>();
      const entries: FeedEntry[] = [];
      const stale = staleWaiting(view.entries);
      for (const e of view.entries) {
        let f = cache.get(e.id);
        if (f === undefined) f = shapeEntry(e) ?? null;
        next.set(e.id, f);
        if (f && !stale.has(e.id)) entries.push(f);
      }
      cache = next;
      const ids = entries.map(e => e.id).join("\n");
      const changed = ids !== lastIds;
      if (changed) before = view.before === undefined ? null : await messageAtOrBefore(conversation, view.before);
      const live = shapeLive(view.docs["pi.live"] as LiveState | undefined);
      const agent = shapeAgent(view, describer);
      if (agent) live.agent = agent;
      const sends = await sendsOf?.(conversation, live.busy, view.docs["pi.inbox"]);
      if (sends?.length) live.waiting = sends.map(shapeSend);
      const entriesPart = changed ? { entries, ...(stale.size ? { stale: [...stale].map(String) } : {}) } : {};
      await hostCall("ui_conversation", { conversationId, before, ...entriesPart, live });
      if (changed) lastIds = ids;
    } catch {
      // Rust refused, or the runtime is closing: the next commit pushes again.
    }
  };
  // One at a time (the watch's and a refresh), so an older view never lands last.
  let pushing: Promise<void> = Promise.resolve();
  const push = (view: ConversationView): Promise<void> => (pushing = pushing.then(() => pushView(view)));
  feed = { conversation, watch, push };
  // The watch calls its listener for later commits only: the current view goes first.
  await push(watch.value);
  watch.start(async call => {
    // A throw would end the watch with `listener_error`; `push` never throws.
    try {
      if (call.kind === "value") await push(call.value);
      await new Promise(resolve => setTimeout(resolve, UI_PUSH_MS));
    } catch {
      // Keep the watch alive.
    }
  });
}

/** Pushes conversation `id`'s view again if it is the one shown: for a change its watch does not report. */
export async function refreshUiFeed(id: string): Promise<void> {
  const current = feed;
  if (current && String(current.conversation.id) === id) await current.push(current.watch.value);
}

/** The composer's sends not yet in a conversation's transcript (src/composer-sends.ts), set at boot. */
let sendsOf: ((conversation: Conversation, busy: boolean, inbox: unknown) => Promise<PendingSend[]>) | undefined;

export function setPendingSends(f: typeof sendsOf): void {
  sendsOf = f;
}

/** Characters of a waiting message's text the feed carries: the full text goes back to the composer on withdrawal. */
const MAX_WAITING_PREVIEW = 4000;

function shapeSend(s: PendingSend): FeedSend {
  const cut = s.text.length > MAX_WAITING_PREVIEW;
  return {
    id: s.id,
    state: s.state,
    text: cut ? `${s.text.slice(0, MAX_WAITING_PREVIEW)}…` : s.text,
    attachments: s.attachments.map(path => path.slice(path.lastIndexOf("/") + 1)),
    ...(s.skill === undefined ? {} : { skill: s.skill }),
    ...(s.template === undefined ? {} : { template: s.template }),
  };
}

/** Stops the feed's watch, if any: no push follows. */
export function stopUiFeed(): Promise<void> {
  return serial(stopFeed);
}

async function stopFeed(): Promise<void> {
  const running = feed;
  feed = undefined;
  if (running) await running.watch.stop();
}
