---
id: pid-1s3k
status: open
deps: []
links: []
created: 2026-11-28T00:00:00Z
type: feature
priority: 3
tags: [android]
---
# Share files into PiDroid from other apps

Receive files from other apps through Android's share sheet (ACTION_SEND / SEND_MULTIPLE).

- Removed from v1's scope in plan 1d Task 11b (commit 47b228b, "defer share-in to after v1 (owner)"); the composer's pickers stay. See the plan 1d Task 11 notes in docs/superpowers/plans/2026-11-27-pidroid-v2-phase1d-builtins.md and its rulings.
- Owner (2026-11-28): keep it for after v1. Needs its own design and an upstream check (latest Android and Flutter docs) before building.
