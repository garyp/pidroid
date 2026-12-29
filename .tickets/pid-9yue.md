---
id: pid-9yue
status: in_progress
deps: []
links: []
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

