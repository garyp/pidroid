---
id: pid-395t
status: closed
deps: []
links: []
created: 2026-12-14T03:15:50Z
type: chore
priority: 2
tags: [tests, flaky, release-2-5]
---
# Flaky adversarial_boundary start_answer_names_this_build

Failed once and passed on retry in the Phase 7 phase-end run (run 6). Not investigated.


## Notes

**2026-12-15T03:01:23Z**

2026-12-15: tests that sleep and then expect an event can wait for it instead: core/pidroid-core/tests/common/gate.rs has Gate (a host function that parks JS until released and says when JS has reached it) and eventually (retry a probe until it reports). See runtime_limits.rs and runtime_basic.rs. Consider before adding the test to the timing group.

**2026-12-15T03:12:33Z**

2026-12-15: not reproduced: 25 stress iterations at -j96, and 12 with 48 busy-loop processes running. The earlier note about gate.rs was a suggestion; whether it applies is not established.

**2026-12-27T21:41:14Z**

2026-12-27 cause: a refused start returns once the reader thread sends its verdict, before that thread kills the child, and a second die() does not wait. The test now waits for the kill. Reproduced by delaying the kill 100 ms.
