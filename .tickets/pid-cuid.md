---
id: pid-cuid
status: open
deps: []
links: [pid-ujws]
created: 2026-12-19T16:19:35Z
type: bug
priority: 3
tags: [tests, core, flaky]
---
# Flaky under full-suite load: bundle memory-cap kill and dismissed-notice shutdown

In a full scripts/test.sh run on 2026-12-19 (76 min, loaded cloud box), two tests failed and then passed when run alone: bundle_op bundle_killed_by_memory_cap_is_killed_not_refused got Err(Unavailable("timed out")) instead of Err(Killed) (a different symptom from the closed pid-ujws thread-pool cause), and ext_blocked dismissed_notice_stays_dismissed failed at tests/ext_blocked.rs:259 with Agent(CloseTimeout("calls in flight did not finish")) on shutdown. Likely fixed time budgets under CPU contention; see docs/agent-memory/test-timing.md.

## Acceptance Criteria

Both pass in three consecutive full scripts/test.sh runs, or their time budgets scale with load as test-timing.md describes.

