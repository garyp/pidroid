---
id: pid-pqqz
status: closed
deps: []
links: [pid-nz33, pid-ncm5, pid-chcu, pid-zpas, pid-w1qd, pid-9szg, pid-a58j, pid-h54s, pid-w5m2, pid-awkn]
created: 2026-12-28T13:58:17Z
type: bug
priority: 2
tags: [runtime-js, owner-observations, limits, release-2-6]
---
# Run git status, checkout, switch and pull on a repository of more than 10,000 files

The git tool refuses commands that load the whole index above 10,000 files (`MAX_INDEX_FILES` in runtime-js/src/builtins/git/iso.ts), because isomorphic-git parses it in one go and restarts the runtime at about 20,000. add, remove, commit, push and status of one file already read it in pieces (`git-index.ts`). Do the same for `statusMatrix` first, then for checkout, switch and pull. Design: docs/superpowers/plans/2026-12-28-git-packs-in-the-extension.md, section 4.

## Acceptance Criteria

statusMatrix, checkout, merge and pull on a repository with 100,000 files finish without restarting the runtime, and the refusal and its entry in docs/release/known-limits.md go.

## Notes

**2026-12-28T16:04:22Z**

Product manager, 2026-12-28: P2. add, commit and push at any file count move into 2.5.0 (pid-5sk5, docs/superpowers/plans/2026-12-28-git-packs-in-the-extension.md, Tasks 6 and 7). What is left here lifts the refusal of whole-tree commands above 10,000 files. git status (statusMatrix) comes first, then checkout, switch and pull.

**2026-12-28T20:55:51Z**

2026-12-28: moves to 2.6.0. add, commit, status of one file and push work at any file count (98,000 files on an emulator). With 9,999 files and a 0.5 s CPU slice on a desktop, and 9,990 files on an emulator, statusMatrix, checkout, merge, pull and resetIndex all work, so the limit stays 10,000.

**2026-12-29T00:05:23Z**

2026-12-29, from the review of PR #366: abortMerge on 9,900 files at 20 to a folder works but takes 113 s (desktop, debug build). With 3,000 files in one folder it takes 35 s at a 0.5 s CPU slice. Make it faster with the rest of this.

**2026-12-30T03:13:09Z**

Done. Linux at depth 2 on a run.cloud emulator, in /workspace: clone 83 to 101 s, status 10.5 s, switch to the merge's other parent 50 s, back 49 s, a changed file refuses the switch, fast-forward pull 76 s. In /files each removed file asks (pid-7lb3).
