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
