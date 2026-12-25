---
id: pid-ipil
status: open
deps: []
links: []
created: 2026-12-25T02:54:49Z
type: feature
priority: 3
parent: pid-40lr
tags: [core, daily-reliability]
---
# Keep an approved change until there is room to install it

With storage full, an approved source change is lost if its version cannot be written (install_snapshot uses up the approval; the user is asked to have it proposed again), and one whose build keeps failing is dropped after PROPOSAL_TRIES (5) tries. Keep it until there is room. Not for 2.2.0 by default: product accepted the gap (2026-12-25); product sets the priority.

## Acceptance Criteria

A change approved while storage is full installs after space is freed, without a new proposal.

