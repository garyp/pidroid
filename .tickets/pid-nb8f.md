---
id: pid-nb8f
status: closed
deps: []
links: []
created: 2026-12-18T15:53:46Z
type: chore
priority: 2
tags: [tests, flaky, core, release-2-5]
---
# Flaky ext_loader slow_transpile_at_load_keeps_the_version (4.0 s start-up budget)

core/pidroid-core/tests/ext_loader.rs slow_transpile_at_load_keeps_the_version asserts start-up under 4.0 s; on a 4-core cloud container it measured 4.0-4.3 s and failed 4 of 7 runs, on the baseline as well as on Phase 8 Task 1's branch (2026-12-18). Its path doesn't touch the changed code. Raise the budget or measure the transpile wait itself rather than the whole start-up (see docs/agent-memory/test-timing.md).


## Notes

**2026-12-22T03:25:22Z**

Failed again in the full workspace pass on 2026-12-22 (28 s; a loaded host where all tests ran about 1.5x slower); passed in 21 s when rerun alone.

**2026-12-22T18:31:55Z**

2026-12-22: failed in the Full test suite on PR #164 (run 51114496618, Rust part 4 of 4, dependency upgrade); passed 3/3 locally.

**2026-12-24T20:45:09Z**

2026-12-24: failed once in the 2.1.0 release run of the full suite (2759/2760), passed 3/3 alone.

**2026-12-25T00:51:04Z**

2026-12-25: failed once in a full local run of PR 197 (2782/2783), passed 3/3 alone.

**2026-12-27T04:51:45Z**

Failed once on 2026-12-27 (5.35 s) in a loaded run of the ext selection on the pid-jcr9 branch; passed alone (22 s).

**2026-12-27T21:41:14Z**

2026-12-27: the test timed the whole start against 4 s. It now holds the transpile until the start returns, so it has no clock.
