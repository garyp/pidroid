---
id: pid-qqn4
status: open
deps: [pid-xefg, pid-ysfy]
links: []
created: 2026-12-14T03:15:50Z
type: task
priority: 4
external-ref: gh-113
tags: [phase-7, owner, core]
---
# Decide: trust the bytecode cache as written to save about 10 ms

boot_cached_preinstalled misses its gate by 10 ms (567 ms vs 557 ms); most of the rest is the SHA-256 check of cached bytecode, which was kept (controller ruling). Owner's call whether to drop the check. docs/superpowers/decisions/2026-12-12-phase7-decisions.md.

