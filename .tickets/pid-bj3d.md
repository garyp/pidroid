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

