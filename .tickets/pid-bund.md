---
id: pid-bund
status: closed
deps: [pid-3q46]
links: [pid-ujws, pid-cuid]
created: 2026-12-19T00:00:00Z
type: chore
priority: 2
tags: [phase-8, tests, core, flaky]
---
# Flaky: bundle_killed_by_memory_cap_is_killed_not_refused times out under load

`bundle_killed_by_memory_cap_is_killed_not_refused` (`core/pidroid-core/tests/bundle_op.rs:80`) timed out several times during the extension-surfaces work when other tests ran at once (a workspace nextest pass on a loaded host). It passes alone. This differs from pid-ujws (closed: an every-time failure on a 24-core host, fixed with `BUILD_THREADS`) and pid-ksub (closed, a workspace pass on a 24-core host).

**To see it:** run the workspace nextest pass on a busy host, or run the test while another build uses the CPUs.

**Fix:** find what the test waits on (a clock or a fixed timeout) and wait for the event instead, or give the test a CPU-budget test group. `docs/agent-memory/test-timing.md` has the nextest CPU budgets and the `gate.rs` wait pattern.

## Acceptance Criteria

The test passes 20 times in a row under a loaded workspace run (or the cause is explained in a note).

## Notes

**2026-12-21T17:35:50Z**

Failed again in the full workspace pass on 2026-12-21 (38 s, timeout), with the ext-run move on PR #148; it passed when rerun alone.

**2026-12-21T23:24:33Z**

Duplicate of pid-cuid, filed on main for the same timeout (and a second test); its history is copied there. Closed in favor of pid-cuid.
