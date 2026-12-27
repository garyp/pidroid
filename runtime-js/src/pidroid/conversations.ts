// `pidroid:conversations`: the conversations the Chats list shows, read-only, and which of their entries hold what the
// user and the assistant said. It is the core's public face for its list (`builtins/conversation-meta`), so an
// extension needs no knowledge of how the list is stored or how the Harness lays conversations out.
import { AssistantEntry, UserEntry } from "@earendil-works/pi-durable";
import type { DocumentReader, EntryRecord } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import { ConversationsDoc } from "../builtins/conversation-meta/index.ts";
import { USER_INPUT_KIND } from "../builtins/attachments/index.ts";
import { afterSkillBlock } from "../builtins/skills/block.ts";

export type ListedConversation = { id: string; title: string; updatedMs: number };

const SPOKEN_KINDS = new Set([UserEntry.kind, AssistantEntry.kind, USER_INPUT_KIND]);

/** A message of the user or the assistant, in their words. */
export type Said = { who: "user" | "assistant"; text: string };

type UserData = { origin?: unknown; skill?: { name?: unknown } } | null | undefined;

/**
 * What `entry` puts in the user's or the assistant's mouth. Not what an extension sent as the user (the runtime stamps
 * `data.origin`; an entry without the stamp counts as the user's). A skill invoked from the composer is its name and
 * what the user typed, not the skill's text.
 */
function said(entry: EntryRecord): Said[] {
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
  SPOKEN_KINDS.has(entry.kind) && (entry.data as UserData)?.origin !== "extension";

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  /** The listed conversations, the one updated last first. */
  list(api: Pick<DocumentReader, "snapshot">, context: Context): Promise<ListedConversation[]>;
  /**
   * Whether `entry` is a message of the user or the assistant (not a tool result, a summary, bookkeeping or what an
   * extension sent as the user).
   */
  isSpoken(entry: EntryRecord): boolean;
  /** The words of a spoken `entry`, one item per message, without thinking or tool calls; empty for any other entry. */
  said(entry: EntryRecord): Said[];
} {
  return {
    ext,
    list: async (api, context) => {
      const doc = await api.snapshot(ConversationsDoc, context);
      return (doc?.items ?? [])
        .map(({ id, title, updatedMs }) => ({ id, title, updatedMs }))
        .sort((a, b) => b.updatedMs - a.updatedMs);
    },
    isSpoken,
    said,
  };
}
