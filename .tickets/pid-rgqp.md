---
id: pid-rgqp
status: closed
deps: []
links: [pid-m0sq, pid-ncm5]
created: 2026-12-30T21:27:05Z
type: bug
priority: 2
tags: [runtime-js, release-2-6]
---
# git stash apply and pop overwrite uncommitted changes without asking

apply and pop write each file the stash changes over what is in the work tree: an uncommitted change to such a file, staged or not, or an untracked file in its way, is replaced with no message (isomorphic-git 1.46.0 stash, documented upstream as 'no abort when conflicts'). Real git refuses. They also write the stash's whole files over changes committed since the stash instead of merging. Found reviewing pid-m0sq; read from isomorphic-git's code (applyTreeChanges), present before it.

## Acceptance Criteria

pop and apply refuse, changing nothing, when they would replace content that is in no commit and is not the stash's own; the tool's own stashes still pop.


## Notes

**2026-12-31T01:23:05Z**

Done: stashRefusal (runtime-js/src/builtins/git/stash.ts) refuses apply and pop that would overwrite uncommitted changes, names the files and keeps the stash. Changes committed since the stash are not merged: noted on pid-ncm5.
