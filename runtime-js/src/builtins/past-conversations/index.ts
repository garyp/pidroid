// The `past-conversations` extension: the assistant searches the user's earlier conversations and reads one.
//
// It is built as an installed extension would be: it imports the public modules only. The list and the reach come from
// `pidroid:conversations`, and the transcripts from `Tx.scanEntries` (pi-durable `dist/types.d.ts`, `Tx`): a tool has
// no entry reader for another conversation, and `api.conversation(id)` returns a handle that cannot read.
//
// Each call asks the user first (`permissions`). What it returns is what the user and the assistant wrote, with saved
// secret values scrubbed: text for the model, and the same as an object for scripts. Each scan page is its own commit,
// so a long history never holds the Session line.
import { defineExtension, defineTool, LiveDoc } from "@earendil-works/pi-durable";
import type { ConversationId, Cursor, EntryRecord, ToolExecutionApi } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import { arr, bool, int, num, obj, oneOf, opt, str, type Static } from "@earendil-works/pi-schema";
import { list, said, search, type ListedConversation, type Said } from "pidroid:conversations";
import { redactSecrets } from "pidroid:secrets";
import { extRequest, type Declarations } from "pidroid:permissions";
import { definePiDroidExtension } from "pidroid:extension";

export const MAX_MATCHES = 10;
export const PAGE_CHARS = 20_000;
export const MAX_PAGE = 500;
export const MAX_QUERY_CHARS = 200;
/** The most of one message that is shown; the rest is left out. */
const MAX_MESSAGE_CHARS = 240 * 1024;
/** How far past the cut a message is scrubbed, so that the cut never leaves part of a key (`MAX_REDACT_CHARS`). */
const SCRUB_OVERLAP_CHARS = 8 * 1024;
const SCAN_ENTRIES = 20;
/** What ends a message that was cut at `MAX_MESSAGE_CHARS`. */
const CUT_NOTE = "\n[message cut]";

const SENT_TO: [string, string] = [
  "sent to",
  "the model this conversation uses, which may be from another provider than the one the old conversation used",
];

/** The most characters of the line Settings lists a permission under. */
const MAX_LISTED_CHARS = 200;

/** `title` with saved keys scrubbed, the start of one that a title was cut inside included. */
const scrubTitle = (title: string): Promise<string> => redactSecrets(title, { cut: true });

/** `Read the conversation “<title>”`, the title cut with an ellipsis to fit what Settings lists. */
function listedAs(title: string): string {
  const line = (shown: string): string => `Read the conversation “${shown}”`;
  const room = MAX_LISTED_CHARS - [...line("")].length;
  const chars = [...title];
  return line(chars.length <= room ? title : `${chars.slice(0, room - 1).join("")}…`);
}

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
    return `${one.slice(0, boundary(one, MAX_MESSAGE_CHARS))}${CUT_NOTE}`;
  });
}

/** The messages of `all`, scrubbed, as many to a host call as fit. */
async function* scrubbed(all: AsyncIterable<EntryRecord>): AsyncGenerator<Said & { cut: boolean }> {
  let batch: Said[] = [];
  let size = 0;
  async function* flush(): AsyncGenerator<Said & { cut: boolean }> {
    if (batch.length === 0) return;
    const clean = await scrub(batch.map(message => message.text));
    yield* batch.map((message, i) => ({ who: message.who, text: clean[i]!, cut: message.text.length > MAX_MESSAGE_CHARS }));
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

const date = (ms: number): string => new Date(ms).toISOString().slice(0, 10);

/** When `conversation` was last active, and that it is archived if it is: what follows its id. */
const dated = ({ updatedMs, archived }: ListedConversation): string =>
  `(${date(updatedMs)}${archived ? ", archived" : ""})`;

const isArchived = () => bool({ description: "The user archived it." });

const who = () => oneOf(["user", "assistant"]);

/** What a script gets from `search_conversations`. */
const searchOutput = obj({
  conversations: arr(
    obj({
      id: str(),
      title: str(),
      updated: str({ description: "ISO 8601." }),
      archived: isArchived(),
      match: opt(obj({ who: who(), excerpt: str() }, { description: "Absent when only the title matched." })),
    }),
  ),
  truncated: bool({ description: "More conversations match than are listed; a longer phrase narrows the search." }),
  unsearched: bool({ description: "Older text was not searched." }),
});

/** What a script gets from `read_conversation`: the messages, or parts of them, on one page. */
const readOutput = obj({
  id: str(),
  title: str(),
  updated: str({ description: "ISO 8601." }),
  archived: isArchived(),
  page: int(),
  more: bool({ description: "A further page can be read." }),
  messages: arr(
    obj({
      who: who(),
      text: str(),
      startsBefore: opt(bool({ description: "The message begins on an earlier page." })),
      continues: opt(bool({ description: "The message goes on to the next page." })),
      cut: opt(bool({ description: "The message is too long to be read whole." })),
    }),
  ),
});

async function find(api: ToolExecutionApi, query: string, context: Context) {
  // In this conversation the request being answered holds the phrase, and so can the title made from it; the turn in
  // progress starts at the run's first entry, and what is steered into it later comes after.
  const current = (await api.snapshot(LiveDoc, api.conversationId, context))?.run?.first;
  const { matches, more, unsearched } = await search(api, [query], context, {
    limit: MAX_MATCHES,
    pick: "first",
    // Only what matches after scrubbing counts: a match on raw text would confirm guesses at a saved key.
    clean: { title: scrubTitle, text: async text => (await scrub([text]))[0]! },
    bound: { id: String(api.conversationId), ...(current === undefined ? {} : { before: current }) },
  });
  const found = matches.map(({ conversation, title, said }) => {
    const match = said ? `${SPEAKER[said.who]}: ${said.excerpt}` : "(the title matches)";
    return `- id ${conversation.id} ${dated(conversation)}: ${title}\n  ${match}`;
  });
  const notes = [
    ...(more ? ["More conversations match. A longer phrase narrows the search."] : []),
    ...(unsearched ? ["The history is large: older text was not searched."] : []),
  ];
  const body = found.length === 0 ? "No past conversation holds that phrase." : found.join("\n");
  const value: Static<typeof searchOutput> = {
    conversations: matches.map(({ conversation, title, said }) => ({
      id: conversation.id,
      title,
      updated: new Date(conversation.updatedMs).toISOString(),
      archived: conversation.archived,
      ...(said ? { match: { who: said.who, excerpt: said.excerpt } } : {}),
    })),
    truncated: more,
    unsearched,
  };
  return result([body, ...notes].join("\n\n"), value);
}

async function read(api: ToolExecutionApi, conversation: ListedConversation, page: number, context: Context) {
  const from = (page - 1) * PAGE_CHARS;
  const to = page * PAGE_CHARS;
  // Only the text from `from` on is kept; `before` counts what was dropped.
  let text = "";
  let before = 0;
  let first = true;
  const messages: Static<typeof readOutput>["messages"] = [];
  for await (const message of scrubbed(entries(api, conversation.id, context))) {
    const lead = `${first ? "" : "\n\n"}${SPEAKER[message.who]}: `;
    // The part of this message on the page, split where the page's text is.
    const start = before + text.length + lead.length;
    const own = message.cut ? message.text.slice(0, -CUT_NOTE.length) : message.text;
    const low = start >= from ? 0 : boundary(own, Math.min(own.length, from - start));
    const high = start + own.length <= to ? own.length : boundary(own, Math.max(0, to - start));
    if (low < high) {
      messages.push({
        who: message.who,
        text: own.slice(low, high),
        ...(low > 0 ? { startsBefore: true } : {}),
        ...(high < own.length ? { continues: true } : {}),
        ...(message.cut ? { cut: true } : {}),
      });
    }
    text += `${lead}${message.text}`;
    first = false;
    if (before + text.length > to) break;
    const drop = boundary(text, Math.max(0, Math.min(text.length, from - before)));
    before += drop;
    text = text.slice(drop);
  }
  const more = before + text.length > to;
  const body = text.slice(boundary(text, from - before), more ? boundary(text, to - before) : text.length);
  const note = more ? `[more follows: read page ${page + 1}]` : "[end of the conversation]";
  const title = await scrubTitle(conversation.title);
  const head = `Conversation ${conversation.id} ${dated(conversation)}: ${title}`;
  const updated = new Date(conversation.updatedMs).toISOString();
  const value: Static<typeof readOutput> = { id: conversation.id, title, updated, archived: conversation.archived, page, more, messages };
  return result(`${head}\n\n${body === "" ? "(nothing on this page)" : body}\n\n${note}`, value);
}

/** A successful result: `text` for the model, `value` for scripts. */
const result = <T>(text: string, value: T) => ({
  output: [{ type: "text" as const, text }],
  structuredOutput: value,
  isError: false,
});

const failed = (text: string) => ({ output: [{ type: "text" as const, text }], isError: true });

/** The phrase `query` asks for, or `undefined` when no card could show it as it would be searched. */
function phraseOf(query: unknown): string | undefined {
  const phrase = typeof query === "string" ? query.trim() : "";
  return phrase !== "" && phrase.length <= MAX_QUERY_CHARS && !/[\p{C}\p{Zl}\p{Zp}]/u.test(phrase) ? phrase : undefined;
}

/** Each call asks for this extension's own permission: what is read reaches the model, which no file or web one covers. */
export const permissions: Declarations = {
  search_conversations: {
    untrustedContent: true,
    requests: args => {
      const phrase = phraseOf(args.query);
      // A call `execute` refuses raises no card.
      if (phrase === undefined) return [];
      return [
        extRequest("read", ["search"], {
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
      const title = await scrubTitle(conversation.title);
      return [
        extRequest("read", ["conversations", conversation.id], {
          title: "Read a past conversation",
          rows: [["conversation", title], SENT_TO],
          listed: listedAs(title),
          wider: {
            path: ["conversations"],
            name: "all past conversations",
            covers: "Reading every past conversation, not just this one. What is read is sent to the model.",
            listed: "Read all past conversations",
          },
        }),
      ];
    },
  },
};

const searchTool = defineTool({
  name: "search_conversations",
  description:
    "Search the user's past conversations for a phrase, in titles and in what the user and the assistant wrote " +
    `(case does not matter). Returns at most ${MAX_MATCHES} conversations, the latest first, archived ones after the ` +
    "rest, each with its id, date, title and an excerpt.",
  parameters: obj({ query: str({ description: `The exact phrase to find, at most ${MAX_QUERY_CHARS} characters.` }) }),
  structuredOutputSchema: searchOutput,
  // A rerun would skip the gate.
  replay: "unsafe",
  execute: async (args, api, context: Context) => {
    const query = phraseOf(args.query);
    if (query === undefined) {
      return failed(`Give a phrase of 1 to ${MAX_QUERY_CHARS} characters, on one line.`);
    }
    return find(api, query, context);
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
  structuredOutputSchema: readOutput,
  replay: "unsafe",
  execute: async (args, api, context: Context) => {
    const conversation = (await list(api, context)).find(c => c.id === args.id);
    if (!conversation) return failed(`No past conversation has the id ${JSON.stringify(args.id.slice(0, 32))}.`);
    const page = args.page === undefined ? 1 : Math.floor(args.page);
    if (!(page >= 1 && page <= MAX_PAGE)) return failed(`Pages run from 1 to ${MAX_PAGE}.`);
    return read(api, conversation, page, context);
  },
});

export const PastConversations = defineExtension({ name: "past-conversations", tools: [searchTool, readTool] });

export default definePiDroidExtension({ ...PastConversations, permissions });
