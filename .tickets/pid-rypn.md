---
id: pid-rypn
status: in_progress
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

