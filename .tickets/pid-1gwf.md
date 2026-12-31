---
id: pid-1gwf
status: in_progress
deps: []
links: []
created: 2026-12-31T01:23:05Z
type: bug
priority: 2
tags: [runtime-js, release-2-7]
---
# git stash push fails with 'No name was provided for author' in a clone with no user.name

stash is not among the commands the git tool gives its default identity (IDENTITY in runtime-js/src/builtins/git/index.ts), and isomorphic-git's stash takes only user.name and user.email from the config. So in a cloned repository that has none, push fails before it changes anything (no data lost; reproduced in a Node test, 2026-12-31). Not new: 2.5.0 has the same list.

## Acceptance Criteria

stash push works in a fresh clone, as commit does.

