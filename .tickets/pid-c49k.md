---
id: pid-c49k
status: closed
deps: []
links: []
created: 2026-12-22T10:25:13Z
type: feature
priority: 2
tags: [ui, core, security, owner-observations]
---
# Offer 'This conversation' when approving a scheduled action

Owner observation (2026-12-22, from using the app). The schedule approval card has no 'This conversation' option, so an agent that schedules the next action after each one fires must ask every time. Today this is deliberate: scheduling is once only (lasting_offered in core/pidroid-core/src/broker/approvals.rs; broker/grants.rs refuses a stored /schedules grant).


## Notes

**2026-12-22T11:42:34Z**

Owner decision (2026-12-22): Yes, offer 'This conversation' for scheduling, accepting that an agent can then keep rescheduling itself, running and spending unattended until the grant is revoked.

**2026-12-22T15:57:14Z**

Implemented on claude/approval-card-scopes.
