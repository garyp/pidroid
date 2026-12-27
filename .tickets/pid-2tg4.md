---
id: pid-2tg4
status: open
deps: []
links: []
created: 2026-12-27T02:14:10Z
type: bug
priority: 3
tags: [core, ux]
---
# Two identical 'source folder is behind' Inbox items after updating 2.2.0 to 2.3.0

Seen in the 2.3.0 upgrade checks (2026-12-27): updating 2.2.0 to 2.3.0 with the source folder already behind leaves the old 'source folder is behind' Inbox item and files a new, identical one. Both clear once the folder is current. Pictures in the project folder release-2.3.0 (a1-behind-item-on-2.2.0.png, a2-b2-inbox-on-2.3.0.png, a3-b4-inbox-after-folder-current-2.3.0.png).

## Acceptance Criteria

After an update with the folder already behind, the Inbox shows one such item.

