// `pidroid:conversations`: the conversations the Chats list shows, read-only, and which of their entries hold what the
// user and the assistant said. It is the core's public face for its list (`core/conversation-meta`), so an
// extension needs no knowledge of how the list is stored or how the Harness lays conversations out.
//
// `search` walks the transcripts with `Tx.scanEntries` (pi-durable `dist/types.d.ts`, `Tx`), which has no text search.
// Each scan page is its own commit and gives up the event loop, so a long history neither holds the Session line nor
// stalls a running turn.
import { AssistantEntry, UserEntry } from "@earendil-works/pi-durable";
import type { ConversationId, Cursor, DocumentReader, EntryId, EntryRecord, Tx } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import { ConversationsDoc } from "../core/conversation-meta/index.ts";
import { USER_INPUT_KIND } from "../core/attachments/index.ts";
import { afterSkillBlock } from "../core/skills/block.ts";
import { answerText, exchangeOf } from "../runs/index.ts";

export type ListedConversation = { id: string; title: string; updatedMs: number; archived: boolean };

const SPOKEN_KINDS = new Set([UserEntry.kind, AssistantEntry.kind, USER_INPUT_KIND]);

/** A message of the user or the assistant, in their words. */
export type Said = { who: "user" | "assistant"; text: string };

/** What reads transcripts: a tool's `api`, or the Harness. */
export type SearchReader = Pick<DocumentReader, "snapshot"> & {
  commit<T>(run: (tx: Tx) => Promise<T>, context: Context): Promise<T>;
};

/**
 * A found conversation: its title, after `clean`, and the message that matched, with the entry that holds it. Without
 * `said`, the title matched.
 */
export type Match = {
  conversation: ListedConversation;
  title: string;
  said?: { who: Said["who"]; excerpt: string; entryId: EntryId };
};

export type SearchOptions = {
  /** The most conversations returned. */
  limit: number;
  /** Which of a conversation's matching messages gives the excerpt. */
  pick: "first" | "latest";
  /** Applied to a title or a message before it counts as a match and before an excerpt is cut. */
  clean?: { title(text: string): Promise<string>; text(text: string): Promise<string> };
  /** A conversation whose title is not matched and, with `before`, only its entries older than that one. */
  bound?: { id: string; before?: EntryId };
  /** Asked between scan pages; a true answer ends the search with what it has. */
  superseded?: () => boolean;
};

export type SearchResult = {
  matches: Match[];
  /** More than `limit` conversations match. */
  more: boolean;
  /** The history is larger than one search loads: some of it was not searched. */
  unsearched: boolean;
};

export const EXCERPT_CHARS = 200;
/** The most one search loads, in UTF-16 units of entry content, spoken or not. */
export const SEARCH_BUDGET_CHARS = 16 * 1024 * 1024;
/** What an entry costs a search besides its content. */
const ENTRY_COST = 500;
const SCAN_ENTRIES = 20;
/**
 * The most `searchMessages` loads, of what its search left, to count matches, in the same units. It protects how soon
 * the results show, which all wait for the count. Measured in the app's QuickJS over SQLite on an x86-64 host, a
 * loaded entry costs up to 0.31 µs a unit (short messages; long ones 0.08), so this is at most about 0.17 s there;
 * with `SEARCH_BUDGET_CHARS` alone, counting took up to 1.8 s where finding took under 0.2 s.
 */
export const COUNT_BUDGET_CHARS = 512 * 1024;

/** What loading `entry` costs a search's budget. */
function cost(entry: EntryRecord): number {
  let chars = ENTRY_COST;
  const exchange = exchangeOf(entry);
  if (exchange !== undefined) chars += exchange.question.length + (answerText(exchange)?.length ?? 0);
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

/** The entries of conversation `id` up to entry `max`, page by page of `size`. */
async function* entries(
  reader: SearchReader,
  id: string,
  order: "ascending" | "descending",
  max: EntryId | undefined,
  context: Context,
  size = SCAN_ENTRIES,
): AsyncGenerator<readonly EntryRecord[]> {
  const conversationId = Number(id) as ConversationId;
  const query = { conversationId, order, ...(max === undefined ? {} : { maxEntryId: max }) };
  let cursor: Cursor | undefined;
  do {
    context.abortSignal?.throwIfAborted();
    const page = await reader.commit(tx => tx.scanEntries(query, size, cursor), context);
    yield page.items;
    cursor = page.next;
    await new Promise(resolve => setTimeout(resolve, 0));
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

/** Where the earliest of `patterns` is in `text`, or -1 when one of them is not there. */
function find(patterns: RegExp[], text: string): number {
  let first = text.length;
  for (const pattern of patterns) {
    const at = text.search(pattern);
    if (at < 0) return -1;
    first = Math.min(first, at);
  }
  return first;
}

const patternsFor = (words: string[]): RegExp[] =>
  words.map(word => new RegExp(word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "iu"));

/** The message of `entry` that holds every one of `patterns`: the first or the latest of its messages that does. */
async function matchIn(
  entry: EntryRecord,
  patterns: RegExp[],
  pick: SearchOptions["pick"],
  clean?: SearchOptions["clean"],
): Promise<{ who: Said["who"]; excerpt: string; entryId: EntryId } | undefined> {
  const messages = said(entry);
  if (pick === "latest") messages.reverse();
  for (const message of messages) {
    if (find(patterns, message.text) < 0) continue;
    // Matched again and then cut: what `clean` took out neither counts nor shows.
    const text = clean ? await clean.text(message.text) : message.text;
    const at = find(patterns, text);
    if (at >= 0) return { who: message.who, excerpt: excerpt(text, at), entryId: entry.id };
  }
  return undefined;
}

/**
 * The listed conversations whose title holds every one of `words`, or one of whose messages does (`said`): those not
 * archived first, then the archived ones, in each the one updated last first. Case is ignored and each word is literal;
 * no words find nothing.
 */
function search(
  reader: SearchReader,
  words: string[],
  context: Context,
  options: SearchOptions,
): Promise<SearchResult> {
  return searchWithin({ left: SEARCH_BUDGET_CHARS }, reader, words, context, options);
}

/** `search`, loading what `budget` has left and taking what it loads from it. */
async function searchWithin(
  budget: { left: number },
  reader: SearchReader,
  words: string[],
  context: Context,
  { limit, pick, clean, bound, superseded }: SearchOptions,
): Promise<SearchResult> {
  const patterns = patternsFor(words);
  const matches: Match[] = [];
  let more = false;
  let unsearched = false;
  // Archived ones last, each group latest first: the budget and the limit go to the others first.
  const conversations =
    patterns.length === 0 ? [] : (await list(reader, context)).sort((a, b) => Number(a.archived) - Number(b.archived));
  for (const conversation of conversations) {
    if (superseded?.()) break;
    if (budget.left <= 0) {
      unsearched = true;
      break;
    }
    const title = clean ? await clean.title(conversation.title) : conversation.title;
    const bounded = bound?.id === conversation.id;
    let match: Match | undefined = !bounded && find(patterns, title) >= 0 ? { conversation, title } : undefined;
    if (match === undefined) {
      const before = bounded ? bound?.before : undefined;
      const order = pick === "first" ? "ascending" : "descending";
      scan: for await (const page of entries(reader, conversation.id, order, before, context)) {
        for (const entry of page) {
          if (entry.id === before) continue;
          budget.left -= cost(entry);
          const found = await matchIn(entry, patterns, pick, clean);
          if (found !== undefined) {
            match = { conversation, title, said: found };
            break scan;
          }
          if (budget.left <= 0) {
            unsearched = true;
            break scan;
          }
        }
        if (superseded?.()) break;
      }
    }
    if (match === undefined) continue;
    if (matches.length === limit) {
      more = true;
      break;
    }
    matches.push(match);
  }
  return { matches, more, unsearched };
}

/** A matching message, with the entry that holds it. */
export type Hit = NonNullable<Match["said"]>;

/**
 * For the Chats list, which lists title matches itself: what to show under the conversations `search` finds, the
 * latest updated first, archived ones last. A conversation's hit is its newest matching message, the number of other
 * entries that match (`others`), and whether counting stopped before the oldest one (`uncounted`). Where it stopped
 * before reaching any match, `excerpt` is empty and `entryId` is the oldest entry looked at, for `matchesBefore` to go
 * on from. Conversations found by a message and those found by their title each give at most `limit` hits.
 *
 * The search and the count share one `SEARCH_BUDGET_CHARS`, and the count takes at most `COUNT_BUDGET_CHARS` of it.
 * `partial`: some conversations found by a message, or some history, are left out.
 */
export async function searchMessages(
  reader: SearchReader,
  words: string[],
  context: Context,
  { limit, superseded }: Pick<SearchOptions, "limit" | "superseded">,
): Promise<{ hits: (Hit & { conversation: ListedConversation; others: number; uncounted: boolean })[]; partial: boolean }> {
  const budget = { left: SEARCH_BUDGET_CHARS };
  const { matches, unsearched } = await searchWithin(budget, reader, words, context, {
    // Title matches take none of the places of message matches.
    limit: Number.POSITIVE_INFINITY,
    pick: "latest",
    superseded,
  });
  const count = { left: Math.min(budget.left, COUNT_BUDGET_CHARS) };
  const patterns = patternsFor(words);
  const hits = [];
  let inText = 0;
  let titled = 0;
  for (const { conversation, said } of matches) {
    if (superseded?.()) break;
    if ((said ? inText++ : titled++) >= limit) continue;
    let newest = said;
    let others = 0;
    let uncounted = false;
    let last: EntryId | undefined;
    // With nothing left to count with, a few entries still tell whether there are older ones.
    const size = count.left > 0 ? SCAN_ENTRIES : 2;
    count: for await (const page of entries(reader, conversation.id, "descending", said?.entryId, context, size)) {
      if (superseded?.()) break;
      for (const entry of page) {
        if (entry.id === said?.entryId) continue;
        // A title match's newest entry is looked at even so: `matchesBefore` goes on from an entry.
        if (count.left <= 0 && (said !== undefined || last !== undefined)) {
          uncounted = true;
          break count;
        }
        count.left -= cost(entry);
        const found = await matchIn(entry, patterns, "latest");
        if (found !== undefined) {
          if (newest === undefined) newest = found;
          else others++;
        }
        last = entry.id;
      }
    }
    if (newest !== undefined) hits.push({ conversation, ...newest, others, uncounted });
    else if (uncounted) {
      hits.push({ conversation, who: "user" as const, excerpt: "", entryId: last!, others, uncounted });
    }
  }
  return { hits, partial: inText > limit || unsearched };
}

/**
 * The newest `limit` matching messages of conversation `id` in entries older than `before`, one per entry, newest
 * first. `next` is the `before` of the following call, there while older entries may match: after `limit` matches
 * with more to come, or after loading `SEARCH_BUDGET_CHARS`.
 */
export async function matchesBefore(
  reader: SearchReader,
  words: string[],
  id: string,
  before: EntryId,
  context: Context,
  { limit, superseded }: Pick<SearchOptions, "limit" | "superseded">,
): Promise<{ matches: Hit[]; next?: EntryId }> {
  const patterns = patternsFor(words);
  const matches: Hit[] = [];
  if (patterns.length === 0) return { matches };
  let left = SEARCH_BUDGET_CHARS;
  let last = before;
  for await (const page of entries(reader, id, "descending", before, context)) {
    if (superseded?.()) return { matches, next: last };
    for (const entry of page) {
      if (entry.id === before) continue;
      if (left <= 0) return { matches, next: last };
      left -= cost(entry);
      const found = await matchIn(entry, patterns, "latest");
      if (found !== undefined) {
        if (matches.length === limit) return { matches, next: matches[limit - 1]!.entryId };
        matches.push(found);
      }
      last = entry.id;
    }
  }
  return { matches };
}

async function list(api: Pick<DocumentReader, "snapshot">, context: Context): Promise<ListedConversation[]> {
  const doc = await api.snapshot(ConversationsDoc, context);
  return (doc?.items ?? [])
    .map(({ id, title, updatedMs, archived }) => ({ id, title, updatedMs, archived: archived === true }))
    .sort((a, b) => b.updatedMs - a.updatedMs);
}

type UserData = { origin?: unknown; skill?: { name?: unknown } } | null | undefined;

/**
 * What `entry` puts in the user's or the assistant's mouth. Not what an extension sent as the user (the runtime stamps
 * `data.origin`; an entry without the stamp counts as the user's). A skill invoked from the composer is its name and
 * what the user typed, not the skill's text. A tool's question is the assistant's, and the answer to it the user's.
 */
function said(entry: EntryRecord): Said[] {
  const exchange = exchangeOf(entry);
  if (exchange !== undefined) {
    const answer = answerText(exchange);
    return [
      { who: "assistant", text: exchange.question },
      ...(answer === undefined ? [] : [{ who: "user" as const, text: answer }]),
    ];
  }
  if (!isSpoken(entry)) return [];
  const skill = (entry.data as UserData)?.skill?.name;
  const out: Said[] = [];
  for (const message of entry.model ?? []) {
    if (message.role !== "user" && message.role !== "assistant") continue;
    const content = message.content;
    let text =
      typeof content === "string"
        ? content
        : content.flatMap(part => (part.type === "text" ? [part.text] : [])).join("\n");
    if (typeof skill === "string" && message.role === "user") text = `[skill ${skill}] ${afterSkillBlock(text)}`.trim();
    if (text !== "") out.push({ who: message.role, text });
  }
  return out;
}

const isSpoken = (entry: EntryRecord): boolean =>
  exchangeOf(entry) !== undefined ||
  (SPOKEN_KINDS.has(entry.kind) && (entry.data as UserData)?.origin !== "extension");

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  /** The listed conversations, the one updated last first. */
  list(api: Pick<DocumentReader, "snapshot">, context: Context): Promise<ListedConversation[]>;
  /**
   * Whether `entry` is a message of the user or the assistant, or a tool's question with the user's answer (not a tool
   * result, a summary, bookkeeping or what an extension sent as the user).
   */
  isSpoken(entry: EntryRecord): boolean;
  /**
   * The words of a spoken `entry`, one item per message, without thinking or tool calls; empty for any other entry.
   * A question and its answer are two items, a dismissed question one.
   */
  said(entry: EntryRecord): Said[];
  /**
   * The listed conversations whose title holds every one of `words`, or one of whose spoken messages does: those not
   * archived first, then the archived ones, in each the one updated last first. A tool that searches asks the user
   * first (`pidroid:permissions`): what it finds reaches the model.
   */
  search(reader: SearchReader, words: string[], context: Context, options: SearchOptions): Promise<SearchResult>;
} {
  return {
    ext,
    list,
    isSpoken,
    said,
    search,
  };
}
