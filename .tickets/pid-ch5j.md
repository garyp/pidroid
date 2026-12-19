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
# Phase 8 run lifecycle failure paths

- Agent::stop_turn returns early (core/pidroid-core/src/agent.rs ~3164) and skips abortRuns in that case; sweep_runs (agent.rs:4728-4767) failing skips abort_outdated_runs. Records and leases are already ended, gates fail closed, and the next boot sweeps, so this is cleanliness only: make both run their remaining steps.
- Promise.race in runtime-js/src/builtins/ext-run/index.ts keeps a handler running after the pass parks on a dialog or stops; documented, its context is cancelled. Consider a wall-clock bound on a pass.
Source: Phase 8 final review, 2026-12-19 (deferred minors triage, epic pid-3q46). (T8 minors; I2 optional parts)

