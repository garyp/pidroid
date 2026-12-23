---
id: pid-pgh1
status: closed
deps: []
links: []
created: 2026-12-22T10:25:13Z
type: feature
priority: 2
tags: [ui, core, security, owner-observations]
---
# Make the 1 hour approval apply to this conversation by default

Owner observation (2026-12-22, from using the app). '1 hour' grants in every conversation. The permission is given in the context of one conversation, so the owner thinks 1 hour in this conversation makes more sense as the default. ui/lib/trusted/approval_card.dart (_scopeHelp, _defaultScope), core/pidroid-core/src/broker/grants.rs.


## Notes

**2026-12-22T11:42:34Z**

Owner decision (2026-12-22): '1 hour' always means this conversation. The all-conversations hour is dropped; Always still covers every conversation.

**2026-12-22T15:57:14Z**

Implemented on claude/approval-card-scopes.
