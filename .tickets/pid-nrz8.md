---
id: pid-nrz8
status: in_progress
deps: []
links: []
created: 2026-12-24T10:11:45Z
type: feature
priority: 1
tags: [ui, docs, tooling, ux]
---
# Add a What's new changelog screen and write it at release time

Owner, 2026-12-24: before the next release, add a changelog screen next to Known limits (Settings -> About). One summarized entry per version since the last one, not a list of commits or PRs, split into user-visible, agent-visible (not already user-visible) and internal changes. It opens by itself on the first launch of a new version. The release process has the agent write the entry when a release is cut, not with each PR. The changelog summary also replaces the generated GitHub release notes.

## Acceptance Criteria

What's new screen shipped, opens once after an update, release checklist and workflow updated.

