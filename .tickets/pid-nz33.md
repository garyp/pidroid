---
id: pid-nz33
status: closed
deps: []
links: [pid-pqqz, pid-pvfa]
created: 2026-12-28T22:06:44Z
type: bug
priority: 2
tags: [runtime-js, limits, release-2-6]
---
# Refuse or handle one folder of nearly 10,000 files in git status

isomorphic-git's statusMatrix on a repository with 9,900 files in one folder ends the runtime with HeapExhausted (desktop, debug build, default heap, 2 s CPU slice, 2026-12-28); checkout of it works. 6,000 files in one folder work, with a peak of about 216 MiB. The 10,000-file limit (MAX_INDEX_FILES in runtime-js/src/builtins/git/iso.ts) was measured with 20 files to a folder. PiDroid's own statusMatrix (pid-pqqz) would end this. Until then checkTree in trees.ts could refuse a folder with more files than work.

## Acceptance Criteria

statusMatrix, checkout and pull on 9,999 files in one folder finish, or are refused with a plain message, without restarting the runtime.


## Notes

**2026-12-29T00:05:23Z**

2026-12-29, PR #366: `checkTree` refuses a commit with more than 3,000 files and folders directly in one folder (`MAX_FOLDER_ENTRIES` in iso.ts) for statusMatrix, checkout, pull, merge, fastForward, cherryPick, abortMerge, stash and listFiles with a ref. This stays open for 2.6.0: handle such folders, and close the gaps below.

The reviewer's results, all files in one folder (desktop, debug build; 2 s is the default CPU slice, 0.5 s a slow phone's):

| Files | Command | 2 s | 0.5 s |
|---|---|---|---|
| 9,900 | statusMatrix, pull | HeapExhausted | not run |
| 9,900 | checkout back to a small branch, abortMerge | CpuBudgetExceeded | not run |
| 9,900 | merge, checkout of it | works | not run |
| 6,000 | pull | works, 200 MiB | CpuBudgetExceeded |
| 5,000 | pull | works with paths of 135 bytes, 185 MiB | CpuBudgetExceeded |
| 4,000 | abortMerge | not run | CpuBudgetExceeded |
| 3,000 | statusMatrix, pull, abortMerge | not run | works, 120 MiB |

What can still get past the check:
- Files that are staged but not committed: `HEAD` stands for the index and the work tree, so a wide folder that only the index has is not seen.
- Several folders at the limit side by side: with 9,000 files in three folders of 3,000, pull ends in CpuBudgetExceeded at 0.5 s, and works at 2 s (244 MiB). At 0.5 s, pull and statusMatrix work with two folders of 3,000 (201 MiB) and with nine of 1,000 (160 MiB).

**2026-12-29T18:04:18Z**

2026-12-29, while timing pid-w425: in a 4-core cloud container on main (c2ea8df7), git_tool::whole_tree_commands_on_the_most_files_they_take failed with Runtime(CpuBudgetExceeded) in 2 of 2 runs, and whole_tree_commands_on_the_widest_folder_they_take and stop_ends_a_clone_in_each_phase failed in 1 of 2 (all 32 git-affected tests running together the first time, the three alone the second). The 2.5.0 release suite passed. Ticketed as pid-pvfa.

**2026-12-30T03:13:09Z**

Done. Folders of up to 200,000 entries work; vfs_list refuses more with a message. On a slow phone about 135,000 could reach the CPU slice (pid-qaov).
