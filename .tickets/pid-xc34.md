---
id: pid-xc34
status: closed
deps: []
links: [pid-0ec5, pid-n7fh, pid-qeor]
created: 2026-12-18T15:03:36Z
type: feature
priority: 3
tags: [ui, ux, core, owner-observations, release-2-5]
---
# Search conversation bodies, with title hits ranked first

Owner request (2026-12-18), related to the full-screen conversation list: "currently the search only searches titles. It would be nice if it would also search the conversation body. But the results should prioritize title hits over body hits."

Today search is a client-side title filter (ui/lib/shell_drawer.dart). Titles are only the first non-blank line of the first user text, cleaned and cut to 60 characters (runtime-js/src/builtins/conversation-meta/index.ts), so a phrase from a later message can never be found.

Wanted: search that also matches message text, with title matches ranked above body-only matches. Open questions: whether tool output and thinking are searched (user and assistant text seem the more useful corpus), whether results show an excerpt and how much, how matches combine with pinned/recent ordering, and whether search must work while the runtime is not running.

Pointers: transcripts are Pi Durable's, in harness.db's entries table (schema noted in core/pidroid-core/src/ui/export_bug.rs); Rust already opens that database read-only for exports, and the UI gets conversation ids and titles from Gateway.conversations. Upstream pi-durable may offer a supported read path; check its current docs first. Excerpts are transcript text, so they are untrusted: plain text, no Markdown or links.

Acceptance: a phrase that appears only in an assistant reply finds that conversation with an excerpt showing it; a query that also matches a title lists title matches first, then body matches; excerpts are plain text and capped; the list still works if search fails.


## Notes

**2026-12-27T22:55:28Z**

Shipped: title matches first, then conversations matching in messages with the latest matching message. Searching, failure and partial lines are covered by widget tests; the emulator run shows both groups, two words, no results.

**2026-12-27T23:09:56Z**

A long search does not hold up other runtime calls: calls run concurrently (a submit stays open while approvals and stops are delivered). It does hold the agent's read lock, so a restart waits for it; the search budget bounds that.
