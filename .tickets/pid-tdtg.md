---
id: pid-tdtg
status: closed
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


## Notes

**2026-12-26T18:13:24Z**

Done as docs/superpowers/plans/2026-12-26-egress-destructive-push.md; the rule is in core/pidroid-core/src/egress/push.rs and the architecture spec section 7.3, Git pushes. Not covered: refs changed through an API such as GitHub REST or GraphQL (docs/release/known-limits.md).

2.3.0 release note: "PiDroid now checks every git push itself. One that would delete or overwrite a branch or tag is sent only if you allowed it, whichever tool or extension makes it."

**2026-12-26T20:12:00Z**

After a security review, reading a push is bounded as a whole: at most 1000 commands and 20 destructive ones (more is refused), and limits on the ancestry headers, on the commits and parents kept and on the history walked; past those an update counts as an overwrite. Aborting the fetch ends the reading.
