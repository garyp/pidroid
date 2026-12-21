---
id: pid-pczk
status: open
deps: [pid-3q46]
links: [pid-ep0o, pid-9rlh]
created: 2026-12-19T00:00:00Z
type: bug
priority: 2
tags: [phase-8, review, core, runtime-js]
---
# Keep the old version's pidroid:ui handlers when a hot load fails

**Problem:** when `hot_load` of a new extension version fails (`core/pidroid-core/src/agent.rs:5212`, arm `Loaded::Failed`, :5249), the old version stays active but without its `pidroid:ui` handlers (commands, `onAction`): the new module's registration replaced or cleared them (`runtime-js/src/pidroid/ui.ts`, `commandHandlers` and the action handlers).

**Effect:** rare, since tests run before activation. A command or tap of the old version shows an error snackbar until a restart reloads it.

**Covers what its neighbours do not:** handlers only. pid-ep0o covers the slot surfaces left by the same failed hot load, pid-9rlh the boot-time keep-only case. A fix to the failed-hot-load path may cover pczk and ep0o together.

**Fix:** register the new version's handlers only once its load succeeds, or re-register the old version's on failure.

## Acceptance Criteria

A test: an active version with a command; hot-load an upgrade that registers a command and then throws. The old version's command still runs.
