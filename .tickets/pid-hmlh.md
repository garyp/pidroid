---
id: pid-hmlh
status: open
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: bug
priority: 2
tags: [phase-8, review, runtime-js, core, ux]
---
# Tell the user when a run is refused at its gate

A command or tap run whose gate refuses it fails silently: runtime-js/src/builtins/ext-run/index.ts (runHandler, the `gate.kind !== "run"` branch, around line 358) only does console.error. This happens when the run's route is expired or lost (60 s TTL; pending routes are in memory, so a process death between runExtension and the first gate loses it). No run row, no snackbar: the user tapped and nothing happened. Fix: have Rust send the failure notice when RunRoutes::bind returns None for a known conversation, or let run_extension report it. Source: Phase 8 final review, 2026-12-19 (docs/superpowers specs: extension UI surfaces, epic pid-3q46). (M3)

## Acceptance Criteria

A refused or lost route shows a snackbar naming the extension; test covers an expired route.

