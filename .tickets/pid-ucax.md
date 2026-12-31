---
id: pid-ucax
status: in_progress
deps: []
links: []
created: 2026-12-31T01:23:05Z
type: bug
priority: 2
tags: [core, runtime-js, ux, release-2-7]
---
# Say that storage is full when a run fails on a filling disk, not 'Connection error.: BudgetExceeded'

Seen on an emulator (2026-12-31): a run while the disk fills shows the raw "Connection error.: BudgetExceeded: ... database or disk is full". The model budget (core/pidroid-core/src/egress/mod.rs, ModelBudget) cannot write its database and the request is refused. 2.5.0 has the same budget; whether it says the same there was not run.

## Acceptance Criteria

The run says in plain words that the phone's storage is full.

