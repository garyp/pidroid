---
id: pid-o5m9
status: closed
deps: []
links: []
created: 2026-12-22T03:25:22Z
type: chore
priority: 2
tags: [tests, flaky, core, release-2-5]
---
# Flaky codemode app_killed_while_child_runs_replays (10 s script compute limit)

`app_killed_while_child_runs_replays` (`core/pidroid-core/tests/codemode.rs:2180`) failed in the full `scripts/test.sh` workspace pass on 2026-12-22 (a loaded 4-CPU host, where every test ran about 1.5 times as slow as on 2026-12-21). The panic at codemode.rs:2197 shows the codemode script itself failed: "Script timed out: Execution exceeded its compute time of 10000 ms" (wall time 11.6 s, after one `debug_count` call). The test passed in 16 s when rerun alone.

**To see it:** run the workspace nextest pass on a busy host, or run the test while another build uses the CPUs.

**Fix:** the script's 10 s compute limit is a fixed budget that CPU contention can exhaust. Give the test's script a larger limit, make its work smaller, or put the test in a CPU-budget test group (`docs/agent-memory/test-timing.md`).

## Acceptance Criteria

The test passes 20 times in a row under a loaded workspace run (or the cause is explained in a note).


## Notes

**2026-12-27T21:41:14Z**

2026-12-27: the 10 s compute limit is wall time. The kill-and-resume tests now run with 120 s.
