---
id: pid-6lfw
status: open
deps: [pid-rgmu]
links: []
created: 2026-12-31T16:50:55Z
type: task
priority: 2
parent: pid-sov5
tags: [phase-10, security, release-2-7, owner-observations, core]
---
# Trusted side split 2: one kernel record for each live call

Task 2 of docs/superpowers/plans/2026-12-31-trusted-side-split.md (design 4.3, 4.4, 4.5). Lease tokens, the bound input, stand-ins, what a call made, waiting host calls and aborts move from the Broker's separate maps to one record per call in broker/calls.rs, in place; ending a call stays one kernel transaction. No public signature changes.

## Acceptance Criteria

The existing broker, approvals, approved_input and ui_runs tests pass without an assertion changed; a reply for a call that has ended is dropped; every write to grants and approvals moves the revision, a DELETE without WHERE included; a gate whose call was meanwhile bound to another input files no card and lets nothing run.

