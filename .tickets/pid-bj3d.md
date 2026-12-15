---
id: pid-bj3d
status: open
deps: []
links: []
created: 2026-12-11T20:34:20Z
type: chore
priority: 2
tags: [tests, flaky]
---
# Flaky anytype tests under full-suite load

lifecycle::collision_http_server_off (60 s timeout), port_change and tier_change_while_ready_moves_endpoint: fail under full-suite load, pass alone. Find whether they assert wall-clock bounds; if so give them the timing group or num-cpus (core/.config/nextest.toml), otherwise find the race.


## Notes

**2026-12-15T03:01:23Z**

2026-12-15: tests that sleep and then expect an event can wait for it instead: core/pidroid-core/tests/common/gate.rs has Gate (a host function that parks JS until released and says when JS has reached it) and eventually (retry a probe until it reports). See runtime_limits.rs and runtime_basic.rs. Consider before adding the test to the timing group.

**2026-12-15T03:12:33Z**

2026-12-15: not reproduced (the three tests): 25 stress iterations at -j96, and 12 with 48 busy-loop processes running. The earlier note about gate.rs was a suggestion; whether it applies is not established.
