---
id: pid-rlr3
status: closed
deps: [pid-c59s]
links: [pid-vys6, pid-8msw, pid-xnk7]
created: 2026-12-15T04:33:23Z
type: bug
priority: 2
tags: [runtime-js, core, phase-7c, review]
---
# Show the tickets prompt line without a standing folder grant

The section's .tickets/ probe (runtime-js/src/builtins/tickets/index.ts) reads the VFS outside a tool call. Rust allows it only when the user has a standing grant on the folder; with a per-call approval there is no live call, so the read is refused without a card and the line never shows. core/pidroid-core/tests/tickets_tool.rs passes because it grants the folder. Found by the Phase 7c final review (2026-12-15). Options: record whether .tickets/ exists during the git call itself (inside the approved call), or have the git built-in check for .tickets/ after a clone.


## Notes

**2026-12-15T15:45:04Z**

Moot: reads under /files and /workspace are allowed by default, and the tickets section reads the conversation's folder through input.env, so it needs no grant (spec docs/superpowers/specs/2026-12-15-pidroid-v2-conversation-folder-design.md).
