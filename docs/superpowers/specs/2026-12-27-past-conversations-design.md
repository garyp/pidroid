# Search and read past conversations (pid-n7fh)

Status: reviewed (architect, product, permissions lane). The permission is built after pid-nwc3.

## What the user gets

The assistant can find an earlier conversation by a phrase and read it. Each search and each read asks on an approval
card first; denying returns nothing. Standing choices are the usual ones.

## Shape

A built-in extension, `past-conversations`, on public extension APIs only (owner decision 35). It imports nothing
from the runtime's internals or from another extension.

| Tool | Arguments | Returns |
|---|---|---|
| `search_conversations` | `query` | at most 10 matching conversations: id, title, date, one excerpt of about 200 characters |
| `read_conversation` | `id`, `page` | one page (about 20,000 characters) of its messages, and whether more follow |

- **Data:** the list and the reach come from `pidroid:conversations` (`list(api, context)`, `isSpoken(entry)`), the
  core's public face for the Chats list, and each message's words from its `said(entry)`; transcripts come from `api.commit` with `Tx.scanEntries`, one page per commit
  (pi-durable 1.12.0 `dist/types.d.ts`, `interface Tx`: a tool has no reader for another conversation, and
  `ConversationRecord` has no title).
- **Reach:** the conversations the list shows. Any other id is refused.
- **Content:** what the user and the assistant wrote. No tool output, thinking or attachments' bytes.
- **Search:** case-insensitive literal phrase over a linear scan, latest conversation first, at most 16 Mi characters of
  entry content per call; the result says when the scan stopped early. No index.
- **Scrubbing:** `pidroid:secrets` `redactSecrets(text)`, over the bug report's scrub, whole saved values only. It
  catches mistakes and is no boundary.
- **Framing:** both tools declare `untrustedContent`, so the model sees results framed as data.

## Permission

Two named permissions (`pidroid:permissions`, `namedRequest` with no address): `search` and `read`. Each call asks on a
card unless the user chose a lasting answer for that key. The card says which phrase is searched, or which conversation
is read (its title, through the document reader a computed declaration is given). No new broker root.

The permission guards what the model can do through these tools. It is not a boundary against JavaScript: any installed
extension can read transcripts through `Tx` (owner decision 13).

## Product rulings (product manager, 2026-12-27)

- Search and read both ask; once by default, with lasting choices per action. The lasting text says it covers every
  past conversation.
- Scope, content and limits are as above; the current conversation is included. A search passes over its title and the
  turn in progress, so that it does not find the request that started it.
- The card says that what is read is sent to the model this conversation uses, which may be another provider than the
  one the old conversation used.
- The card names a conversation by the title the Chats list shows, renames included.
- Saved keys typed into chats are scrubbed with the bug report's scrubbing.
- Acceptance on an emulator: a search card says what is searched; excerpts after Allow and nothing after Deny; a read
  card names the conversation; paging; a lasting Allow shows in Settings and can be removed.

## Left out

- Searching conversation bodies from the conversation list (pid-xc34).
