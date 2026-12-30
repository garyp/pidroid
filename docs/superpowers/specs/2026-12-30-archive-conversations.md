# Archive conversations (pid-5ncb)

Status: design, for the architect's and the product manager's review. Read from main at 9b4cd99c; nothing was built or
run.

## 1. In short

One optional field, `archived`, on the conversation's row in the list PiDroid already stores. The UI hides archived rows
in the drawer and on the Chats page. The row stays in the list that is pushed to the app, so opening a conversation, the
Inbox, notifications, scheduled runs and backups work as they do today. One pull request.

## 2. Upstream

Pi Durable has no archive, hidden or unlisted state on a conversation. Checked on 2026-12-30 in 1.12.0, which is both
our pin and the latest on npm:

- `dist/**/*.d.ts` and `README.md`: no match for "archive", and "hidden" only for files and internal tools.
- `CHANGELOG.md` on upstream's `main`: the Unreleased section has one `write`/`edit` fix.
- Issue search: only deletion is open (earendil-works/pi#11026 and PR #12582). Nothing proposes archiving.

Upstream's pattern for such state is a document of one's own (`README.md`, "Your Own State"). PiDroid's list is
already one, so this follows it.

## 3. Nearest existing mechanism

**Pin.** `pinned` is a field of `ConversationMeta` in the session document `pidroid.conversations`
(`runtime-js/src/core/conversation-meta/index.ts`). It is set through `setConversationMeta` and pushed to the app in
`ui_conversations`. Archive reuses that path from end to end.

Not chosen:

| Alternative | Why not |
|---|---|
| A document per conversation | A second store to join with the list on every push and search |
| A Rust table | The state could separate from the conversations when only one of them is restored |
| Not pushing archived rows, or pushing them apart | The Inbox takes titles and links from the list (`ui/lib/inbox/inbox_page.dart`), and so does the bug report |
| An extension | The list is core, and no extension API can hide its rows |

**Commitments that apply** (`docs/architecture.md`): use upstream first; OD-35 (lean core: no new mechanism); OD-13
(JavaScript is untrusted); OD-37 (show what the situation needs); OD-40 (limits); updates keep the user's data.

On OD-13: `archived` comes from the runtime, like the title and the pin, and it decides display only. Approvals and
notices reach the Inbox from Rust's own database, so no value of it can hide one.

## 4. Behaviour

**Stored state.** `archived?: true`; absent means not archived. Unarchiving deletes the field. Archiving does not
change `updatedMs` or `pinned`.

**Sending unarchives.** `admitNow` (`runtime-js/src/harness-adapter.ts`) clears the field in the commit that admits the
message, so the two cannot disagree after a crash. Only a message from the composer does this. A scheduled or extension
run, an answer to an approval or a question, Retry, and a tap on an assistant-made screen do not.

**Start.** `newest()` picks the conversation shown at a cold start. It prefers one that is not archived, and takes an
archived one only when there is no other. A runtime that restarts while the app is open keeps the conversation on screen.

**Drawer.** Archived rows are left out.

**Chats page.**

- A `FilterChip`, "Archived (3)", sits under the search box. Selected, the page lists only archived conversations. The
  chip is absent while there are none, and the page then goes back to the default list.
- When every conversation is archived, the default list reads "Every conversation is archived."
- With text in the search box, the chip is hidden and everything is searched. Results that are not archived come first,
  under today's headings. Then comes a heading "Archived" with the archived matches, by title or by message.

**Row and menu actions.** Archive or Unarchive joins Rename and Pin in the row's long-press sheet (`conversationActions`,
shared by the drawer and the page) and Rename in the open conversation's menu. Archiving from a row shows a snackbar,
"Archived", with Undo.

**Open conversation.** Archiving it leaves it open. Chat shows a line above the composer: "This conversation is
archived." with an Unarchive button. The line follows the pushed list, so it goes away when a message is sent.

**Search order** (`runtime-js/src/pidroid/conversations.ts`, `search`). Conversations that are not archived are scanned
first, then archived ones, each group latest first. This is a stable partition of the list, and it matters beyond
order: the search budget (16 Mi characters) and the hit limits (50 in the app, 10 for the tool) are spent on
conversations that are not archived first.

**Assistant's tools** (`past-conversations`). Reach and permissions are unchanged. The text shows
`id 12 (2026-12-01, archived): <title>`, and the values for scripts gain `archived`. The description of
`search_conversations` says that archived conversations come last.

**Requirement 6 needs no code.** Approvals, questions, failed runs, notifications and schedules do not read the list's
display fields. A test pins this.

## 5. New surface

| Kind | Change |
|---|---|
| Stored format | `archived?: true` on a row of `pidroid.conversations`; the document stays at version 1 |
| `pidroid:conversations` | `ListedConversation.archived: boolean`; `search` returns archived conversations last. `list` keeps its order |
| Tool output | `archived: boolean` on each conversation of `search_conversations`, and on the result of `read_conversation` |
| Bridge (Dart to Rust) | `UiConversationMeta.archived: bool`; `set_conversation_meta(id, title, pinned, archived)` |
| Host function | `ui_conversations`: an optional `archived` on a row, `false` when absent. No new function |

No new permission, grant kind, manifest key, host function or `pidroid:*` export.

**`INTERFACE_VERSION` stays 13.** The pin covers host-function names and the wire types
(`core/pidroid-core/tests/interface_pin.rs`), and neither changes. 2.5.0 has 12, so the 2.6.0 update already re-tests
installed extensions.

## 6. Data

- **Update from 2.5.0:** no migration. Rows without the field are not archived. The optional `folder` field of the same
  row works the same way.
- **Backup and restore:** the field is in `db/harness.db`, which is copied whole.
- **Lost rows:** the scan for conversations without a row (`recover.ts`) brings them back unarchived. Archiving keeps the
  row, so the scan does not affect it.
- **Size:** 16 bytes for each archived row, from the 1 MiB that `MAX_LIST_BYTES` leaves for what rows gain. That is
  room to archive about 65,000 conversations in a list that is already full. No new limit.
- **Delete (pid-j4j6):** adds its action to the same sheet, so the archived list offers it with no more work.

## 7. Tasks

One pull request, in this order:

1. **Runtime:** the field, `setMeta`, `newest`, the push, and clearing it in `admitNow`. `ListedConversation.archived`,
   the search order, both tools, and the `pidroid:conversations` row of `runtime-js/agent-docs/docs/extensions.md`.
   Tests: `conversation-meta`, `conversation-search`, `past-conversations`.
2. **Core:** the row parser, `UiConversationMeta`, `set_conversation_meta` and its callers (`jni/debug.rs`), and the
   regenerated bridge. Tests:
   - `conversations.rs`: archive, restart, send unarchives, start prefers one that is not archived, and an approval in
     an archived conversation is still in the Inbox.
   - `backup.rs`: the state survives a backup and restore, and the 2.5.0 fixture opens with nothing archived.
3. **UI:** the sheet, menu, chip, search section, line and drawer filter. Widget tests for each.
4. **Emulator:** the ticket's acceptance criteria, with a screenshot of each changed screen for the product manager.

## 8. Decisions

Made here, for the product manager to confirm or change:

| # | Question | Decision |
|---|---|---|
| 1 | What counts as sending a message? | Only the composer. A tap on a screen pinned to Home does not unarchive, so an archived chat can keep a pinned tracker in use |
| 2 | What happens to the open conversation when it is archived? | It stays open, with the line and Unarchive |
| 3 | Where is the switch? | On the Chats page only. The drawer hides archived conversations and has no switch |
| 4 | How are archived search results marked? | By their own "Archived" section at the end. An archived title match therefore comes after a message match that is not archived |
| 5 | Is a pinned conversation still pinned when archived? | Yes. It is hidden from the default list, and it is first in the archived list |
| 6 | Can a conversation with work running or waiting be archived? | Yes, with no warning. The work goes on, and what needs the user is in the Inbox |
| 7 | Is there an Undo after archiving from a row? | Yes, in a snackbar. It is not in the requirements |
| 8 | What opens at a cold start? | The latest conversation that is not archived; an archived one only when all are |
