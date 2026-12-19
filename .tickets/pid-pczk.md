---
id: pid-pczk
status: open
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: bug
priority: 2
tags: [phase-8, review, core, runtime-js]
---
# Keep the old version's pidroid:ui handlers when a hot load fails

When hot_load of a new extension version fails (core/pidroid-core/src/agent.rs hot_load, around line 5225-5260), the old version is left active but without its pidroid:ui handlers (commands, onAction) because the new module's registration replaced or cleared them. Rare, since tests run before activation; it shows as an error snackbar and a restart heals it. Fix: re-register the old version's handlers on failure, or register the new version's only once its load succeeds. Source: Phase 8 final review, 2026-12-19 (docs/superpowers specs: extension UI surfaces, epic pid-3q46). (deferred Task 7 minor)

