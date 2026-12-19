---
id: pid-j75v
status: open
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: bug
priority: 2
tags: [phase-8, review, core, ui, ux]
---
# Show failed runs as failed in the run row, not Done

ui/lib/conversation/run_row.dart:30 maps RunRowStatus.done to 'Done'; a run that failed (handler threw, gate refused, notice) is shown as Done because the run's outcome is not stored (core/pidroid-core/src/ui_runs.rs record ends at terminal). The failure snackbar now always shows (I4 fixed) but the row still reads Done afterwards. Store the outcome (done/failed/aborted) in the run record and show it. Spec §5.6. Source: Phase 8 final review, 2026-12-19 (docs/superpowers specs: extension UI surfaces, epic pid-3q46). (deferred Task 9 minor)

## Acceptance Criteria

A failed run's row reads Failed; a stored-format change follows the CLAUDE.md pre-release policy (bump version, no migration).

