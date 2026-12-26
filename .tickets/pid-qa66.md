---
id: pid-qa66
status: closed
deps: []
links: [pid-js91]
created: 2026-12-24T21:23:46Z
type: feature
priority: 2
parent: pid-40lr
tags: [ui, ux, daily-reliability]
---
# Repeat what a tall source or skill card approves next to its buttons

Approval and extension cards repeat what is being approved by the buttons when taller than the screen (ui/lib/trusted/arming.dart, summaryKey). Source and skill cards do not; they show only in the Inbox. From the product review of PR 191.


## Notes

**2026-12-26T07:39:46Z**

Dropped by the owner, 2026-12-26: 'I do agree that consistency is important. I'm not sure the repeat is needed for an approval card either. I'd remove it from there and drop qa66.' Closed without the work; the repeat is removed from approval cards instead (see the linked ticket).
