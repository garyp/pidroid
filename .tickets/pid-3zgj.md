---
id: pid-3zgj
status: in_progress
deps: []
links: [pid-hyyl]
created: 2026-12-29T17:27:28Z
type: chore
priority: 2
tags: [release-2-6, tooling, tests, core]
---
# Measure what a core integration test spends starting up

2.5.0 retrospective, from pid-hyyl's timing note (2026-12-29). The workspace pass took 3,556 s with about 95% of its 4 slots busy, so its length is total test time divided by cores; no single test sets it. 428 tests over 10 s hold 8,629 of the 12,277 test-seconds; the other 2,700 or so hold 3,648 (about 1.35 s each). Each test is its own nextest process and most boot an app, but how much of a test that boot takes has not been measured. Measure it for a trivial test and for a typical git_tool, source_install and ext_loader test (boot, prefilled base cache unpack, mock server, test body). If start-up is a large share, reduce it; if not, say so and leave it. Coverage must not drop.

## Acceptance Criteria

The share of the run spent in per-test start-up is recorded, with a change or a decision not to make one.

