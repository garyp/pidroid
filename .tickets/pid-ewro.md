---
id: pid-ewro
status: open
deps: []
links: []
created: 2026-12-27T21:41:15Z
type: bug
priority: 2
tags: [tests, flaky, core]
---
# Find why codemode_waiting_on_card_suspends_before_the_service_stops saw the service stop early

core/pidroid-core/tests/codemode.rs:1443 failed once on 2026-12-27 ('the service stopped before the agent was closed') in a run of the codemode module on a 4-CPU cloud host; then 40 of 40 passed alone and it passed in the full run. Not diagnosed: find out whether the plan can drop the service before the suspend close returns (an app bug) or the test reads an earlier plan.

## Acceptance Criteria

Cause recorded, and fixed.

