---
id: pid-ion6
status: open
deps: [pid-h224, pid-1m5w, pid-cpwh]
links: []
created: 2026-12-31T16:50:55Z
type: task
priority: 2
parent: pid-sov5
tags: [phase-10, security, release-2-7, owner-observations, core]
---
# Trusted side split 6: reviews across the seam

Task 6 of docs/superpowers/plans/2026-12-31-trusted-side-split.md (paper review finding 1). The state of a review, what its card says and when it is applied move to pidroid-trusted; installing stays in the kernel as an effect whose outcome comes back as an event. Waits for pid-1m5w and pid-cpwh, which change this code. Nothing in step 2 waits for it. Its detailed plan is written when they have landed.

## Acceptance Criteria

Applying commits before the install starts, a second tap loses, and a start after a kill settles a half-done review, all through the seam and recorded.

