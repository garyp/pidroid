---
id: pid-e49d
status: closed
deps: []
links: [pid-smi2]
created: 2026-12-30T10:04:07Z
type: chore
priority: 1
tags: [tests, release-2-6]
---
# 2.6.0 release run: include the approval-card journeys

PR 460 (pid-c4ex: a cut approval card gets 'Show all') changed the approval card and was merged without running the device journeys, under the lean pre-merge rule. So the 2.6.0 release run (docs/release/checklist.md) must run the journeys that look at approval cards (docs/agent-memory/journey-subsets.md) and may not skip them as unaffected. Source: the coordinator, 2026-12-30.

## Acceptance Criteria

The approval-card journeys ran on the 2.6.0 release commit and passed, and the release record names them.


## Notes

**2026-12-31T10:11:56Z**

2.6.0 device checks on bf390d55 (2026-12-31): all ui journeys that answer approval cards passed except mcp_server_add_and_call, which stopped before its add_note card (test problem, pid-smi2). With only its search query changed, a diagnostic run passed it, card included. Left open: whether that is enough is the release's call.

**2026-12-31T16:06:28Z**

All approval-card journeys passed on bf390d55 (the released commit differs only in changelog, known limits and versionName) except mcp_server_add_and_call, which passed there with only its search query corrected. That correction is on main (PR 500).
