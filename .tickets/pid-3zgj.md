---
id: pid-3zgj
status: closed
deps: []
links: [pid-hyyl, pid-5t78]
created: 2026-12-29T17:27:28Z
type: chore
priority: 2
tags: [release-2-6, tooling, tests, core]
---
# Measure what a core integration test spends starting up

2.5.0 retrospective, from pid-hyyl's timing note (2026-12-29). The workspace pass took 3,556 s with about 95% of its 4 slots busy, so its length is total test time divided by cores; no single test sets it. 428 tests over 10 s hold 8,629 of the 12,277 test-seconds; the other 2,700 or so hold 3,648 (about 1.35 s each). Each test is its own nextest process and most boot an app, but how much of a test that boot takes has not been measured. Measure it for a trivial test and for a typical git_tool, source_install and ext_loader test (boot, prefilled base cache unpack, mock server, test body). If start-up is a large share, reduce it; if not, say so and leave it. Coverage must not drop.

## Acceptance Criteria

The share of the run spent in per-test start-up is recorded, with a change or a decision not to make one.


## Notes

**2026-12-29T23:29:22Z**

Measured 2026-12-29 in a 4-core cloud container (temporary instrumentation, not committed).

One test, 12 runs one at a time, medians before -> after zlib-rs and base-sync (agent start / whole test, ms): agent_lifecycle::layout_created 1638/1890 -> 922/1071; git_tool::tool_search_loads_git_with_no_mcp_server 1658/2198 -> 932/1343; git_tool::git_clone_commit_push_in_the_runtime 1695/6234 -> 945/5560 (git fixture server 480); source_install::install_installs_the_shown_commit_and_restarts_when_idle 2755/11796 -> 1663/10771; ext_loader::greeter_tool_runs 1752/12401 -> 979/11074, then 3950 with the prefilled derived facts. A test that boots nothing takes 12 ms; the mock model server under 1 ms; test_config 9-15 ms; base install was 725-840 ms of a start (about 500 unpack, 340 fsync), resources 170, QuickJS loading the agent bundle 590.

The run, as the hash:1/8 sample of pidroid-core's integration binary (283 tests run in all of before and after, 4 at a time): 1314 test-seconds and 486 s of wall clock before; 1156 and 453 with zlib-rs, crc32fast and the unsynced base; 605 and 293 with base_derived() reading the prefilled entry. Start-up share: about 3/4 of test-seconds before (33% agent start, and about 41% the base build that common::install caused through api_stamp()); 36% after (35% agent start, 19 points of it QuickJS loading the agent bundle).

Changes: core/Cargo.toml builds zlib-rs and crc32fast optimised (flate2 had switched to zlib-rs through gix and ran unoptimised: 31% of a trivial test's CPU); debug_skip_resources_sync also skips the base's fsync (devices and the debug APK still sync); base_derived() reads the prefilled cache entry and builds only when there is none. No test removed; a guard for flate2's dependencies and a check that the prefilled facts equal a build's were added.

Decision on the rest: left. What remains of a start is mostly QuickJS loading and evaluating the agent bundle, which is the product's own start path; removing it would need a snapshot of a booted runtime (QuickJS has none) or tests sharing one process, which nextest's process per test rules out without redesigning the suite. Smaller item: pid-5t78.
