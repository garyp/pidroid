---
id: pid-l6r4
status: open
deps: []
links: []
created: 2026-12-29T16:19:30Z
type: bug
priority: 4
parent: pid-4lgq
tags: [limits, ui, runtime-js]
---
# Show the tool calls of a reply past the 128th

A reply with more than 128 tool calls runs them all but shows rows for the first 128 only (runtime-js/src/ui-feed.ts MAX_TOOL_CALLS, core/pidroid-core/src/ui/conversation.rs). Limits audit, network and models row 46. Show '+N more' and load on demand (owner decision 37).

