---
id: pid-08ul
status: open
deps: [pid-1l8y]
links: []
created: 2026-12-30T02:14:14Z
type: task
priority: 2
parent: pid-8far
tags: [core, owner-observations, limits, phase-9]
---
# Load an extension's built file in pieces, so only the engine heap limits it

An extension built with its npm packages may not have a built file over one runtime frame less 4 KiB (MAX_BUILT_FILE, about 16 MiB; core/runtime/src/wire.rs MAX_FRAME_BYTES). The frame size is our own constant, not the phone's, so under owner decision 40 it is a temporary limit (docs/superpowers/references/2026-12-29-limits-audit.md, Added since the audit). Have the runtime take a built file in pieces, and remove the limit. A module cannot be split, and code splitting is already on.

## Acceptance Criteria

A built file larger than one frame loads; the limit is gone from the build, the card and the audit.

