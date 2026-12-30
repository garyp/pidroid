---
id: pid-17pe
status: open
deps: []
links: [pid-g4yv]
created: 2026-12-30T03:22:27Z
type: feature
priority: 3
tags: [runtime-js, design, owner-observations]
---
# Temporal in the runtime, then remove pidroid:time

Owner decision 39: time is covered by web standards. quickjs-ng has no Temporal: take it from upstream if it adds it, else size a polyfill (it needs the Intl of docs/superpowers/specs/2026-12-30-time-zones.md). Then remove pidroid:time, whose resolve(local, zone) is the one thing Date and Intl lack, keeping a deprecated alias for a release first (architect, 2026-12-30), with a release note.

## Acceptance Criteria

Temporal works in the phone's zone; pidroid:time is deprecated, then removed.

