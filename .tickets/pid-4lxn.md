---
id: pid-4lxn
status: in_progress
deps: [pid-vdfw]
links: []
created: 2026-12-30T16:28:35Z
type: task
priority: 1
tags: [release, release-2-6]
---
# Release 2.6.0

Cut 2.6.0 (docs/release/checklist.md). Its dependencies are what the release cannot ship without: add one to hold the release. pid-vdfw is one: the loader of extensions with npm packages (pid-1l8y) installs only from a lock the extension already has, so without the resolver on the phone the assistant cannot add a dependency, and the card cannot give the size of a download. Source: product manager, review of PR 466, 2026-12-30.

## Acceptance Criteria

2.6.0 is published with every dependency of this ticket closed.

