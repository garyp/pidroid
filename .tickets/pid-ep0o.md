---
id: pid-ep0o
status: open
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: bug
priority: 2
tags: [phase-8, review, core]
---
# Clear a version's slot surfaces when its hot activation fails

Since load_version lets a top-level setSlot succeed (final-fix 8121df7), a hot_load that fails after setSlot ran leaves those surfaces in place: core/pidroid-core/src/agent.rs hot_load, the Loaded::Failed arm (blame -> record_failure for a non-active version, which does not run clear_slots; around line 5216-5245). On a first install the failed extension's surfaces show (taps fail) until the next boot's keep-only drops them; on an upgrade they overwrite the still-active old version's surfaces under the same name. Fix: clear the name's slots on a failed hot load when the name was newly known, or have the old version re-set its surfaces. Source: Phase 8 final re-review, 2026-12-19 (final-rereview.md, new breakage, minor).

