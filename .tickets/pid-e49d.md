---
id: pid-e49d
status: open
deps: []
links: []
created: 2026-12-30T10:04:07Z
type: chore
priority: 1
tags: [tests, release-2-6]
---
# 2.6.0 release run: include the approval-card journeys

PR 460 (pid-c4ex: a cut approval card gets 'Show all') changed the approval card and was merged without running the device journeys, under the lean pre-merge rule. So the 2.6.0 release run (docs/release/checklist.md) must run the journeys that look at approval cards (docs/agent-memory/journey-subsets.md) and may not skip them as unaffected. Source: the coordinator, 2026-12-30.

## Acceptance Criteria

The approval-card journeys ran on the 2.6.0 release commit and passed, and the release record names them.

