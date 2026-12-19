---
id: pid-bund
status: open
deps: [pid-3q46]
links: [pid-ujws]
created: 2026-12-19T00:00:00Z
type: chore
priority: 2
tags: [phase-8, tests, core, flaky]
---
# Flaky: bundle_killed_by_memory_cap_is_killed_not_refused times out under load

core/pidroid-core/tests/bundle_op.rs bundle_killed_by_memory_cap_is_killed_not_refused timed out several times during Phase 8 when other tests ran at once (workspace nextest pass on a loaded host) and passes alone. Different from pid-ujws (closed: every-time failure on a 24-core host, fixed with BUILD_THREADS). See docs/agent-memory/test-timing.md for nextest CPU budgets and the gate.rs wait pattern. Find what the test waits on (a clock or a fixed timeout) and either wait for the event or give it a CPU-budget test group. Source: Phase 8 final review work, 2026-12-19.

