---
id: pid-865z
status: open
deps: []
links: []
created: 2026-12-30T07:26:46Z
type: bug
priority: 3
tags: [tests, flaky, core]
---
# Flaky: ui_runs::expired_route_says_the_run_did_not_run hangs for 120 s

core/pidroid-core/tests/ui_runs.rs failed once in the rust-affected job of scripts/pr-checks.sh (165 tests in parallel, 2026-12-30): 'the run's message did not finish within 120 s' (tests/common/mod.rs). The same build passed it 3 of 3 times run alone, in under 2 s each.

