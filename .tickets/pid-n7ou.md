---
id: pid-n7ou
status: closed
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

**2026-12-15T15:10:03Z**

Root cause: a race in the test. set_mcp_read_only_auto changes the server's entry (askAlways), so the runtime replaces the connection; the test then set_tools + reconnect_mcp_server while the replacement was still connecting, where mcpReconnect's connect() is a no-op, so the replacement's tools/list (sent with the old description) was the last one and the rug pull was never seen (server log: two initialize/tools/list rounds, Rust recorded the old description). Reproduced 7/100 (whole binary) and 4/80, 1/60, under 48 CPU hogs with --stress-count -j96. Fix: the test waits for the replacement's tools/list and the connected state before the rug pull; 100/100 after.
