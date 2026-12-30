---
id: pid-vyms
status: in_progress
deps: []
links: []
created: 2026-12-25T16:27:40Z
type: bug
priority: 3
tags: [ui, ux]
---
# Stop the Inbox count badge on the menu button being cut off at the top

The count badge over the app bar's menu button (ui/lib/shell.dart) is cut off at the top. Seen 2026-12-25 on run.cloud during the upgrade check, on main 1befc0d1; screenshot release-2.2.0/2-pending-extension-proposal-after-update.png in the project files. Cosmetic. 2.1.0 wraps the button in a badge too; not compared with 2.1.0 on screen.

## Acceptance Criteria

The whole badge is visible on an emulator.


## Notes

**2026-12-29T13:46:06Z**

Owner screenshot 2026-12-29 also shows the badge's icon hard to see.

**2026-12-30T08:09:17Z**

Seen again at large font on an emulator (pid-jcjc check): the 1 is clipped at the top. Screenshots in /mnt/project-files/pid-jcjc/.
