---
id: pid-zqbb
status: closed
deps: []
links: []
created: 2026-12-28T08:26:18Z
type: feature
priority: 4
tags: [ux, ui, limits]
---
# Reach a search match beyond the held history limit

A search result older than the 1,000 entries or 16 MiB the feed holds opens with a notice instead of at the match (pid-jly5, docs/superpowers/plans/2026-12-28-conversation-search-polish.md). A detached window around the match would reach it.


## Notes

**2026-12-29T16:19:30Z**

Fixed by pid-9yue: the window jumps to the match (core/pidroid-core/tests/conversation_search.rs a_match_beyond_the_held_limit_is_reached).
