---
id: pid-6kki
status: open
deps: [pid-u9h8]
links: []
created: 2026-12-30T02:13:09Z
type: task
priority: 4
parent: pid-8far
tags: [runtime-js, ux]
---
# Remove resolvePath after telling the user which installed extensions still import it

resolvePath stays in 2.6.0 as a deprecated alias of node:path (pid-u9h8), so extensions installed from 2.5.0 keep working. Remove it in a later release, on one condition: the app first tells the user which installed extensions still import it, and offers to have the assistant update each through the normal review, for at least one release before the removal. The removal is named in that release's notes. Source: the architect's review of the npm loader plan (2026-12-30), project files architecture/review-2.6.0/npm-loader-plan-architect-review.md.

## Acceptance Criteria

A release tells the user which installed extensions import resolvePath; a later release removes it with a release note; no extension is turned off without the user having been told.

