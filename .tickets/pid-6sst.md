---
id: pid-6sst
status: open
deps: []
links: [pid-9yue]
created: 2026-12-29T16:19:30Z
type: task
priority: 3
parent: pid-4lgq
tags: [limits, core, runtime-js, ui]
---
# Page the conversation list

The conversation list is one Pi Durable session document, held in memory and pushed to the app whole (pid-9yue). No row is dropped, and it holds up to 15 MiB of rows (runtime-js/src/core/conversation-meta/index.ts MAX_LIST_BYTES), so it does not fully meet owner decision 40. At that ceiling a new chat is refused with "The chat list is full, so a new chat can't be started."

Resource the ceiling protects: the store's limit on one value, 16 MiB (MAX_VALUE_LENGTH, core/pidroid-core/src/storage). A checkpoint of the list document is one value, so a list past it could not be saved at all. The 1 MiB under it is for what existing rows gain (a rename, a first title, a folder). Lifting the ceiling means the list no longer being one value. Page it, or keep rows in a table, when the numbers ask for it. The ceiling also shows in the software architect's review of pid-9yue.

Measured on a desktop at 10,000 rows (2026-12-29, short titles, 1.09 MB of rows):
- commit of a rename (a touch with the list write), in-process release build: median 77 ms, max 149 ms over 80;
- the same touch in Node on node:sqlite: median 2 ms, max 13 ms (200 commits, checkpoints included);
- serializing a push (Node): 5 ms; writing all 10,000 rows in one commit (release build): 174 ms;
- creating a conversation (Node): 44 ms median (the full-list check serializes the list past 7,680 rows);
- scan for conversations without a row, all listed (Node): 21 ms; listing 10,000 of them again: 1.2 s.
None measured on a phone.

## Acceptance Criteria

The list's memory and write cost do not grow with every row, or the measured numbers say they need not.

## Notes

**2026-12-29T18:00:00Z**

Paging the list must keep the boot scan (runtime-js/src/core/conversation-meta/recover.ts) bringing back the conversations that have no row: it runs today and skips them only for want of room. Lifting the ceiling also removes the refusal (`ChatListFull` in conversation-meta, `AppError::ChatListFull`). The measured timings are above.

**2026-12-30T03:14:37Z**

The refusal at the ceiling does not cover boot recovery: recover.ts adds rows only while they fit, so if it finds more conversations without a row (dropped by an earlier build) than there is room for, the rest exist unlisted. Paging the list must list them all.

**2026-12-30T07:52:11Z**

From pid-5ncb (archive conversations): the UI hides archived rows and counts them for the Chats page's "Archived (N)" chip from the whole pushed list. Once the list is paged, the archived filter and the chip count must come from the source, and so must the drawer's filter and the search's archived-last order.
