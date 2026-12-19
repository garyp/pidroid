---
id: pid-rube
status: open
deps: [pid-d2n7]
links: []
created: 2026-12-19T14:21:39Z
type: feature
priority: 3
external-ref: gh-146
parent: pid-zjnl
tags: [phase-15, core, runtime-js]
---
# Scheduling: target "new" children with a reporter, and background subagents

The early slice delivers only into the creating conversation (target "this"). Add target "new": one scheduled child conversation per occurrence owned by the schedule task, the pidroid.reporter task that posts a pidroid.report input to the creating conversation, the sched:<taskId>:<n> request ids, and background subagents (the subagent tool's background: true) that reuse the anchor and reporter. Design: F4 item 2, F7, Phase 9 items 3, 4 and 6, OQ-5/10. Needs Phase 7's role loader.

