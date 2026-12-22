---
id: pid-n3ce
status: open
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: task
priority: 3
tags: [phase-8, review, core, runtime-js, security, design]
---
# Attribute pidroid:ui calls made inside run handlers by the run's lease

Two attribution gaps within the documented trust model (`runtime-js/agent-docs/docs/extension-ui.md`, "Trust", line 102):
- The run's route token is in plain text in the run task's input.
- `pidroid:ui` calls made inside handlers (`setSlot`, `updateSlot`) are attributed by the module's own claim, not by the run's lease (spec section 5.7, `docs/superpowers/specs/2026-12-17-pidroid-v2-phase8-extension-surfaces-design.md`). A hostile extension could claim another's name there.

To do better, give `RunContext` a Durable context (or accept `ctx.signal`) in `setSlot` / `updateSlot` so the run's lease attributes the call. Needs a short design first.

## Acceptance Criteria

A design note (in the spec or a decision doc) says whether and how handler calls are attributed by lease; if built, a test shows an extension cannot set another's slot from inside a handler.
