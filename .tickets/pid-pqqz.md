---
id: pid-pqqz
status: open
deps: []
links: []
created: 2026-12-28T13:58:17Z
type: bug
priority: 2
tags: [release-2-5, runtime-js]
---
# Keep add, commit and status working on a repository with many files

isomorphic-git parses the whole git index in one go. In a spike (desktop, default heap and CPU slice, 2026-12-28) add restarted the runtime at 10,000 files (5,000 worked), commit took 21 s at 10,000 and status failed at 60,000. Whether main behaves the same is not verified. Needs an index reader and writer that work in pieces. Related: pid-5sk5.

## Acceptance Criteria

add, commit and status on a repository with 100,000 files finish or refuse with a message, without restarting the runtime.


## Notes

**2026-12-28T16:04:22Z**

Product manager, 2026-12-28: P2. add, commit and push at any file count move into 2.5.0 (pid-5sk5, docs/superpowers/plans/2026-12-28-git-packs-in-the-extension.md, Tasks 6 and 7). What is left here lifts the refusal of whole-tree commands above 10,000 files. git status (statusMatrix) comes first, then checkout, switch and pull.
