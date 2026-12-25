---
id: pid-nbhj
status: open
deps: []
links: []
created: 2026-12-16T13:06:09Z
type: task
priority: 3
parent: pid-qhj6
tags: [git-source, core]
---
# Prune the Rust git store

The Rust git store grows with every proposed commit and every shipped pack. Add pruning of unreachable objects and old packs (keep installed commits, rebased refs and the working copy's refs). Where: core/pidroid-core/src/jsbuild/repo.rs. Source: Task 9 review of branch claude/git-source-editing-1797407902.


## Notes

**2026-12-16T16:04:14Z**

Also cap the store's total size (final review M8): each proposal can add up to 64 MiB to <data>/js/git with no store-wide cap, so a looping agent can fill the device. Refuse a proposal once the store is over a cap, or prune first.

**2026-12-25T08:55:35Z**

pid-rl03: the source folder is moved after an update only if its tip is a commit in one of the Rust store's pack indexes (<data>/js/git/objects/pack/*.idx), which is how PiDroid knows the commit is one it shipped (jsbuild/repo.rs module comment, jsbuild/follow.rs). Pruning or repacking must not write users' commits (proposals are loose objects today) into a pack, or find another way to mark shipped commits; otherwise a later update would move a branch holding the user's commits.
