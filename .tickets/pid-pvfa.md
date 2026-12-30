---
id: pid-pvfa
status: in_progress
deps: []
links: [pid-nz33]
created: 2026-12-29T18:29:20Z
type: bug
priority: 3
tags: [release-2-6, tests, flaky, core]
---
# Git scale tests can exceed the CPU budget on a cloud machine

In a 4-core cloud container on main (c2ea8df7, 2026-12-29), git_tool::whole_tree_commands_on_the_most_files_they_take failed with Runtime(CpuBudgetExceeded) in 2 of 2 runs, and whole_tree_commands_on_the_widest_folder_they_take and stop_ends_a_clone_in_each_phase in 1 of 2. The 2.5.0 release suite passed. They are left out of scripts/pr-checks.sh's rust-affected job (SCALE_TESTS) and run in the release's full suite. Find why the slice is exceeded here; related product limit: pid-nz33, and pid-pqqz lifts the limits.

## Acceptance Criteria

The three tests pass 10 runs in a row in a cloud container, with the cause named.

