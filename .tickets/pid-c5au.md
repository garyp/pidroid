---
id: pid-c5au
status: in_progress
deps: [pid-qabj]
links: [pid-9r3c]
created: 2026-12-28T13:05:09Z
type: task
priority: 3
tags: [core, owner-observations, release-2-6]
---
# Reviewed change, step 3: move PiDroid's own-code proposals onto the shared review

Build step 3 of docs/superpowers/specs/2026-12-28-reviewed-change-design.md: the own-code kind (section 5), with propose_source_change on the shared review and the build and start-up check, watchdog, fallback and set-aside handling unchanged. The riskiest move for the least gain, so it comes last and is needed only before PiDroid's own packages (pid-m75h).

## Acceptance Criteria

The own-code journeys pass unchanged on the shared review, and an update keeps or withdraws a waiting source proposal with a notice.

