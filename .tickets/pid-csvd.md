---
id: pid-csvd
status: open
deps: []
links: [pid-cuid]
created: 2026-12-23T19:31:39Z
type: bug
priority: 3
tags: [tests, core, flaky]
---
# Flaky under load: ext_blocked dismissed_notice_stays_dismissed close timeout

In a full scripts/test.sh run on 2026-12-19 (76 min, loaded cloud box), ext_blocked dismissed_notice_stays_dismissed failed at tests/ext_blocked.rs:259 with Agent(CloseTimeout("calls in flight did not finish")) on shutdown, and passed alone. Not seen in CI since. On 2026-12-23 it passed 24 of 24 runs, 8 at once on a 4-core session (25-32 s each), so there is no reproduction and no root cause yet. Split from pid-cuid, whose bundle memory-cap test was a separate bug. Next time it fails, keep the full output: which close timed out (the app's shutdown or the bare agent's close) and which calls were in flight.

## Acceptance Criteria

A root cause is found and fixed, or it passes in three consecutive full suite runs on CI.

