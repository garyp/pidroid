---
id: pid-j5rv
status: in_progress
deps: []
links: []
created: 2026-12-22T10:25:13Z
type: feature
priority: 2
tags: [ui, ux, core, owner-observations]
---
# Show which conversation an approval card came from, and jump to it

Owner observation (2026-12-22, from using the app). Approval cards in the Inbox do not say which conversation they came from and offer no way back to it for context. Wanted: the card names the conversation and links to it. ui/lib/inbox/inbox_page.dart, ui/lib/trusted/approval_card.dart. Related: pid-w41x (timestamps).


## Notes

**2026-12-23T13:10:49Z**

Device run for this story must also run the calendar journeys J52 (calendar_events) and J53 (search and read one event): #163 changed their scope to Always and they have not run on a device.
