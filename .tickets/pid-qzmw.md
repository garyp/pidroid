---
id: pid-qzmw
status: open
deps: [pid-6lfw]
links: []
created: 2026-12-31T16:50:55Z
type: task
priority: 2
parent: pid-sov5
tags: [phase-10, security, release-2-7, owner-observations, core, ui]
---
# Trusted side split 3: plain requests, and approval card text in the trusted crate

Task 3 of docs/superpowers/plans/2026-12-31-trusted-side-split.md (design 4.6). The kernel turns a parsed request into plain data (Asked), and the text and fields of an approval card move to pidroid-trusted. Permission sentences (grant_sentence) stay in the core until their own slice (finding 13). Touches broker/card.rs, broker/path.rs and ui/inbox.rs.

## Acceptance Criteria

Every card shows the same text and offsets as before; card exchanges with hostile addresses and large numbers are recorded.

