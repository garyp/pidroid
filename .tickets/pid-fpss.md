---
id: pid-fpss
status: open
deps: []
links: []
created: 2026-12-30T05:12:54Z
type: bug
priority: 3
tags: [runtime-js, release-2-8]
---
# One repository reached through two symlinked paths takes separate fetch and index turns

repoTurns and fetchTurns (runtime-js/src/builtins/git/pace.ts) are keyed by the git folder's path as the call names it (gitFolder in git/index.ts). When a symlink gives one repository two paths, two git calls that use different paths do not wait for each other: two fetches can lose a shallow boundary (as in pid-0xor), and two commands can change the index at once. Key the turns by the resolved path (env.canonicalPath).

## Acceptance Criteria

Two fetches at once in one shallow repository, one through a symlink to it, both keep their boundary; index commands through both paths take turns.

