---
id: pid-i9ny
status: open
deps: []
links: []
created: 2026-12-14T04:27:28Z
type: chore
priority: 3
tags: [core, docs]
---
# Drop the process labels left in ext/mod.rs and export.rs comments

Two comments still carry plan labels from before Phase 7: core/pidroid-core/src/ext/mod.rs ('plan 2a P13') and core/pidroid-core/src/export.rs ('restore threat model of Task 17'). Rewrite them per CLAUDE.md 'Code comments'. Found in the Phase 7 comment cleanup.

