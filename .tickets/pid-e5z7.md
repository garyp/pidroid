---
id: pid-e5z7
status: in_progress
deps: []
links: []
created: 2026-12-27T11:01:14Z
type: chore
priority: 2
tags: [tooling, docs, release-2-4]
---
# Let a release draft be rebuilt while main takes the next release's work

2.3.0 retrospective. The Release workflow drafts a release only from main (release.yml: the push trigger, or a manual run with publish, main only). While the 2.3.0 draft waited for the owner's phone trial, app changes for the next release were kept off main, because a fix to the draft would have had to be built from a main that included them. Several threads stacked PRs on each other instead. Let publish draft from a release branch (with the checks the release needs), or write down in docs/release/checklist.md another way that leaves main open.

## Acceptance Criteria

docs/release/checklist.md says how to fix and redraft a release while main has moved on, and the workflow supports it.


## Notes

**2026-12-27T11:02:23Z**

Product ranking, 2026-12-27 (2.3.0 retrospective): in 2.4.0. P2, to land before the 2.4.0 release is drafted.
