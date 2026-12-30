---
id: pid-m0sq
status: closed
deps: []
links: [pid-rgqp, pid-ncm5]
created: 2026-12-30T16:58:47Z
type: bug
priority: 2
tags: [runtime-js, release-2-6]
---
# git stash pop of a stash made by real git drops it without applying it

In a Node test, a stash made with real git ('git stash' with one unstaged change) and then popped with the git tool (stash, op pop) returns null, leaves the file unchanged and removes the stash, so the change is lost. 'apply' also changes nothing but keeps the stash. A stash made by the tool itself pops correctly. Reachable for a repository brought in with stashes (e.g. imported). Cause not looked into (isomorphic-git 1.46.0 stash). Not checked on a device.

## Acceptance Criteria

pop and apply of a stash made by real git restore its changes, or refuse and keep the stash.


## Notes

**2026-12-30T19:06:27Z**

2026-12-30, product manager: in 2.6.0 at P2, because it loses the user's work without saying so. The least that closes it for 2.6.0 is the second half of the acceptance: pop refuses a stash it cannot apply and keeps it, with a message saying so. Applying such a stash properly can follow in 2.7.0 if it is not a small change. Rare in practice: a clone brings no stashes, so it needs a repository imported with them.

**2026-12-30T19:14:54Z**

Cause: isomorphic-git's stash apply reads the differences between consecutive parents of the stash commit, which is its own layout, not git's. Real git's unstaged changes are in the stash commit's tree, which it never reads; with git stash -u (even with nothing untracked) pop also deleted every tracked file and dropped the stash. Unchanged in 1.47.2. pop and apply now refuse what would not be restored in full and keep the stash. Applying such stashes: pid-fd3j. Push faults found on the way: pid-vpg1.
