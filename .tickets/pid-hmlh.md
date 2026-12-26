---
id: pid-hmlh
status: closed
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: bug
priority: 2
parent: pid-40lr
tags: [phase-8, review, runtime-js, core, ux, daily-reliability]
---
# Tell the user when a run is refused at its gate

A command or tap run whose gate refuses it fails silently: runtime-js/src/builtins/ext-run/index.ts (runHandler, the `gate.kind !== "run"` branch, around line 358) only does console.error. This happens when the run's route is expired or lost (60 s TTL; pending routes are in memory, so a process death between runExtension and the first gate loses it). No run row, no snackbar: the user tapped and nothing happened. Fix: have Rust send the failure notice when RunRoutes::bind returns None for a known conversation, or let run_extension report it. Source: Phase 8 final review, 2026-12-19 (docs/superpowers specs: extension UI surfaces, epic pid-3q46).

## Acceptance Criteria

- When a command or tap run is refused because its route expired, was lost with the process, or does not match, a snackbar names the extension and says that it did not run and to try again.
- Rust words the message. It shows a name only when it is an installed extension or a built-in; otherwise the message names none.
- One refused run gives one message, and a run that starts normally gives none.
- Tests: an expired route, and a route lost when the process ended. The snackbar is shown once on a run.cloud emulator.

## Notes

**2026-12-24T21:50:00Z**

Picked for 2.2.0 (product, 2026-12-24). The code has moved: the refused branch is in runtime-js/src/runs/lifecycle.ts (runHandler, `gate.kind !== "run"`), and the route is bound in core/pidroid-core/src/broker/approvals.rs through RunRoutes::bind (core/pidroid-core/src/ui_runs.rs). Showing the run as Failed in its row is pid-j75v, not this ticket. No stored format changes. PRs 184, 187 and 188 touch the two Rust files in other places, and pid-kdt0 probably approvals.rs, so keep edits small.

**2026-12-26T14:49:46Z**

Done in PR #195, released in v2.2.0: Rust words the snackbar, naming only a built-in or installed extension; tests cover an expired and a lost route; shown once on a run.cloud emulator (with a build that refused every route; the lost-process path by test only).
