// The Markdown export of a conversation (plan 2f Task 4; spec "Markdown export"): every raw Durable entry, paged
// ascending (pi-durable 1.8.0 `dist/harness/types.d.ts` L897 `Conversation.entries`; README L784: compaction never
// changes the raw history), shaped by the feed's own reading (`ui-feed.ts` `shapeEntry`) with the export's caps, and
// written as one GitHub-flavored Markdown string. Rust re-checks the size, stages the file and Android saves or shares
// it (Task 5). Runtime glue like `entriesBefore`, not an extension.
//
// Upstream has no Markdown export: pi-coding-agent 1.8.0 `/export` writes HTML or JSONL (`docs/sessions.md` L74,
// `docs/slash-commands.md` L37–42). This follows its HTML export's choices for what it includes
// (`dist/core/export-html/template.js`): thinking blocks shown, as `<details>` here (L1363–1366, thinking expanded by
// default L1946), tool outputs collapsed (L1947 `toolOutputsExpanded = false`), and a compaction as a collapsed summary
// where it sits (L1426–1430). PiDroid's own choices (spec Decision 6, plan Decisions 6 and 16): tool outputs capped at
// 16 KiB, generated UI and skill bodies left out, images as names, and the one-line tool summary of the app's fallback
// tool row (`ui/lib/conversation/overlay.dart` L90–107 `argsSummary`, `tool_view.dart` L55–62 `oneLine`).
import type { EntryRecord } from "@earendil-works/pi-durable";
import { Cut, joinText, shapeEntry, utf8Length } from "./ui-feed.ts";
import type { FeedEntry, ShapeCaps } from "./ui-feed.ts";
import { codeSpan, longestRun } from "./markdown.ts";

export { codeSpan };

/** Longest export, in UTF-8 bytes; past it the export stops (Rust re-checks it). */
export const MAX_EXPORT_BYTES = 8 * 1024 * 1024;
/** Longest exported tool output, in UTF-8 bytes; the rest is counted in `[… <n> bytes not exported]`. */
export const MAX_TOOL_OUTPUT_BYTES = 16 * 1024;
/** Entries read per `Conversation.entries` page. */
export const EXPORT_PAGE = 100;
/** `shapeEntry`'s caps for the export: no text field is cut below the export's own limit. */
export const EXPORT_CAPS: ShapeCaps = { text: MAX_EXPORT_BYTES, json: 64 * 1024 };

/** `exportedAt`: the phone's local time as `yyyy-mm-dd hh:mm` (from Dart, plan Decision 7). */
export type ExportMeta = { title: string; modelId: string; exportedAt: string };

const LIMIT_ERROR = "LimitExceeded: the conversation is over 8 MiB as Markdown";
/** The fallback tool row's longest summary, in UTF-16 units (`tool_view.dart` `maxSummary`). */
const MAX_SUMMARY = 120;
const RENDER_UI = "render_ui";
const USER_INPUT = "pidroid.user-input";
/** pi-durable 1.8.0 `CompactionEntry.kind` (`dist/entries.js` L30). */
const COMPACTION = "pi.compaction";
/** How Durable wraps a compaction summary (pi-durable 1.8.0 `dist/harness/compaction.js` L12–13, L392). */
const SUMMARY_PREFIX = "The conversation history before this point was compacted into the following summary:\n\n<summary>\n";
const SUMMARY_SUFFIX = "\n</summary>";

/**
 * `text` on one line (whitespace runs become one space, trimmed), cut to 120 characters ending `…`, never splitting a
 * surrogate pair: `tool_view.dart` L55–62 `oneLine`.
 */
function oneLine(text: string): string {
  const t = text.replace(/\s+/g, " ").trim();
  if (t.length <= MAX_SUMMARY) return t;
  let cut = t.slice(0, MAX_SUMMARY - 1);
  const last = cut.charCodeAt(cut.length - 1);
  if (last >= 0xd800 && last <= 0xdbff) cut = cut.slice(0, -1);
  return `${cut}…`;
}

function json(v: unknown): string {
  try {
    return JSON.stringify(v) ?? "";
  } catch {
    return "";
  }
}

/**
 * The fallback tool row's one-line summary of a call's arguments (`overlay.dart` L90–107 `argsSummary`): the
 * `key: value` pairs of a top-level object joined by `, ` (strings as they are, other values as JSON), or the JSON
 * itself when it is not an object; `""` for none. Then {@link oneLine}.
 */
export function toolSummary(args: unknown): string {
  if (args === undefined) return "";
  const text =
    args !== null && typeof args === "object" && !Array.isArray(args)
      ? Object.entries(args)
          .map(([k, v]) => `${k}: ${typeof v === "string" ? v : json(v)}`)
          .join(", ")
      : json(args);
  return oneLine(text);
}

/**
 * `content` in a `~~~` code fence one longer than its longest run of `~` (at least 3), so no line of it can close the
 * fence (CommonMark 0.31 §4.5: the closing fence is at least as long as the opening one).
 */
export function fenced(content: string): string {
  const fence = "~".repeat(Math.max(3, longestRun(content, "~") + 1));
  if (content === "") return `${fence}\n${fence}`;
  return `${fence}\n${content}${content.endsWith("\n") ? "" : "\n"}${fence}`;
}

/**
 * Runtime or file text inside a line of the export's own Markdown (the title, the model, a label, an error): on one
 * line, with the characters that could start inline markup backslash-escaped (CommonMark §2.4): `\`, backticks, `*`,
 * `<`, `[`, `]`, `~`, `_` not inside a word, and `&` before an entity.
 */
function inline(text: string): string {
  return text
    .replace(/\s+/g, " ")
    .trim()
    .replace(/[\\`*<[\]~]|(?<![A-Za-z0-9])_|_(?![A-Za-z0-9])|&(?=#?[A-Za-z0-9]+;)/g, c => `\\${c}`);
}

/** A line of plain text on its own: {@link inline}, and nothing at its start makes it a heading, a quote or a list. */
function plainLine(text: string): string {
  return inline(text).replace(/^(\d{0,9})([#>+\-.)=|])/, "$1\\$2");
}

/**
 * Runtime text that is not Markdown (an answer's value), shown as written: each line {@link plainLine}, also where it
 * would underline the line above it into a setext heading (CommonMark §4.3), with hard breaks (§6.7) between the lines
 * of a paragraph.
 */
function plainText(text: string): string {
  return text
    .split(/\r\n?|\n/)
    .map(plainLine)
    .join("\n")
    .replace(/(?<=[^\n])\n(?=[^\n])/g, "\\\n")
    .replace(/^\n+|\n+$/g, "");
}

/** A heading's text: {@link inline}, with a trailing run of `#` escaped so it is not read as a closing sequence. */
function headingText(text: string): string {
  return inline(text).replace(/#+$/, m => m.replace(/#/g, "\\#"));
}

/**
 * Block names whose tag starts a CommonMark HTML block (0.31 §4.6 condition 6); `details` and `summary` among them.
 */
const HTML_BLOCK_NAMES =
  "address|article|aside|base|basefont|blockquote|body|caption|center|col|colgroup|dd|details|dialog|dir|div|dl|dt|" +
  "fieldset|figcaption|figure|footer|form|frame|frameset|h1|h2|h3|h4|h5|h6|head|header|hr|html|iframe|legend|li|link|" +
  "main|menu|menuitem|nav|noframes|ol|optgroup|option|p|param|search|section|summary|table|tbody|td|tfoot|th|thead|" +
  "title|tr|track|ul";
/**
 * A line (up to 3 spaces of indent, also after list markers or `>`) that starts a CommonMark HTML block by
 * conditions 1–6 (§4.6): `<pre`, `<script`,
 * `<style`, `<textarea`; `<!--`; `<?`; `<!` and a letter; `<![CDATA[`; or an open or close tag of a block name. Such a
 * block runs to its end condition, which runtime text may never reach (an aborted reply): it would make the rest of the
 * export raw HTML, and a `</details>` or `<details>` line would end or open a collapsed block. Condition 7 blocks
 * cannot interrupt a paragraph and end at a blank line, which the export puts after every block.
 */
const HTML_BLOCK_START = new RegExp(
  `^(${"(?: {0,3}(?:(?:[-*+]|\\d{1,9}[.)]) {1,4}|> ?))*"} {0,3})(<(?:(?:pre|script|style|textarea)(?:[\\s>]|$)|!--|\\?|![A-Za-z]|!\\[CDATA\\[|\\/?(?:${HTML_BLOCK_NAMES})(?:[\\s>]|\\/>|$)))`,
  "i",
);

/**
 * A fence opening line (CommonMark 0.31 §4.5): 3 or more backticks or tildes, after up to 3 spaces of indent (group 2)
 * or after one or more list markers, each with 1–4 spaces after it (group 1, §5.2: the item's content starts after
 * them); group 3 the fence, group 4 the info string.
 */
const FENCE_OPEN = /^(?:((?: {0,3}(?:[-*+]|\d{1,9}[.)]) {1,4})+)|( {0,3}))(`{3,}|~{3,})(.*)$/;

/** The indent, quote markers and list markers that can stand before a block on its line (CommonMark §5). */
const CONTAINERS = "(?:[\\s>]|(?:[-*+]|\\d{1,9}[.)])\\s)*";
/** An ATX heading (CommonMark §4.2), or a line that makes a setext heading of the one above it (§4.3). */
const HEADING = new RegExp(`^(${CONTAINERS})(#{1,6}(?:\\s|$)|(?:=+|-+)\\s*$)`);
/** The `<` of an HTML heading tag not yet escaped. */
const HTML_HEADING = /(?<!\\)<(?=\/?h[1-6](?:[\s/>]|$))/gi;

/**
 * Runtime text (Markdown as the transcript shows it) made safe to place inside the export, in one pass over its lines:
 * - a code fence left open at its end is closed, at its opening fence's indent, so a reply cut off inside a code block
 *   (an aborted turn) cannot swallow the rest of the export (CommonMark 0.31 §4.5). A fence on a list item's marker
 *   line (`- ```` , `1. ```bash`) belongs to the item: its content offset is the width of the markers, its closing
 *   line is indented by that offset plus up to 3 spaces, and a non-blank line indented less ends the item and so the
 *   fence (§5.2); the closer written at the end is indented by the offset, which keeps it inside the item. A fence
 *   inside a list item's later lines (`1. Step:` then `   ```sh`) has offset 0 and its own indent (0–3 spaces).
 * - outside fences, a line that would start an HTML block ({@link HTML_BLOCK_START}, also after list markers or `>`)
 *   gets its `<` backslash-escaped, so it shows as text (§2.4) and cannot open a block that never ends or close the
 *   export's own `<details>`.
 * - with `headings` false, outside fences, nothing makes a heading: {@link HEADING} and {@link HTML_HEADING} are
 *   escaped, so the text cannot pass for one of the export's own speaker headings.
 * Conservative where this tracker does not model the container (a fence inside a blockquote, or indented 4 or more
 * spaces under an item): such a line is not taken as a fence, so no closer is appended for it. A missing closer only
 * leaves the aborted reply's own tail as code; a wrong closer would open a code block that swallows the rest of the file.
 */
function safeMarkdown(text: string, { headings = true } = {}): string {
  let open: { ch: string; n: number; offset: number; indent: string } | undefined;
  const lines = text.split("\n").map(line => {
    if (open !== undefined) {
      const lead = /^ */.exec(line)![0].length;
      if (line.trim() === "" || lead >= open.offset) {
        const rest = line.slice(open.offset);
        const close = /^ {0,3}(`{3,}|~{3,}) *$/.exec(rest);
        if (close && close[1]![0] === open.ch && close[1]!.length >= open.n) open = undefined;
        return line;
      }
      // A non-blank line indented less than the item's content ends the item, and the fence with it.
      open = undefined;
    }
    const m = FENCE_OPEN.exec(line);
    if (m && !(m[3]![0] === "`" && m[4]!.includes("`"))) {
      const markers = m[1];
      open =
        markers === undefined
          ? { ch: m[3]![0]!, n: m[3]!.length, offset: 0, indent: m[2]! }
          : { ch: m[3]![0]!, n: m[3]!.length, offset: markers.length, indent: " ".repeat(markers.length) };
      return line;
    }
    const safe = line.replace(HTML_BLOCK_START, (_, prefix: string, tag: string) => `${prefix}\\${tag}`);
    if (headings) return safe;
    return safe.replace(HEADING, "$1\\$2").replace(HTML_HEADING, "\\<");
  });
  const out = lines.join("\n");
  return open === undefined ? out : `${out}\n${open.indent}${open.ch.repeat(open.n)}`;
}

/**
 * A question's Markdown, without headings and inside a blockquote (CommonMark §5.1), which also holds whatever
 * {@link safeMarkdown}'s line tracking does not model.
 */
function quoted(question: string): string {
  return safeMarkdown(question.replace(/\r\n?/g, "\n"), { headings: false })
    .split("\n")
    .map(line => (line === "" ? ">" : `> ${line}`))
    .join("\n");
}

/** A collapsed `<details>` block with `summary` and Markdown `body`. */
function details(summary: string, body: string): string {
  return `<details><summary>${summary}</summary>\n\n${body}\n\n</details>`;
}

/** The file name of a VFS path (its last segment), on one line. */
function baseName(p: string): string {
  return p.slice(p.lastIndexOf("/") + 1).replace(/[\r\n]+/g, " ");
}

/** A tool output cut to {@link MAX_TOOL_OUTPUT_BYTES}, then `[… <n> bytes not exported]`. */
function toolOutput(shown: FeedEntry & { role: "toolResult" }, e: EntryRecord): string {
  const kept = new Cut().text(shown.text, MAX_TOOL_OUTPUT_BYTES);
  if (kept.length === shown.text.length) return kept;
  // Count from the whole output, not from the shaped text, which `EXPORT_CAPS` may already have cut.
  const m = e.model?.[0];
  const whole = m?.role === "toolResult" ? utf8Length(joinText(m.content, true)) : utf8Length(shown.text);
  return `${kept}\n[… ${whole - utf8Length(kept)} bytes not exported]`;
}

/** The summary text of a compaction entry (Durable's wrapping removed), or undefined for another shape. */
function compactionSummary(e: EntryRecord): string | undefined {
  const m = e.model?.[0];
  if (m?.role !== "user") return undefined;
  let text = joinText(m.content, true);
  if (text.startsWith(SUMMARY_PREFIX) && text.endsWith(SUMMARY_SUFFIX)) {
    text = text.slice(SUMMARY_PREFIX.length, text.length - SUMMARY_SUFFIX.length);
  }
  return new Cut(EXPORT_CAPS).text(text.trim());
}

/** The paths of a `pidroid.user-input` entry's `data.attachments`. */
function attachmentsOf(e: EntryRecord): string[] {
  const list = (e.data as { attachments?: unknown } | null | undefined)?.attachments;
  return Array.isArray(list) ? list.filter((p): p is string => typeof p === "string") : [];
}

/** Writes the export, counting its UTF-8 bytes and refusing it past {@link MAX_EXPORT_BYTES}. */
class Writer {
  private parts: string[] = [];
  private bytes = 0;
  private role: string | undefined;
  private afterHeading = false;
  /** The current assistant turn's tool call lines whose results have not come yet, in call order. */
  private calls: { id: string; line: string }[] = [];
  /** The questions asked while those calls ran, with their answers: written after the calls, so that these keep their results. */
  private exchanges: (FeedEntry & { role: "exchange" })[] = [];

  constructor(meta: ExportMeta) {
    const title = meta.title.trim() === "" ? "Conversation" : meta.title;
    this.put(`# ${headingText(title)}\n\nExported from PiDroid on ${inline(meta.exportedAt)}. Model: ${inline(meta.modelId)}.\n`);
  }

  private put(s: string): void {
    this.parts.push(s);
    this.bytes += utf8Length(s);
    if (this.bytes > MAX_EXPORT_BYTES) throw new Error(LIMIT_ERROR);
  }

  /** One block, after a blank line (or right under a heading). */
  private block(s: string): void {
    this.put(`${this.afterHeading ? "" : "\n"}${s}\n`);
    this.afterHeading = false;
  }

  /** `## You` / `## PiDroid` when the role changes (`always` for a heading that repeats). */
  private heading(role: string, always = false): void {
    if (this.role === role && !always) return;
    this.role = role;
    this.put(`\n## ${role}\n`);
    this.afterHeading = true;
  }

  /** The tool call lines still waiting for a result, in call order, then the questions held for them. */
  private flushCalls(): void {
    const calls = this.calls;
    this.calls = [];
    for (const c of calls) this.block(c.line);
    this.flushExchanges();
  }

  /** The held questions and answers, once no call waits for its result. */
  private flushExchanges(): void {
    if (this.calls.length > 0) return;
    const exchanges = this.exchanges;
    this.exchanges = [];
    for (const { asker, question, answer } of exchanges) {
      this.heading("PiDroid");
      if (asker !== undefined) this.block(`*${inline(asker)} asks:*`);
      this.block(quoted(question));
      if (answer === undefined) {
        this.block("*You dismissed the question.*");
        continue;
      }
      this.heading("You");
      for (const { label, value } of answer.fields) {
        this.block(label === undefined ? plainText(value) : `**${inline(label)}:** ${plainText(value)}`);
      }
      if (answer.button !== undefined) this.block(plainLine(answer.button));
    }
  }

  entry(e: EntryRecord): void {
    if (e.kind === COMPACTION) {
      const summary = compactionSummary(e);
      if (summary === undefined) return;
      this.flushCalls();
      this.block(details("Summary of earlier turns", safeMarkdown(summary)));
      return;
    }
    const f = shapeEntry(e, EXPORT_CAPS);
    if (!f) return;
    if (f.role === "user") {
      this.flushCalls();
      // Each scheduled entry is a separate event, so it gets its own heading.
      if (f.origin === "scheduled") this.heading("You (scheduled)", true);
      else if (f.origin === "extension") this.heading(`You (via ${inline(f.ext ?? "")})`);
      else this.heading("You");
      if (f.text !== "") this.block(safeMarkdown(f.text));
      const labels: string[] = [];
      if (f.template !== undefined) labels.push(`*Prompt: ${inline(f.template)}*`);
      if (f.skill !== undefined) labels.push(`*Skill: ${inline(f.skill)}*`);
      const files = e.kind === USER_INPUT ? attachmentsOf(e) : [];
      if (files.length > 0) labels.push(`Attachments: ${files.map(p => codeSpan(baseName(p))).join(", ")}`);
      if (labels.length > 0) this.block(labels.join(" · "));
      return;
    }
    // The export says what ran, not how it ended.
    if (f.role === "runEnd") return;
    if (f.role === "note") return;
    if (f.role === "exchange") {
      this.exchanges.push(f);
      this.flushExchanges();
      return;
    }
    if (f.role === "run") {
      // An extension run's row: what ran, never what the extension did (that is not in the transcript).
      this.flushCalls();
      const what = f.command === undefined ? `action ${codeSpan(oneLine(f.action ?? ""))}` : codeSpan(oneLine(`/${f.command} ${f.args ?? ""}`.trim()));
      this.block(`*Ran ${what} · ${inline(f.ext)}*`);
      return;
    }
    if (f.role === "assistant") {
      this.flushCalls();
      this.heading("PiDroid");
      if (f.thinking !== undefined) this.block(details("Thinking", safeMarkdown(f.thinking)));
      if (f.thinkingRedacted) this.block("*Thinking redacted*");
      if (f.text !== "") this.block(safeMarkdown(f.text));
      const m = e.model?.[0];
      const stop = m?.role === "assistant" ? m.stopReason : undefined;
      if (stop === "aborted") this.block("*Stopped*");
      else if (stop === "error") this.block(`*Error: ${inline(f.error || "error") || "error"}*`);
      for (const c of f.toolCalls) {
        const summary = toolSummary(c.args);
        const line = `**Tool ${codeSpan(oneLine(c.name))}**${summary === "" ? "" : ` ${codeSpan(summary)}`}`;
        this.calls.push({ id: c.id, line });
      }
      return;
    }
    // A tool result: under its call's line, which waits for it; otherwise on its own. Call lines thus follow the order
    // of their results: when results come out of call order, a call is written with its result, after the calls whose
    // results came first; calls with no result yet are written, in call order, when the next turn or compaction comes.
    this.heading("PiDroid");
    const result =
      f.name === RENDER_UI && !f.isError
        ? "\n*Generated UI (not exported)*"
        : details(f.isError ? "Error" : "Result", fenced(toolOutput(f, e)));
    const at = this.calls.findIndex(c => c.id === f.callId);
    if (at < 0) {
      this.block(result.replace(/^\n/, ""));
      return;
    }
    const [call] = this.calls.splice(at, 1);
    this.block(`${call!.line}\n${result}`);
    this.flushExchanges();
  }

  finish(): string {
    this.flushCalls();
    return this.parts.join("");
  }
}

/**
 * The conversation as Markdown (spec "Markdown export → Format"): `page` is `Conversation.entries` in ascending order
 * (Durable's `Page`: `items`, and `next` while more remain), asked `EXPORT_PAGE` entries at a time. Throws
 * `LimitExceeded: the conversation is over 8 MiB as Markdown` as soon as the text passes `MAX_EXPORT_BYTES`, asking for
 * no further page.
 */
export async function exportPages<C>(
  meta: ExportMeta,
  page: (limit: number, cursor: C | undefined) => Promise<{ items: readonly EntryRecord[]; next?: C }>,
): Promise<string> {
  const w = new Writer(meta);
  let cursor: C | undefined;
  do {
    const p = await page(EXPORT_PAGE, cursor);
    for (const e of p.items) w.entry(e);
    cursor = p.next;
  } while (cursor !== undefined);
  return w.finish();
}
