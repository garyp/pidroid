---
id: pid-s7mw
status: open
deps: [pid-4lju]
links: []
created: 2026-12-21T14:22:23Z
type: chore
priority: 1
parent: pid-ao7l
tags: [release-ci, core, tests]
---
# Capture the data-dir fixture at v2.0.0

From 2.0.0 on, an update between releases keeps the user's data (AGENTS.md 'Data compatibility', owner 2026-12-21). At the tag, run bash scripts/capture-datadir-fixture.sh 2.0.0 into core/pidroid-core/tests/fixtures/datadir-2.0.0/ (never overwriting an older fixture), commit it, and record every format version constant, so a later format change shows up as a failing open of the 2.0.0 fixture and gets a migration. docs/release/checklist.md section 3.

## Acceptance Criteria

The 2.0.0 fixture is committed and a test opens it.

