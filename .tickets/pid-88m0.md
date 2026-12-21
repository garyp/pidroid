---
id: pid-88m0
status: closed
deps: [pid-d2n7]
links: []
created: 2026-12-19T14:36:24Z
type: task
priority: 3
parent: pid-zjnl
tags: [phase-15, review, ux]
---
# Schedule card shows the resolved local run time

The schedule card's When row is the agent's literal `at` (index.ts, tools.ts whenText). For an `at` with Z or an offset the user approves a UTC or foreign-zone time and may read it as local; for a local time in a DST gap the card says 02:30 but the schedule runs at 03:30. Decision 3 allows the literal, so it was accepted for the early slice. Source: final review of PR #146, M3. Fix: resolve the time before the card (an async declaration, or a second row 'Runs at <local> <zone>' filled by Rust from the same jiff calls), or refuse Z and offsets from the model and accept only local times or `after`.

## Acceptance Criteria

The card shows the local time and zone the schedule will run at.


## Notes

**2026-12-20T16:23:57Z**

Took the ticket's second option: at accepts only a local wall time (YYYY-MM-DDTHH:MM, no Z or offset), the card's When row says '(your local time)', and a local time in a DST gap is refused naming the next valid time. Z and offsets are refused before any card is shown.
