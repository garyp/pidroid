---
id: pid-018t
status: in_progress
deps: []
links: [pid-hyyl]
created: 2026-12-27T03:43:35Z
type: bug
priority: 2
tags: [tests, flaky, release-2-6]
---
# Flaky: candidate pipeline test fails when the smoke sandbox cannot start under load

jsbuild::candidate::pipeline_tests::a_proposal_made_before_the_installed_source_changed_is_refused failed once in the local quick tier (825 of 826 passed) on 2026-12-27: 'smoke step boot: the sandbox for the smoke suite could not start: the sandbox stopped unexpectedly' (core/pidroid-core/src/jsbuild/candidate.rs, the first passed assertion). It passed alone on the next run. Likely load from parallel tests; find out why the sandbox stopped before changing any budget.

## Acceptance Criteria

The cause is known and the test passes reliably in a full quick-tier run.


## Notes

**2026-12-29T00:00:02Z**

Seen again on 2026-12-28 (pid-omnu PR checks): jsbuild::candidate::pipeline_tests::adding_a_tool_to_a_builtin_builds_passes_smoke_and_is_listed, same message, 874 of 875 passed; 3 of 3 passes alone.

**2026-12-29T04:50:05Z**

Also reproduces on origin/main (917d543e's runtime-js) with ext_propose::shipped_example_installs_and_shares: 2 of 6 single-test runs failed with 'The tests could not run right now (the sandbox could not start: the sandbox stopped unexpectedly)' (2026-12-29, run without the prefilled base cache). ext_tests::reference_suite_passes_within_ten_seconds failed the same way once.

**2026-12-29T08:24:23Z**

Cause found by strace: rquickjs-core 0.15.0 src/value/promise.rs:74 println!s 'promise handle function returned error' to stdout. In the desktop 'pidroid-runtime sandbox' child stdout is the frame pipe, so the parent reads it as a bad frame and kills the child ('the sandbox stopped unexpectedly'). Why the promise handle raises is unknown. The phone is believed unaffected; not tested.

**2026-12-29T16:43:16Z**

2026-12-29: ext_propose::shipped_example_installs_and_shares failed in the 2.5.0 release's full suite and in 2 of 5 reruns alone, and cost release time. Raised to P2 and tagged for 2.6.0.
