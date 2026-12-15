---
id: pid-qhj6
status: open
deps: [pid-ba05]
links: []
created: 2026-12-14T12:25:20Z
type: feature
priority: 3
tags: [runtime-js, core]
---
# Propose own-code changes from a git clone

With the Phase 7b git extension, the agent could edit runtime-js in the clone (/files/repos/pidroid) and hand the change to the overlay through propose_source_change, so it works on the real repo with history while Rust's build, smoke and approval gate stays. A possible follow-up: open_pull_request pushing through the clone instead of the Git Data API (little gain). Design: docs/superpowers/specs/2026-12-14-pidroid-v2-git-and-tickets-design.md, 'Editing PiDroid's own code'.

