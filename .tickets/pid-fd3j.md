---
id: pid-fd3j
status: open
deps: []
links: [pid-ncm5]
created: 2026-12-30T19:14:54Z
type: bug
priority: 3
tags: [runtime-js, release-2-8]
---
# Apply stashes that real git made

pid-m0sq made git stash pop and apply refuse a stash isomorphic-git would not restore in full (runtime-js/src/builtins/git/stash.ts): most stashes real git made, and any whose refs/stash is only in packed-refs. isomorphic-git 1.46.0 and 1.47.2 apply the differences between each parent of the stash commit and the next, and never read the stash commit's own tree. Real git's parents are HEAD, the index and, with -u, the untracked files; the work tree is the stash commit itself. Applying one needs a three-way merge onto the current HEAD, the index restored, untracked files written without overwriting any, ignored and submodule entries, and packed refs: do it with the own stash of pid-ncm5. drop of a stash whose ref is packed also does nothing and returns null.

## Acceptance Criteria

pop, apply and drop work on stashes real git made (unstaged, staged, -u, packed ref) as real git does, and the refusal goes.

