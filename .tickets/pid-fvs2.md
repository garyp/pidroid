---
id: pid-fvs2
status: open
deps: []
links: []
created: 2026-12-31T16:28:40Z
type: bug
priority: 3
tags: [runtime-js, release-2-8]
---
# git checkout of a branch with a file where a staged, deleted folder was writes a broken index

With d/new staged and its folder d removed from the work tree, checkout {ref: next}, where next has a file d, succeeds and leaves both d and d/new in the index, which git cannot have (seen in a Node test, 2026-12-31). Pass.decide in runtime-js/src/builtins/git/switch.ts keeps d/new as added since the last commit: here.replaced is set only when the work tree has the folder. Older than pid-lwqw, which handles the case only for a restore of named paths.

## Acceptance Criteria

The checkout refuses, or the index has no entry below d; git fsck and git status accept it.

