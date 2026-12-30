---
id: pid-m0sq
status: in_progress
deps: []
links: []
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
