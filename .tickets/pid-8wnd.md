---
id: pid-8wnd
status: closed
deps: []
links: []
created: 2026-12-25T09:41:39Z
type: bug
priority: 1
parent: pid-40lr
tags: [daily-reliability, runtime-js, core, a2ui]
---
# Let code mode scripts update pinned UIs

A render_ui made by a codemode script (tools.render_ui) cannot update the surface's pinned copy on Home: the result says 'Home copies not updated: CapabilityDenied: call belongs to codemode'. recordCodemodeRenders (runtime-js/src/builtins/a2ui/index.ts) calls surface_apply as a2ui with the codemode call's lease, and attributed_ext refuses the mismatch. Regression in 2.1.0 (pid-z0h7). Reported by the owner (2026-12-25) with a daily scheduled script that refreshes a pinned summary.

## Acceptance Criteria

A script's render_ui updates the pinned copy, from a user message and from a scheduled run, in Rust integration tests and on an emulator; another extension's lease is still refused by surface_apply.


## Notes

**2026-12-25T11:07:34Z**

Fixed in PR 206. Emulator (2026-12-25): on the fixed debug build a script updated the pinned surface on Home from a user message and from a scheduled run; on 2.1.0 the refusal reproduced, and deleteSurface plus create in one direct render_ui call kept and updated the pin.
