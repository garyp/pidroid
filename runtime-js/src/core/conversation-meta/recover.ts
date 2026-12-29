// Lists the conversations that have no row: those of one's own (no owner, not root) with a message. It runs after
// each boot (`harness-adapter.ts`), so it covers rows an earlier build dropped and a restored data dir; a conversation
// with no message has nothing to show and stays unlisted. Upstream: `Tx.scanConversations` and `Tx.scanEntries`
// (pi-durable `dist/types.d.ts`).
import { AgentDoc, ROOT_CONVERSATION_ID } from "@earendil-works/pi-durable";
import type { ConversationId, Cursor, EntryRecord, Harness, Tx } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import { isConversationFolder } from "../../conversation-folder.ts";
import { shapeEntry } from "../../ui-feed.ts";
import { ConversationsDoc, DEFAULT_TITLE, MAX_LIST_BYTES, jsonBytes, titleFromText } from "./index.ts";
import type { ConversationMeta } from "./index.ts";

/** Conversations, and entries, read in one page. */
const PAGE = 100;

/** The first message's time and the first user text's title; undefined for a conversation with no message. */
async function fromStart(tx: Tx, conversationId: ConversationId): Promise<{ createdMs: number; title: string } | undefined> {
  let createdMs: number | undefined;
  let cursor: Cursor | undefined;
  do {
    const page = await tx.scanEntries({ conversationId, order: "ascending" }, PAGE, cursor);
    for (const e of page.items) {
      const at = timeOf(e);
      if (at === undefined) continue;
      createdMs ??= at;
      const shaped = shapeEntry(e);
      if (shaped?.role === "user") return { createdMs, title: titleFromText(shaped.text) };
    }
    cursor = page.next;
  } while (cursor);
  return createdMs === undefined ? undefined : { createdMs, title: DEFAULT_TITLE };
}

/** The last message's time. */
async function lastTime(tx: Tx, conversationId: ConversationId): Promise<number | undefined> {
  let cursor: Cursor | undefined;
  do {
    const page = await tx.scanEntries({ conversationId, order: "descending" }, PAGE, cursor);
    for (const e of page.items) {
      const at = timeOf(e);
      if (at !== undefined) return at;
    }
    cursor = page.next;
  } while (cursor);
  return undefined;
}

/** The `timestamp` of the user's or assistant's message `e` holds. */
function timeOf(e: EntryRecord): number | undefined {
  const m = e.model?.[0];
  return m && (m.role === "user" || m.role === "assistant") ? m.timestamp : undefined;
}

/** The row of unlisted conversation `id`, or undefined when it has no message. */
async function rowOf(tx: Tx, id: ConversationId): Promise<ConversationMeta | undefined> {
  const start = await fromStart(tx, id);
  if (!start) return undefined;
  const updatedMs = Math.max(start.createdMs, (await lastTime(tx, id)) ?? 0);
  // Its own folder is known only while the agent still works in it.
  const cwd = (await tx.doc(AgentDoc, id))?.cwd;
  const own = typeof cwd === "string" && isConversationFolder(cwd) && cwd.endsWith(`-${id}`);
  return { id: String(id), title: start.title, createdMs: start.createdMs, updatedMs, pinned: false, ...(own ? { folder: cwd } : {}) };
}

/**
 * Adds the missing rows, a page of conversations to a commit, until the list is full; `stop` ends it between pages.
 * Running it again changes nothing.
 */
export async function recoverRows(harness: Harness, context: Context, stop: () => boolean = () => false): Promise<void> {
  const list = await harness.snapshot(ConversationsDoc, context);
  const listed = new Set(list?.items.map(it => it.id));
  let room = MAX_LIST_BYTES - jsonBytes(list?.items ?? []);
  let cursor: Cursor | undefined;
  do {
    if (stop()) return;
    cursor = await harness.commit(async tx => {
      const page = await tx.scanConversations({}, PAGE, cursor);
      const rows: ConversationMeta[] = [];
      for (const record of page.items) {
        if (record.owner !== undefined || record.id === ROOT_CONVERSATION_ID || listed.has(String(record.id))) continue;
        const row = await rowOf(tx, record.id);
        if (row) rows.push(row);
      }
      // Every table read is before the first write.
      if (rows.length > 0) {
        const doc = await tx.doc(ConversationsDoc);
        const have = new Set(doc.items.map(it => it.id));
        for (const row of rows) {
          const bytes = jsonBytes(row) + 1;
          if (have.has(row.id) || bytes > room) continue;
          room -= bytes;
          doc.items.push(row);
        }
      }
      return page.next;
    }, context);
  } while (cursor);
}
