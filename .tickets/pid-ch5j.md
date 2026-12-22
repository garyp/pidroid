---
id: pid-ch5j
status: open
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: chore
priority: 3
tags: [phase-8, review, core, runtime-js]
---
# Make the run-abort cleanup steps independent of each other

Two cleanup paths skip their remaining steps when an earlier one fails. Records and leases are already ended, gates fail closed and the next boot sweeps, so this is tidiness only.

- `Agent::stop_turn` (`core/pidroid-core/src/agent.rs:3138`): when `stopConversation` answers with a runtime `Js` error, the `ended` block returns early (:3157-3160) and the `abortRuns` call (:3164) never runs for the conversation's runs. Make the abort of those runs run anyway.
- `sweep_runs` (`agent.rs:4728`): when `liveRuns` fails to answer, or its answer or the stored-runs read fails, it returns early (:4738, :4742, :4749) and `abort_outdated_runs` (:4767) is skipped. Make the outdated-run abort run even then.
- The run runner (`runtime-js/src/runs/lifecycle.ts (runHandler)`) races the handler against a halt and a dialog park with `Promise.race`. A handler keeps running after the pass parks on a dialog or stops; the docs say so and its context is cancelled. Consider a wall-clock bound on a pass.

## Acceptance Criteria

Both Rust paths run their remaining steps after a failing one (a test with a failing `stopConversation` or `liveRuns` shows `abortRuns` / `abort_outdated_runs` still called). The wall-clock bound is decided: done, or struck with a reason in a note.
