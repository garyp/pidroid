---
id: pid-m0sq
status: open
deps: []
links: []
created: 2026-12-30T16:58:47Z
type: bug
priority: 2
tags: [runtime-js]
---
# git stash pop of a stash made by real git drops it without applying it

In a Node test, a stash made with real git ('git stash' with one unstaged change) and then popped with the git tool (stash, op pop) returns null, leaves the file unchanged and removes the stash, so the change is lost. 'apply' also changes nothing but keeps the stash. A stash made by the tool itself pops correctly. Reachable for a repository brought in with stashes (e.g. imported). Cause not looked into (isomorphic-git 1.46.0 stash). Not checked on a device.

## Acceptance Criteria

pop and apply of a stash made by real git restore its changes, or refuse and keep the stash.

