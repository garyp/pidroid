---
id: pid-kisq
status: closed
deps: []
links: [pid-gci3]
created: 2026-12-31T15:57:05Z
type: chore
priority: 2
tags: [tooling, tests, release-2-7]
---
# Run the no-hooks lib tests before a merge that changes the core

2.6.0 retrospective (pid-fjb4). Two tests from PRs 466 and 493 failed only in the release's no-hooks pass (fix in PR 500, open at the time of writing, pid-30cq). Measure the added build time first. Related: pid-gci3 (a runtime-js change that breaks a Rust test; it left main failing 18:57-20:21 on 12-30).

## Acceptance Criteria

Such a failure shows before the merge, or the ticket records why the cost is too high.


## Notes

**2026-12-31T16:39:09Z**

Measured 2026-12-31 on a 4-core cloud container, after rust-runtime-js, rust-build and rust-build-tests (CARGO_PROFILE_DEV_DEBUG=0, CARGO_INCREMENTAL=0): 'cargo nextest run -p pidroid-core --lib' (no test-hooks) took 270s the first time (compile 182s, 889 tests 87s), and 189s after touching core/pidroid-core/src/app.rs (compile 108s, tests 80s). Under the 10 minute limit, so scripts/pr-checks.sh runs it in the rust job as the step rust-no-hooks. CI's Rust job is unchanged.
