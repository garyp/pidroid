---
id: pid-cqll
status: open
deps: []
links: []
created: 2026-12-24T17:13:43Z
type: task
priority: 2
parent: pid-40lr
tags: [owner, daily-reliability]
---
# Try a real pull request update and force push on a 2.2.0 build before release

The pull request update (pid-qwqr) has only run against a stand-in for GitHub, and the force-push card (pid-yh90) only against a host that does not resolve. Before 2.2.0 is released, on a 2.2.0 build with a saved GitHub token: update a real pull request's title and description with updatePullRequest, and force push a scratch branch, checking the card names that branch and offers no lasting allow.

## Acceptance Criteria

Both tried on a 2.2.0 build before release: the pull request shows the new title and description, and the force push showed its card and landed on the scratch branch only.

