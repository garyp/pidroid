---
id: pid-90ni
status: open
deps: [pid-xefg]
links: []
created: 2026-12-13T09:01:04Z
type: chore
priority: 2
tags: [tests, flaky]
---
# Flaky egress abort tests

fetch_abort_cancels_card_unless_closing failed under load in the Phase 7 phase-end run (now runs with every CPU, core/.config/nextest.toml); abort_before_headers_cancels passed only on retry. The final review saw nothing pointing to a lost cancel, but the num-cpus change could hide one: make the timeout message record whether pending was non-empty and whether waiting_tasks was empty, and run it 100 times under stress.


## Notes

**2026-12-15T03:01:23Z**

2026-12-15: tests that sleep and then expect an event can wait for it instead: core/pidroid-core/tests/common/gate.rs has Gate (a host function that parks JS until released and says when JS has reached it) and eventually (retry a probe until it reports). See runtime_limits.rs and runtime_basic.rs. Consider before adding the test to the timing group.

**2026-12-15T03:12:33Z**

2026-12-15: reproduced under load: 48 busy-loop processes on a 24-core host plus 'cargo nextest run --stress-count 12 -j 96' of the four tests in this ticket failed fetch_abort_cancels_card_unless_closing in 1 of 12 iterations (panic at core/pidroid-core/tests/egress.rs:2285). Without the hogs, 25 iterations at -j96 all passed. Not yet checked whether it is a sleep-ordering problem (the Gate helper in tests/common/gate.rs does not obviously apply). Use this recipe to confirm a fix.
