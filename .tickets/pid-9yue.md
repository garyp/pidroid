---
id: pid-9yue
status: closed
deps: []
links: [pid-6sst]
created: 2026-12-29T13:53:42Z
type: bug
priority: 1
parent: pid-4lgq
tags: [limits, owner-observations, ui, core, runtime-js, release-2-6]
---
# Keep all chat history and every conversation reachable

Load earlier stops at 1,000 held entries or 16 MiB (core/pidroid-core/src/ui/conversation.rs); the 501st conversation drops the oldest from the list while its data stays on disk, and it then cannot be opened from the UI (runtime-js/src/core/conversation-meta/index.ts, trim; checked in review: an unlisted id is refused); messages over 256 KiB are cut with no notice. Page a movable window instead. pid-zqbb covers the search-jump case. Source: docs/superpowers/references/2026-12-29-limits-audit.md.

## Acceptance Criteria

Any entry of any conversation can be reached, and no text is cut without a way to read it.


## Notes

**2026-12-29T16:19:30Z**

Release notes for 2.6.0: conversations that the old 500-conversation cap dropped from the list come back after the update, titled from their first message (a title the user had typed, and a pin, are lost).

**2026-12-29T16:19:30Z**

Done: the window moves both ways and a search jump reaches any match (closes pid-zqbb); Show all reads a cut message whole; the list keeps every row. The list part does not fully meet decision 40: it is still held and pushed whole, with a ceiling of 15 MiB of rows (the store's 16 MiB value limit, lower than the 32 MiB message the design assumed), and a new chat is refused there. Keep with reason, measured; paging is pid-6sst.
