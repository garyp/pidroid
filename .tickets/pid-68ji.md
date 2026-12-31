---
id: pid-68ji
status: open
deps: []
links: []
created: 2026-12-31T04:57:29Z
type: bug
priority: 3
tags: [runtime-js, release-2-8]
---
# git checkout with force does not replace an untracked file that stands where a folder goes

With an untracked file d and a branch that has d/x, checkout {ref, force: true} is refused like the checkout without force, although the refusal says force replaces what is in the way; real git checkout -f replaces it (seen in a Node test, 2026-12-31). Pass.enter in runtime-js/src/builtins/git/switch.ts marks the folder blocked without looking at force. Committing d first works. The same before PR 489.

## Acceptance Criteria

checkout with force: true replaces the file.

