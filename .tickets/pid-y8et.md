---
id: pid-y8et
status: open
deps: []
links: []
created: 2026-12-26T15:03:27Z
type: bug
priority: 3
tags: [core, approvals]
---
# A notice for a refused schedule offers a grant that cannot be stored

Found while fixing pid-b9p5, by reading the code, not reproduced. broker::noticeable returns true for a /schedules request, so a CapabilityRequired notice (for example at the pending-approval cap) can offer a grant; grant_from_notice mints it with no conversation, which validate_spec refuses for schedules (core/pidroid-core/src/broker/mod.rs, grants.rs).

## Acceptance Criteria

A notice for a schedule request offers no grant, with a test.

