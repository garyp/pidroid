---
id: pid-0g9e
status: open
deps: []
links: []
created: 2026-12-16T13:06:09Z
type: bug
priority: 3
parent: pid-qhj6
tags: [git-source, core]
---
# Cap deferrals of the update replay

An unreadable store root (EACCES/EIO) or a panic in the first-start replay of installed commits defers the replay on every start, forever, so the base boots each time and the user's commits never come back. Cap the number of deferrals and then surface it (Inbox item, refuse with a clear error). Where: core/pidroid-core/src/jsbuild/reconcile.rs. Source: Task 9 review of branch claude/git-source-editing-1797407902.

