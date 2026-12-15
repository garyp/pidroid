---
id: pid-n7ou
status: open
deps: []
links: []
created: 2026-12-11T20:34:20Z
type: chore
priority: 2
tags: [tests, flaky]
---
# Flaky adversarial_mcp rug_pull_asks_again

`adversarial_mcp` `rug_pull_asks_again` times out (120 s) under full-suite load and passes alone in under 2 s.

- Listed in the engineering backlog after Phase 6b (2026-12-11). Compare pid-bj3d and pid-90ni; the same fixes may apply (the `timing` nextest group or num-cpus, core/.config/nextest.toml; notes in docs/agent-memory/test-timing.md).

## Notes

**2026-12-15T03:01:23Z**

2026-12-15: tests that sleep and then expect an event can wait for it instead: core/pidroid-core/tests/common/gate.rs has Gate (a host function that parks JS until released and says when JS has reached it) and eventually (retry a probe until it reports). See runtime_limits.rs and runtime_basic.rs. Consider before adding the test to the timing group.

**2026-12-15T03:12:33Z**

2026-12-15: not reproduced: 25 stress iterations at -j96, and 12 with 48 busy-loop processes running. The earlier note about gate.rs was a suggestion; whether it applies is not established.
