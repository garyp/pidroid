---
id: pid-gci3
status: closed
deps: []
links: [pid-w425, pid-kisq]
created: 2026-12-30T21:00:52Z
type: chore
priority: 2
tags: [tests, tooling, core, runtime-js, release-2-7]
---
# Run the Rust tests that read runtime-js source when only runtime-js changes

A change to runtime-js only can break a Rust test without CI or scripts/pr-checks.sh running it. PR 474 (runtime-js only) changed the write tool's registration in runtime-js/src/builtins/fs-tools/index.ts, which jsbuild::candidate::pipeline_tests (core/pidroid-core/src/jsbuild/candidate.rs) replaces by exact text; PR 466 found the failure and fixed the test. CI's Rust job runs only for the core filter (.github/ci-filters.yml), and the local rust-affected job picks integration modules in core/pidroid-core/tests, not this unit test module. pid-w425 added rust-affected.

## Acceptance Criteria

A runtime-js change that breaks a Rust test editing or reading its source fails a check that runs before the merge.


## Notes

**2026-12-31T15:57:05Z**

2.6.0 retrospective (pid-fjb4): this left main failing from 18:57 to 20:21 on 2026-12-30 and cost the git history PR a check run. Suggest ranking it higher.

**2026-12-31T16:39:09Z**

scripts/pr-checks.sh: a changed non-test file under runtime-js/src makes rust-affected run the jsbuild:: lib tests when the rust job does not run (with a core change, rust runs them). The check runs locally, before the merge.
