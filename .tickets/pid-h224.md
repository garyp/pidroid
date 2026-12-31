---
id: pid-h224
status: open
deps: [pid-6uf2]
links: []
created: 2026-12-31T16:50:55Z
type: task
priority: 2
parent: pid-sov5
tags: [phase-10, security, release-2-7, owner-observations, core, tests]
---
# Trusted side split 5: answers, cards and saved permissions across the seam

Task 5 of docs/superpowers/plans/2026-12-31-trusted-side-split.md (design 4.4, 4.7). Answering a card, listing cards, listing, adding and removing permissions and allowing from an Inbox item become events. After it the core writes grants and approvals only when it ends a call. Merged right after task 4. Ends step 1 for permissions.

## Acceptance Criteria

A test with SQLite's authorizer (the one task 1 installs, since a connection has only one) proves each side writes only the tables and columns the plan gives it; a card waiting in 2.6.0 data is answered after the update and takes effect once.

