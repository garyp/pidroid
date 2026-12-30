---
id: pid-pvfa
status: closed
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


## Notes

**2026-12-30T12:17:53Z**

Did not reproduce on 2026-12-30 (main 7631d37f, or c2ea8df7 with 3 runs): all passed in a 4-core container. Measured per-slice thread CPU at the 500 ms slice: on c2ea8df7 the longest was 400 ms (statusMatrix, 3,000 files in one folder) and 298 ms (9,999 files); on main about 300 ms. Cause: isomorphic-git work between pauses, in two places: toObject sorted the index three times before its first pause, and _walk started all children of a folder at once. Both patched in runtime-js/build-config.json: longest slice in the two isomorphic-git tests is now about 130 ms. stop_ends_a_clone_in_each_phase had no command slice over 100 ms; the failure it showed here, only with 8 busy loops beside it, is its 2 s wall-clock bound (3.0 to 3.4 s at .git/index.lock).

**2026-12-30T13:10:25Z**

stop_ends_a_clone_in_each_phase also failed once in 22 runs on the folder being left behind (src/d1). A second cause, fixed: a stopped VFS write answers at once while the host still carries it out (vfs-env.ts, hostCallUntil), so the clone's cleanup could remove the folder before a late write made its parents again. checkout.ts no longer hands the stop signal to the checkout's writes; its pauses stop it. The pack being received is still written with the signal (one write at a time, through an open handle).

**2026-12-30T15:17:51Z**

2026-12-30: git_tool::merges_the_largest_text_it_takes also failed once with Runtime(CpuBudgetExceeded) in scripts/pr-checks.sh's rust-affected job (555 tests at once, PR 466 branch); it passed 3 of 3 runs alone. The branch did not yet have the shorter isomorphic-git stretches from #468.
