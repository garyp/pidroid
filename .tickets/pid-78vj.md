---
id: pid-78vj
status: in_progress
deps: []
links: [pid-cq8t, pid-fj19]
created: 2026-12-18T14:54:02Z
type: feature
priority: 2
parent: pid-40lr
tags: [ui, ux, owner-observations, daily-reliability]
---
# Inbox badge counts only approvals, not everything waiting

Owner observation (2026-12-18): "When there is something in the inbox waiting for me, it would be good to have a number badge over the inbox entry in the sidebar. It would also be good to have a badge over the hamburger menu even when the sidebar is closed."

A badge already exists on both: the drawer's Inbox destination (ui/lib/shell_drawer.dart) and the app bar's DrawerButton (ui/lib/shell.dart). Both count only pending approvals (inbox.approvals.length in shell.dart), while the Inbox also holds extension, skill and source proposals and notices (ui/lib/inbox/inbox_page.dart). So something waiting for the user often shows no number at all.

Wanted: a badge that reflects what is waiting in the Inbox, on the drawer's Inbox row and on the hamburger while the drawer is closed, updating live.

Open questions: what counts (only items that need an answer, or also notices, which have no seen/unread state today); how to distinguish notices if they count; the cap for multiple digits.

Acceptance: with a proposal and a notice waiting but no approval, both badges show a number and update without opening the drawer; an empty Inbox shows none.


## Notes

**2026-12-24T15:46:39Z**

Product decision (2026-12-24): the badge counts what needs an answer (approvals and proposals), not notices.
