---
id: pid-5omj
status: in_progress
deps: []
links: []
created: 2026-12-28T11:57:02Z
type: chore
priority: 3
tags: [tooling, release-2-5]
---
# Run CI on pushes to main

2.4.0 retrospective. .github/workflows/ci.yml runs on pull_request only, so the combined state of main after several merges is never checked until the next PR or the release. During 2.4.0 a thread checked main by hand after two other merges landed just before its own (PR #288, about 12 minutes). Add a push trigger for main. Nothing waits on it, and standard runners are free for this public repository. CLAUDE.md already says to fix a failure that reaches main at once.

## Acceptance Criteria

CI runs on a push to main and a failure there is visible.

