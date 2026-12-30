---
id: pid-5ncb
status: closed
deps: []
links: [pid-j4j6]
created: 2026-12-29T13:45:27Z
type: feature
priority: 2
tags: [ui, core, runtime-js, ux, owner-observations, release-2-6]
---
# Archive conversations

Owner, 2026-12-29: "add the ability to archive conversations. This is needed especially since we can't delete conversations yet, even though it will still be useful even after deletion is added. Archived conversations shouldn't show up by default in the conversation list, but there should be some way in the UI to switch to seeing them. And conversation search should search archived conversations also, but it should prioritize non-archived conversations if that's simple to do. You should, of course, also be able to unarchive a conversation."

Product requirements (product manager, 2026-12-29):
1. Archive from a conversation's row in the list and from the open conversation's menu. Unarchive in the same two places.
2. The list hides archived conversations by default. One control on the list switches to the archived ones and back; it shows how many there are, and is absent when there are none.
3. Search in the list covers archived conversations too. Results from conversations that are not archived come first, if that is simple; archived results are marked as archived.
4. The assistant's search_conversations and read_conversation tools still reach archived conversations, with the same permissions as today, and their results say which are archived.
5. An archived conversation opens and reads as usual, with a line saying it is archived and an Unarchive action. Sending a message in it unarchives it.
6. Archiving never hides something that needs the user: an approval, a question or a failed run in an archived conversation still shows in the Inbox and as a notification. A scheduled run in it still runs.
7. Archiving deletes nothing: files, pins and the conversation's folder stay. Backups and restores keep the archived state. An update from 2.5.0 leaves every conversation unarchived.
8. Separate from deleting (pid-j4j6, which waits on upstream Pi Durable). When delete arrives, the archived list offers it too.
For the architect: check upstream Pi Durable for an archive or hidden state on a conversation before storing our own (AGENTS.md, Check upstream before building).

## Acceptance Criteria

On an emulator: archive and unarchive from both places; the default list hides archived ones and the switch shows them; search finds an archived conversation after the others and marks it; an approval in an archived conversation still reaches the Inbox; the state survives a restart and a backup and restore.


## Notes

**2026-12-29T16:19:30Z**

From pid-9yue's review: a start lists every conversation of one's own that has messages and no row (runtime-js/src/core/conversation-meta/recover.ts), and nothing deletes a conversation today. When delete or archive is built, deleting must remove the conversation record itself, or this scan brings it back; an archived conversation keeps its row.

**2026-12-30T08:36:04Z**

Built as designed (docs/superpowers/specs/2026-12-30-archive-conversations.md). One addition: archiving a row from the drawer closes the drawer, which would otherwise cover the snackbar's Undo. Checked on a run.cloud emulator: archive and unarchive from row and menu, chip, search's Archived section, send unarchives, approval in an archived conversation in the Inbox, scheduled run there runs and leaves it archived, state kept over a restart and a backup and restore. Journeys run: conversations_manage, conversation_save_markdown and their chains (8 passed).
