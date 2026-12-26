---
id: pid-tdtg
status: in_progress
deps: [pid-40lr]
links: [pid-tv97]
created: 2026-12-25T13:02:45Z
type: feature
priority: 2
parent: pid-2jly
tags: [security, core, runtime-js, conversation-and-approvals]
---
# Enforce git's force push and remote delete in Rust egress

The force push and remote branch delete card is enforced only by the approvals gate: the push's own requests are the ordinary ones (runtime-js/src/builtins/git/index.ts, destructivePushRequest). The gate's input binding (architecture spec section 7.3, Approved input) is an integrity check on values the runtime reports, not a boundary (owner decisions 13 and 14, docs/superpowers/decisions/2026-11-24-pidroid-v2-owner-decisions.md). Have Rust egress recognise a destructive receive-pack request and require the card's answer for it. Follow-up of pid-tv97, docs/superpowers/plans/2026-12-25-approved-input-binding.md.

## Acceptance Criteria

A force push or remote delete that no card was answered for is refused by Rust, with a test.

