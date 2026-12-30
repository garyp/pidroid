---
id: pid-wous
status: open
deps: []
links: []
created: 2026-12-30T17:24:57Z
type: chore
priority: 3
tags: [tests]
---
# git_tool::merges_the_largest_text_it_takes can exceed the CPU budget beside other tests

In scripts/pr-checks.sh (rust-affected) on a 4-core cloud container (2026-12-30, branch of pid-awkn) it failed once with Runtime(CpuBudgetExceeded); alone it passed 3 of 3 in about 5 s. Same kind as pid-pvfa, whose tests are in SCALE_TESTS; this one is not.

## Acceptance Criteria

The test does not fail from load in PR checks.

