---
id: pid-ntft
status: open
deps: []
links: [pid-1l8y]
created: 2026-12-30T02:13:09Z
type: feature
priority: 3
parent: pid-4lgq
tags: [release-2-7, core, runtime-js, limits]
---
# Load a built file into the runtime in pieces, so one built file is not limited to the 16 MiB frame

Owner decision 40. The runtime receives a built file in one frame of at most 16 MiB, so one built file of an extension or of a package bundle cannot be larger. 2.6.0 names this limit on the card (packages, pid-1l8y). Load a built file in pieces so its size is bounded by the phone's memory and storage, not by the frame. Source: the architect's review of the npm loader plan (2026-12-30), project files architecture/review-2.6.0/npm-loader-plan-architect-review.md.

## Acceptance Criteria

A built file larger than 16 MiB loads on an emulator; the card no longer names the frame limit.

