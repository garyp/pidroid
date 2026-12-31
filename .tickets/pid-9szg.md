---
id: pid-9szg
status: open
deps: []
links: [pid-pqqz]
created: 2026-12-29T14:30:36Z
type: task
priority: 3
parent: pid-4lgq
tags: [limits, owner-observations, runtime-js, release-2-7]
---
# Run updateIndex, and repositories with core.autocrlf, at any size

Two things stay isomorphic-git's in 2.6.0 with its refusal above 10,000 files, 3,000 entries in one folder or 2.5 MB of index (heap and CPU slice): updateIndex, git's low-level command to put one path in the index, which an agent meets only by calling it by name (add and remove have no such limit); and every whole-tree command in a repository whose settings have core.autocrlf, which makes git rewrite line endings. PiDroid's own clones do not set that: a user meets it with a repository copied from a Windows computer with its .git folder, or by setting it. updateIndex can use git-index.ts; line endings need converting in pieces in add, status and checkout. It is PiDroid's own limit, and stays in 2.6.0 (docs/superpowers/plans/2026-12-29-files-and-git-scale-with-storage.md, section 4).

## Acceptance Criteria

Both work on 100,000 files, or the ticket records why nobody meets them; text files with CRLF match real git.


## Notes

**2026-12-29T23:41:24Z**

2026-12-29, from pid-pqqz: with core.autocrlf, add is isomorphic-git's too. With 9,999 files in the index and a CPU slice of 500 ms, an add of one file stopped the runtime (CpuBudgetExceeded, desktop); checkout, pull and statusMatrix passed. abortMerge on 3,000 files in one folder took 62 s in a debug build.

**2026-12-31T01:23:05Z**

2026-12-31, from pid-h54s: with core.autocrlf, checkout is isomorphic-git's, which still replaces or deletes staged changes without asking.
