---
id: pid-ncm5
status: open
deps: []
links: [pid-pqqz, pid-fd3j, pid-vpg1, pid-rgqp, pid-m0sq]
created: 2026-12-29T14:30:36Z
type: task
priority: 2
parent: pid-4lgq
tags: [limits, owner-observations, runtime-js, release-2-7]
---
# Stash changes in a repository of any size

The git tool's stash (saving work aside and bringing it back) stays isomorphic-git's in 2.6.0, so it is refused in a repository with more than 10,000 files, 3,000 entries in one folder or 2.5 MB of index. It loads the whole index and work tree, which restarts the runtime past that (heap and CPU slice; measured for 2.5.0, pid-pqqz and pid-nz33). Write it on walk.ts, as checkout and merge are. It is PiDroid's own limit, and stays in 2.6.0 (docs/superpowers/plans/2026-12-29-files-and-git-scale-with-storage.md, section 4).

## Acceptance Criteria

stash push, pop, apply and drop work on 100,000 files with a 500 ms CPU slice, match real git, and the refusal and its known-limits entry go.


## Notes

**2026-12-31T01:23:05Z**

2026-12-31, from pid-rgqp: apply and pop refuse to overwrite uncommitted changes, but still write each file as the stash has it over changes committed since the stash, where real git merges (the content stays in the commit; the work tree shows it undone). The replacement has to merge or refuse here.
