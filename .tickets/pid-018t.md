---
id: pid-018t
status: open
deps: []
links: []
created: 2026-12-27T03:43:35Z
type: bug
priority: 3
tags: [tests]
---
# Flaky: candidate pipeline test fails when the smoke sandbox cannot start under load

jsbuild::candidate::pipeline_tests::a_proposal_made_before_the_installed_source_changed_is_refused failed once in the local quick tier (825 of 826 passed) on 2026-12-27: 'smoke step boot: the sandbox for the smoke suite could not start: the sandbox stopped unexpectedly' (core/pidroid-core/src/jsbuild/candidate.rs, the first passed assertion). It passed alone on the next run. Likely load from parallel tests; find out why the sandbox stopped before changing any budget.

## Acceptance Criteria

The cause is known and the test passes reliably in a full quick-tier run.


## Notes

**2026-12-29T00:00:02Z**

Seen again on 2026-12-28 (pid-omnu PR checks): jsbuild::candidate::pipeline_tests::adding_a_tool_to_a_builtin_builds_passes_smoke_and_is_listed, same message, 874 of 875 passed; 3 of 3 passes alone.
