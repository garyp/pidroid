---
id: pid-rypn
status: closed
deps: []
links: []
created: 2026-12-29T17:08:17Z
type: bug
priority: 2
external-ref: gh-386
tags: [release-2-6, tooling, core]
---
# Release build ships an 'Uncommitted changes in this build' commit (mise.lock) that ends up in pull requests from the app

Found reviewing PR 386 (gh-386), the pull request made by PiDroid's own assistant on the owner's phone from the 2.4.0 release, 2026-12-29. The branch carried a commit 'Uncommitted changes in this build' touching mise.lock, which the reviewer dropped. It suggests the 2.4.0 release was built from a tree with a changed mise.lock, and that the app stacks the user's own-code branches (and so its pull requests) on that snapshot. Check whether the 2.5.0 build has the same commit; find what changes mise.lock during the release build; make the release build fail or exclude it when the tree differs from the tagged commit, so the source in the app is exactly the tag.

## Acceptance Criteria

The source shipped in a release build equals its tag, with no extra commit; the release check says so; 2.5.0's state is recorded here.


## Notes

**2026-12-29T17:30:16Z**

2.5.0 (tag v2.5.0, APK from the release): clean, build_commit and repo_commit are 33b7328b, no extra commit. 2.4.0: build_commit 22a38afa-dirty, shipped commit 10a9d74f changes mise.lock only. Cause: the Android toolchain action's 'mise run setup-android' auto-installed every tool in mise.toml, without the --locked that mise-action uses, and mise rewrote mise.lock (reproduced with the 2.4.0 lockfile). 2.5.0 was clean only because #319 had re-locked mise.lock; the workflow still auto-installed. Fixed by MISE_AUTO_INSTALL=false on that step, and release-check fails a release APK not built from its commit's clean tree (PIDROID_RELEASE_COMMIT). No 2.5.x needed: 2.5.0's source is clean.
