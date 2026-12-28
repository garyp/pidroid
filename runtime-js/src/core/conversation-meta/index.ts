// The `conversation-meta` core module (plan 1d Task 10): the conversation list (id, title, created and updated times,
// pinned, own folder) in one Pi Durable session document, `pidroid.conversations`.
//
// Upstream pattern (pi-durable 1.6.1 README "Your Own State" and "Busy Conversations"; `dist/harness/types.d.ts`
// `HarnessOptions.conversationCreated`, `Conversation.admit`; `dist/types.d.ts` `watchDoc`; `test/examples/
// 34-submit-in-commit.ts`):
// - rows are registered by `conversationCreated`, which Durable runs in every commit that creates or forks a
//   conversation (`createConversation()`, `fork()`, a tool's raw `tx.createConversation()`); task-owned (subagent)
//   conversations are left out, and so is root (a hidden system conversation that PiDroid never creates, owner
//   2026-11-28; the adapter refuses storage that has it). The first `createConversation()` makes the document;
// - a submission's title and `updatedMs` are written by `touch` in the same commit as its admission (the harness
//   adapter's `submit`: `harness.commit(tx => { touch(...); return conversation.admit(tx, draft) })`), so after a
//   crash the list never disagrees with the transcript;
// - `watchConversations` pushes the list to Rust (`ui_conversations`) from a `harness.watchDoc` listener, as
//   `ui-feed.ts` does for the transcript.
//
// Custom: Durable's `ConversationRecord` has no title or other metadata (`dist/types.d.ts`), so the list is our own
// document. Titles are the first line of the first user text (1d-R4); Rust strips card-unsafe characters again and
// caps every row (F14).
import { ROOT_CONVERSATION_ID, defineDoc, defineExtension } from "@earendil-works/pi-durable";
import type { ConversationRecord, DocumentWatch, Harness, Tx } from "@earendil-works/pi-durable";
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import { hostCall } from "../../host.ts";

export type ConversationMeta = {
  id: string;
  title: string;
  createdMs: number;
  updatedMs: number;
  pinned: boolean;
  /**
   * The conversation's own folder (`conversation-folder.ts`), kept while it works elsewhere; none for one that started
   * in another. Not pushed with the list.
   */
  folder?: string;
};
export type Conversations = { items: ConversationMeta[] };

/** The title of a conversation with no user text yet. */
export const DEFAULT_TITLE = "New conversation";
/** Most rows; past it the oldest unpinned row (by `updatedMs`) is dropped (the conversation itself stays). */
export const MAX_CONVERSATIONS = 500;
/** A title made from user text: at most this many characters (code points), `…` included. */
export const TITLE_CHARS = 60;
/** Longest title, in UTF-8 bytes (Rust's `MAX_TITLE_BYTES`). */
export const MAX_TITLE_BYTES = 200;
/** How long the list listener waits after each push; the watch folds commits meanwhile. */
const PUSH_MS = 100;

/** The list. A session document: one per Harness, not copied by forks. */
export const ConversationsDoc = defineDoc<Conversations>({
  kind: "pidroid.conversations",
  version: 1,
  scope: "session",
  initial: () => ({ items: [] }),
  // A full base every 64 changes bounds replay (pi-durable README "Your Own State").
  checkpointWhen: (_value, _ops, info) => info.deltasSinceBase >= 64,
});

/** No tools, hooks or sections: the list is kept by the Harness options and the adapter's `submit`. */
export const ConversationMetaExtension = defineExtension({ name: "conversation-meta", tools: [] });

/** Control (`Cc`), format (`Cf`), lone surrogate (`Cs`) and line/paragraph separator characters: what Rust's `card_unsafe` strips. */
const UNSAFE = /[\p{Cc}\p{Cf}\p{Cs}\p{Zl}\p{Zp}]/gu;
/** How much of a user text the title reads (UTF-16 units). */
const HEAD_UNITS = 1024;
const LINE_BREAK = /\r\n|[\n\r\u2028\u2029\u0085\v\f]/;

/** The first `n` code points of `s`. */
function codePoints(s: string, n: number): string[] {
  const out: string[] = [];
  for (const c of s) {
    if (out.length >= n) break;
    out.push(c);
  }
  return out;
}

/**
 * The title for the first user text: its first non-blank line, card-unsafe characters removed, trimmed and cut to
 * `TITLE_CHARS` characters with `…` when cut; `DEFAULT_TITLE` when there is no such text. Reads at most a bounded
 * prefix of `text` (it may be megabytes).
 */
export function titleFromText(text: string): string {
  // Leading blank lines are skipped.
  const start = text.search(/\S/u);
  if (start < 0) return DEFAULT_TITLE;
  const head = text.slice(start, start + HEAD_UNITS);
  const br = LINE_BREAK.exec(head);
  const line = br ? head.slice(0, br.index) : head;
  // The first line goes on past what was read.
  const longer = !br && start + head.length < text.length;
  const clean = line.replace(UNSAFE, "").trim();
  if (clean === "") return DEFAULT_TITLE;
  const chars = codePoints(clean, TITLE_CHARS + 1);
  if (chars.length <= TITLE_CHARS && !longer) return chars.join("");
  return chars.slice(0, TITLE_CHARS - 1).join("").trimEnd() + "…";
}

/** A title the user gave (Rename): card-unsafe characters removed, trimmed, cut to `MAX_TITLE_BYTES` bytes. */
export function cleanTitle(title: string): string {
  const clean = title.slice(0, 4 * MAX_TITLE_BYTES).replace(UNSAFE, " ").replace(/\s+/gu, " ").trim();
  let bytes = 0;
  let out = "";
  for (const c of clean) {
    const n = c.codePointAt(0)! < 0x80 ? 1 : c.codePointAt(0)! < 0x800 ? 2 : c.codePointAt(0)! < 0x10000 ? 3 : 4;
    if (bytes + n > MAX_TITLE_BYTES) break;
    bytes += n;
    out += c;
  }
  return out.trimEnd();
}

/** Drops rows past `MAX_CONVERSATIONS`: the oldest unpinned first, then the oldest pinned. */
function trim(items: ConversationMeta[]): void {
  while (items.length > MAX_CONVERSATIONS) {
    let victim = -1;
    for (let i = 0; i < items.length; i++) {
      const it = items[i]!;
      const best = victim < 0 ? undefined : items[victim]!;
      if (
        best === undefined ||
        (best.pinned && !it.pinned) ||
        (best.pinned === it.pinned && it.updatedMs < best.updatedMs)
      ) {
        victim = i;
      }
    }
    items.splice(victim, 1);
  }
}

/**
 * Adds the row of conversation `id` (unless listed), as just created at `now`, and returns it; `undefined` when the
 * cap drops it at once (every other row is pinned).
 */
function addRow(items: ConversationMeta[], id: string, now: number): ConversationMeta | undefined {
  const found = items.find(it => it.id === id);
  if (found) return found;
  items.push({ id, title: DEFAULT_TITLE, createdMs: now, updatedMs: now, pinned: false });
  trim(items);
  return items.find(it => it.id === id);
}

/**
 * `HarnessOptions.conversationCreated`: lists every conversation the Harness creates or forks, except task-owned
 * (subagent) ones and root (never created by PiDroid; skipped all the same). Writes only the session document
 * (table reads would throw `ReadAfterWrite`).
 */
export async function conversationCreated(tx: Tx, record: ConversationRecord): Promise<void> {
  if (record.owner !== undefined || record.id === ROOT_CONVERSATION_ID) return;
  const doc = await tx.doc(ConversationsDoc);
  addRow(doc.items as ConversationMeta[], String(record.id), Date.now());
}

/** In the commit that creates conversation `id`: records its own `folder`. */
export async function setOwnFolder(tx: Tx, id: string, folder: string): Promise<void> {
  const doc = await tx.doc(ConversationsDoc);
  const row = addRow(doc.items as ConversationMeta[], id, Date.now());
  if (row) row.folder = folder;
}

/**
 * In the commit that admits user input `text` to conversation `id`: sets the title from the text while the row still
 * has the default one (the first submission with text), and `updatedMs`. Call it before or after the admission.
 */
export async function touch(tx: Tx, id: string, text: string, now = Date.now()): Promise<void> {
  if (id === String(ROOT_CONVERSATION_ID)) throw new Error("invalid: nothing is submitted to the root conversation");
  const doc = await tx.doc(ConversationsDoc);
  const row = addRow(doc.items as ConversationMeta[], id, now);
  if (!row) return;
  if (row.title === DEFAULT_TITLE) row.title = titleFromText(text);
  row.updatedMs = Math.max(now, row.createdMs);
}

/**
 * Renames and/or pins conversation `id` (from the trusted UI, through Rust). Throws `NotFound: …` when it is not
 * listed. A title cleaned to nothing is refused (`invalid: …`).
 */
export async function setMeta(tx: Tx, id: string, patch: { title?: string; pinned?: boolean }): Promise<void> {
  const doc = await tx.doc(ConversationsDoc);
  const row = doc.items.find(it => it.id === id);
  if (!row) throw new Error(`NotFound: no conversation ${JSON.stringify(id.slice(0, 64))}`);
  if (patch.title !== undefined) {
    const title = cleanTitle(String(patch.title));
    if (title === "") throw new Error("invalid: an empty title");
    row.title = title;
  }
  if (patch.pinned !== undefined) row.pinned = patch.pinned === true;
}

/** The listed conversation updated last (`undefined` when none is listed). */
export function newest(list: Conversations | undefined): string | undefined {
  let best: ConversationMeta | undefined;
  for (const it of list?.items ?? []) if (!best || it.updatedMs > best.updatedMs) best = it;
  return best?.id;
}

/** The running list watch, stopped by `unwatchConversations`. */
let listWatch: DocumentWatch<Conversations> | undefined;

/** Pushes `list` to Rust (`ui_conversations`); never throws. Rust caps and checks it again. */
async function push(list: Readonly<Conversations>): Promise<void> {
  try {
    const items = list.items.slice(0, MAX_CONVERSATIONS).map(it => ({
      id: it.id,
      title: it.title,
      createdMs: it.createdMs,
      updatedMs: it.updatedMs,
      pinned: it.pinned,
    }));
    await hostCall("ui_conversations", { items });
  } catch {
    // Rust refused, or the runtime is closing: the next change pushes again.
  }
}

/**
 * Starts pushing the list on every change (its first value at once), from a `watchDoc` listener. The document must
 * exist (the first created conversation makes it).
 */
export async function watchConversations(harness: Harness): Promise<void> {
  const watch = await harness.watchDoc(ConversationsDoc, BACKGROUND_CONTEXT);
  if (!watch) throw new Error("the conversation list is missing");
  listWatch = watch;
  await push(watch.value);
  watch.start(async call => {
    try {
      if (call.kind === "value") await push(call.value);
      await new Promise(resolve => setTimeout(resolve, PUSH_MS));
    } catch {
      // Keep the watch alive.
    }
  });
}

/** Stops the list watch, if any. */
export async function unwatchConversations(): Promise<void> {
  const watch = listWatch;
  listWatch = undefined;
  if (watch) await watch.stop();
}
