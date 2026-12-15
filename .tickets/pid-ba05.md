---
id: pid-ba05
status: closed
deps: []
links: [pid-yh90]
created: 2026-12-14T12:25:07Z
type: epic
priority: 1
tags: [phase-7b]
---
# Phase 7b: Git in the app

One deferred `git` tool that passes calls through to isomorphic-git (any repo, cloned under /files/repos/), callable from code mode, so the agent in the app can clone, branch, commit and push to a branch with a PR. Rust: the GitHub token on github.com. Design: docs/superpowers/specs/2026-12-14-pidroid-v2-git-and-tickets-design.md, "Phase 7b". Built before Phase 8 but independent of it (owner, 2026-12-14).


## Notes

**2026-12-15T03:38:06Z**

Done in PR garyp/pidroid#124 (gh-124).
