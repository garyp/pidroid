---
id: pid-w5m2
status: open
deps: []
links: [pid-pqqz]
created: 2026-12-29T23:41:23Z
type: task
priority: 4
parent: pid-4lgq
tags: [limits, runtime-js, release-2-7]
---
# Write out a merge with any number of conflicts

A merge with abortOnConflict: false holds its conflicts in memory until they are in the index: merge.ts refuses more than 100,000, an estimate at about 300 bytes each. Page them, or read them from the trees again in each pass.

## Acceptance Criteria

The limit is gone, or measured.

