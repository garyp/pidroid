---
id: pid-j75v
status: closed
deps: [pid-3q46, pid-40lr]
links: []
created: 2026-12-19T00:00:00Z
type: bug
priority: 2
parent: pid-2jly
tags: [phase-8, review, core, ui, ux, conversation-and-approvals]
---
# Show failed runs as failed in the run row, not Done

**Problem:** the conversation's run row maps every run that is not live and not waiting to `RunRowStatus.done`, which reads "Done" (`ui/lib/conversation/run_row.dart:20-31`). A run that failed (the handler threw, its gate refused it, or it ended with a failure notice) reads Done too, because the run's outcome is not stored: the run record ends at its terminal state (`core/pidroid-core/src/ui_runs.rs`). The failure snackbar does show (the run's failure message always shows, see `runtime-js/agent-docs/docs/extension-ui.md`), but the row still reads Done afterwards. Spec: `docs/superpowers/specs/2026-12-17-pidroid-v2-phase8-extension-surfaces-design.md` section 5.6.

**Fix:** store the outcome (done, failed, aborted) with the run's record and show it in the row.

## Acceptance Criteria

A run whose handler throws shows "Failed" in its row, and an aborted run shows "Stopped" (a widget test for each status). The outcome is an added transcript entry (`pidroid.ext-run-end`), so no stored format changes and nothing is migrated.

## Notes

**2026-12-24T15:46:39Z**

2.0.0 is released and run rows ship in 2.1.0, so the acceptance criteria ask for a migration from 2.1.0.

**2026-12-26T07:58:47Z**

2026-12-26 (2.3.0 planning): this ships after 2.2.0, so the migration is from the format 2.2.0 writes (AGENTS.md, Data compatibility: one migration from the last release). Before the merge, the migration's own test is enough; the update on an emulator is a release check (owner, 2026-12-26).

**2026-12-26T16:55:00Z**

The run task appends `pidroid.ext-run-end` in the commit that ends a failed or stopped run with a row. The policy.db schema is unchanged. Runs that failed on 2.2.0 or earlier keep reading Done, because their outcome was never stored: say so in the release notes.
