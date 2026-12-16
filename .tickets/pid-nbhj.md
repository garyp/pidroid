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

