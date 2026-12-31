---
id: pid-kisq
status: in_progress
deps: []
links: [pid-gci3]
created: 2026-12-31T15:57:05Z
type: chore
priority: 2
tags: [tooling, tests, release-2-7]
---
# Run the no-hooks lib tests before a merge that changes the core

2.6.0 retrospective (pid-fjb4). Two tests from PRs 466 and 493 failed only in the release's no-hooks pass (fix in PR 500, open at the time of writing, pid-30cq). Measure the added build time first. Related: pid-gci3 (a runtime-js change that breaks a Rust test; it left main failing 18:57-20:21 on 12-30).

## Acceptance Criteria

Such a failure shows before the merge, or the ticket records why the cost is too high.

