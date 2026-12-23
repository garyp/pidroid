---
id: pid-0bxa
status: closed
deps: []
links: []
created: 2026-12-22T10:25:13Z
type: bug
priority: 2
tags: [ui, ux, owner-observations]
---
# Approval card: with Once selected, the site buttons say 'for 1 hour'

Owner observation (2026-12-22, from using the app). With Once selected the card shows Deny, Allow page, and 'Allow site for 1 hour' buttons, which contradicts the Once chip and duplicates the 1 hour chip. Seen on web fetch; probably other page cards. ui/lib/trusted/approval_card.dart (siteLabel), SITE_FOR_HOUR and DOMAIN_FOR_HOUR in core/pidroid-core/src/broker/approvals.rs.


## Notes

**2026-12-22T11:42:34Z**

Owner decision (2026-12-22): Once shows only Deny and Allow page. Site and subdomain buttons appear only with a longer duration picked.

**2026-12-22T15:57:14Z**

Implemented on claude/approval-card-scopes.
