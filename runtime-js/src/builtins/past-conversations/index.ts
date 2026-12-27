// The `past-conversations` extension: the assistant searches the user's earlier conversations and reads one.
//
// It is built as an installed extension would be: it imports the public modules only. The list and the reach come from
// `pidroid:conversations`, and the transcripts from `Tx.scanEntries` (pi-durable `dist/types.d.ts`, `Tx`): a tool has
// no entry reader for another conversation, and `api.conversation(id)` returns a handle that cannot read.
//
// Each call asks the user first (`permissions`). What it returns is what the user and the assistant wrote, with saved
// secret values scrubbed, as plain text. Each scan page is its own commit, so a long history never holds the Session line.
import { defineExtension, defineTool, LiveDoc } from "@earendil-works/pi-durable";
import type { ConversationId, Cursor, EntryRecord, ToolExecutionApi } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import { num, obj, opt, str } from "@earendil-works/pi-schema";
import { list, said } from "pidroid:conversations";
import type { ListedConversation, Said } from "../../pidroid/conversations.ts";
import { redactSecrets, redactTitle } from "pidroid:secrets";
import { namedRequest, type Declarations } from "pidroid:permissions";

export const MAX_MATCHES = 10;
export const EXCERPT_CHARS = 200;
export const PAGE_CHARS = 20_000;
export const MAX_PAGE = 500;
export const MAX_QUERY_CHARS = 200;
/** The most one search loads, in UTF-16 units of entry content, spoken or not. */
export const SEARCH_BUDGET_CHARS = 16 * 1024 * 1024;
/** What an entry costs a search besides its content. */
const ENTRY_COST = 500;
/** The most of one message that is shown; the rest is left out. */
const MAX_MESSAGE_CHARS = 240 * 1024;
/** How far past the cut a message is scrubbed, so that the cut never leaves part of a key (`MAX_REDACT_CHARS`). */
const SCRUB_OVERLAP_CHARS = 8 * 1024;
const SCAN_ENTRIES = 20;

const SENT_TO: [string, string] = [
  "sent to",
  "the model this conversation uses, which may be from another provider than the one the old conversation used",
];

const SPEAKER = { user: "User", assistant: "Assistant" } as const;
/** The most one scrub of several messages takes; one message alone may take more (`MAX_REDACT_CHARS`). */
const SCRUB_BATCH_CHARS = 200_000;

/**
 * `texts` with saved keys scrubbed, then each cut to `MAX_MESSAGE_CHARS`, in one host call. A NUL separates them,
 * which no saved key spans.
 */
async function scrub(texts: string[]): Promise<string[]> {
  const joined = texts
    .map(text => text.slice(0, boundary(text, MAX_MESSAGE_CHARS + SCRUB_OVERLAP_CHARS)).replaceAll("\0", "\ufffd"))
    .join("\0");
  const clean = (await redactSecrets(joined)).split("\0");
  return texts.map((text, i) => {
    const one = clean[i] ?? "";
    if (text.length <= MAX_MESSAGE_CHARS) return one;
    return `${one.slice(0, boundary(one, MAX_MESSAGE_CHARS))}\n[message cut]`;
  });
}

/** The messages of `all`, scrubbed, as many to a host call as fit. */
async function* scrubbed(all: AsyncIterable<EntryRecord>): AsyncGenerator<Said> {
  let batch: Said[] = [];
  let size = 0;
  async function* flush(): AsyncGenerator<Said> {
    if (batch.length === 0) return;
    const clean = await scrub(batch.map(message => message.text));
    yield* batch.map((message, i) => ({ who: message.who, text: clean[i]! }));
    batch = [];
    size = 0;
  }
  for await (const entry of all) {
    for (const message of said(entry)) {
      const length = Math.min(message.text.length, MAX_MESSAGE_CHARS + SCRUB_OVERLAP_CHARS) + 1;
      if (size + length > SCRUB_BATCH_CHARS) yield* flush();
      batch.push(message);
      size += length;
    }
  }
  yield* flush();
}

/** What loading `entry` costs a search's budget. */
function cost(entry: EntryRecord): number {
  let chars = ENTRY_COST;
  for (const message of entry.model ?? []) {
    const content: unknown = message.content;
    if (typeof content === "string") chars += content.length;
    else if (Array.isArray(content)) {
      for (const part of content as { text?: string; thinking?: string; data?: string }[]) {
        chars += (part.text ?? part.thinking ?? part.data ?? "").length;
      }
    }
  }
  return chars;
}

/** The entries of conversation `id`, oldest first. */
async function* entries(api: ToolExecutionApi, id: string, context: Context): AsyncGenerator<EntryRecord> {
  const conversationId = Number(id) as ConversationId;
  let cursor: Cursor | undefined;
  do {
    context.abortSignal?.throwIfAborted();
    const page = await api.commit(tx => tx.scanEntries({ conversationId, order: "ascending" }, SCAN_ENTRIES, cursor), context);
    yield* page.items;
    cursor = page.next;
  } while (cursor !== undefined);
}

/** `index` moved back so that it does not split a surrogate pair of `text`. */
function boundary(text: string, index: number): number {
  const code = text.charCodeAt(index - 1);
  return code >= 0xd800 && code <= 0xdbff ? index - 1 : index;
}

/** About `EXCERPT_CHARS` of `text` around `at`, on one line. */
function excerpt(text: string, at: number): string {
  const start = boundary(text, Math.max(0, at - EXCERPT_CHARS / 3));
  const end = boundary(text, Math.min(text.length, start + EXCERPT_CHARS));
  const line = text.slice(start, end).replace(/\s+/g, " ").trim();
  return `${start > 0 ? "…" : ""}${line}${end < text.length ? "…" : ""}`;
}

const date = (ms: number): string => new Date(ms).toISOString().slice(0, 10);

async function search(api: ToolExecutionApi, query: string, context: Context): Promise<string> {
  const pattern = new RegExp(query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "iu");
  const found: string[] = [];
  let budget = SEARCH_BUDGET_CHARS;
  let more = false;
  let unsearched = false;
  for (const conversation of await list(api, context)) {
    if (budget <= 0) {
      unsearched = true;
      break;
    }
    // Only what matches after scrubbing counts: a match on raw text would confirm guesses at a saved key.
    const title = await redactTitle(conversation.title);
    // In this conversation the request being answered holds the phrase, and so can the title made from it.
    const current = conversation.id === String(api.conversationId);
    let match: string | undefined = !current && pattern.test(title) ? "(the title matches)" : undefined;
    if (match === undefined) {
      // The turn in progress starts at the run's first entry; what is steered into it later comes after.
      const stop = current ? (await api.snapshot(LiveDoc, api.conversationId, context))?.run?.first : undefined;
      for await (const entry of entries(api, conversation.id, context)) {
        if (entry.id === stop) break;
        budget -= cost(entry);
        for (const message of said(entry)) {
          if (!pattern.test(message.text)) continue;
          // Scrubbed whole and then cut, so an excerpt never holds part of a key.
          const clean = (await scrub([message.text]))[0]!;
          const at = clean.search(pattern);
          if (at >= 0) {
            match = `${SPEAKER[message.who]}: ${excerpt(clean, at)}`;
            break;
          }
        }
        if (match !== undefined) break;
        if (budget <= 0) {
          unsearched = true;
          break;
        }
      }
    }
    if (match === undefined) continue;
    if (found.length === MAX_MATCHES) {
      more = true;
      break;
    }
    found.push(`- id ${conversation.id} (${date(conversation.updatedMs)}): ${title}\n  ${match}`);
  }
  const notes = [
    ...(more ? ["More conversations match. A longer phrase narrows the search."] : []),
    ...(unsearched ? ["The history is large: older text was not searched."] : []),
  ];
  const body = found.length === 0 ? "No past conversation holds that phrase." : found.join("\n");
  return [body, ...notes].join("\n\n");
}

async function read(api: ToolExecutionApi, conversation: ListedConversation, page: number, context: Context): Promise<string> {
  const from = (page - 1) * PAGE_CHARS;
  const to = page * PAGE_CHARS;
  // Only the text from `from` on is kept; `before` counts what was dropped.
  let text = "";
  let before = 0;
  let first = true;
  for await (const message of scrubbed(entries(api, conversation.id, context))) {
    text += `${first ? "" : "\n\n"}${SPEAKER[message.who]}: ${message.text}`;
    first = false;
    if (before + text.length > to) break;
    const drop = boundary(text, Math.max(0, Math.min(text.length, from - before)));
    before += drop;
    text = text.slice(drop);
  }
  const more = before + text.length > to;
  const body = text.slice(boundary(text, from - before), more ? boundary(text, to - before) : text.length);
  const note = more ? `[more follows: read page ${page + 1}]` : "[end of the conversation]";
  const head = `Conversation ${conversation.id} (${date(conversation.updatedMs)}): ${await redactTitle(conversation.title)}`;
  return `${head}\n\n${body === "" ? "(nothing on this page)" : body}\n\n${note}`;
}

/** The phrase `query` asks for, or `undefined` when no card could show it as it would be searched. */
function phraseOf(query: unknown): string | undefined {
  const phrase = typeof query === "string" ? query.trim() : "";
  return phrase !== "" && phrase.length <= MAX_QUERY_CHARS && !/[\p{C}\p{Zl}\p{Zp}]/u.test(phrase) ? phrase : undefined;
}

/** Each call asks by name: what is read reaches the model, and no file or web permission covers that. */
export const permissions: Declarations = {
  search_conversations: {
    untrustedContent: true,
    requests: args => {
      const phrase = phraseOf(args.query);
      // A call `execute` refuses raises no card.
      if (phrase === undefined) return [];
      return [
        namedRequest({
          key: "search",
          title: "Search past conversations",
          rows: [["phrase", phrase], SENT_TO],
          covers: "Searching every past conversation, for any phrase. What is found is sent to the model.",
        }),
      ];
    },
  },
  read_conversation: {
    untrustedContent: true,
    requests: async (args, { api, context }) => {
      const conversation = (await list(api, context)).find(c => c.id === args.id);
      if (conversation === undefined) return [];
      return [
        namedRequest({
          key: "read",
          title: "Read a past conversation",
          rows: [["conversation", await redactTitle(conversation.title)], SENT_TO],
          covers: "Reading any past conversation. What is read is sent to the model.",
        }),
      ];
    },
  },
};

const result = (text: string, isError = false) => ({ output: [{ type: "text" as const, text }], isError });

const searchTool = defineTool({
  name: "search_conversations",
  description:
    "Search the user's past conversations for a phrase, in titles and in what the user and the assistant wrote " +
    `(case does not matter). Returns at most ${MAX_MATCHES} conversations, the latest first, each with its id, date, ` +
    "title and an excerpt.",
  parameters: obj({ query: str({ description: `The exact phrase to find, at most ${MAX_QUERY_CHARS} characters.` }) }),
  // A rerun would skip the gate.
  replay: "unsafe",
  execute: async (args, api, context: Context) => {
    const query = phraseOf(args.query);
    if (query === undefined) {
      return result(`Give a phrase of 1 to ${MAX_QUERY_CHARS} characters, on one line.`, true);
    }
    return result(await search(api, query, context));
  },
});

const readTool = defineTool({
  name: "read_conversation",
  description:
    "Read a past conversation: what the user and the assistant wrote, without tool output. " +
    "Find the id with search_conversations. Long conversations come in pages.",
  parameters: obj({
    id: str({ description: "The conversation's id." }),
    page: opt(num({ description: "The page to read, from 1 (the default)." })),
  }),
  replay: "unsafe",
  execute: async (args, api, context: Context) => {
    const conversation = (await list(api, context)).find(c => c.id === args.id);
    if (!conversation) return result(`No past conversation has the id ${JSON.stringify(args.id.slice(0, 32))}.`, true);
    const page = args.page === undefined ? 1 : Math.floor(args.page);
    if (!(page >= 1 && page <= MAX_PAGE)) return result(`Pages run from 1 to ${MAX_PAGE}.`, true);
    return result(await read(api, conversation, page, context));
  },
});

export const PastConversations = defineExtension({ name: "past-conversations", tools: [searchTool, readTool] });
