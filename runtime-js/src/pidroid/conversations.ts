// `pidroid:conversations`: the conversations the Chats list shows, read-only, and which of their entries hold what the
// user and the assistant said. It is the core's public face for its list (`builtins/conversation-meta`), so an
// extension needs no knowledge of how the list is stored or how the Harness lays conversations out.
import { AssistantEntry, UserEntry } from "@earendil-works/pi-durable";
import type { DocumentReader, EntryRecord } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import { ConversationsDoc } from "../builtins/conversation-meta/index.ts";
import { USER_INPUT_KIND } from "../builtins/attachments/index.ts";

export type ListedConversation = { id: string; title: string; updatedMs: number };

const SPOKEN_KINDS = new Set([UserEntry.kind, AssistantEntry.kind, USER_INPUT_KIND]);

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  /** The listed conversations, the one updated last first. */
  list(api: Pick<DocumentReader, "snapshot">, context: Context): Promise<ListedConversation[]>;
  /** Whether `entry` is a message of the user or the assistant (not a tool result, a summary or bookkeeping). */
  isSpoken(entry: EntryRecord): boolean;
} {
  return {
    ext,
    list: async (api, context) => {
      const doc = await api.snapshot(ConversationsDoc, context);
      return (doc?.items ?? [])
        .map(({ id, title, updatedMs }) => ({ id, title, updatedMs }))
        .sort((a, b) => b.updatedMs - a.updatedMs);
    },
    isSpoken: entry => SPOKEN_KINDS.has(entry.kind),
  };
}
