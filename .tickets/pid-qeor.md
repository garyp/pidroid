---
id: pid-qeor
status: closed
deps: []
links: [pid-6fcr, pid-xc34, pid-sxfi]
created: 2026-12-30T05:08:10Z
type: feature
priority: 3
tags: [ux, runtime-js, ui, owner-observations]
---
# Show every matching message in a conversation search, not only the newest

Searching chats returns one result per conversation, for its newest matching message (runtime-js/src/pidroid/conversations.ts, searchConversationText, pick "latest"; the excerpt and the jump both point there). Earlier matches in the same conversation can't be found or jumped to from the results. Found in the follow-ups to PR 429 (pid-9yue). Related: pid-xc34 (search of conversation bodies, an owner request), pid-jly5 (open a result at the match), pid-6fcr (the search budget).

## Acceptance Criteria

The user can reach each matching message of a conversation from search, or the results say there are more.


## Notes

**2026-12-30T15:21:37Z**

Done: each message-text result has a line that opens to its other matching entries, 20 at a time, newest first. A match is one entry. Title-matched results are unchanged (pid-sxfi). Plan: docs/superpowers/plans/2026-12-30-every-match-in-a-conversation-search.md.
