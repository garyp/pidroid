---
id: pid-zsnn
status: open
deps: []
links: []
created: 2026-12-29T20:29:47Z
type: bug
priority: 3
tags: [tests, android]
---
# approval_from_notification fails when Android's notification cooldown notice shows above PiDroid's

Seen 2026-12-29 on run.cloud (API 36): in 3 of 5 fresh emulators whose first journey was approval_from_notification, the drive 'press Allow once' found no node within 20 s. Screenshots of one of them show why: Android's one-time notice 'Notification cooldown is now on' is the top notification, so Android draws PiDroid's approval below it collapsed, and its actions are not in the accessibility tree. The approval's notification itself is right. The approval then stays unanswered, and the journeys after it fail too: Android bundles PiDroid's notifications, and a tap on a line of the collapsed bundle opens the app without the notification's route. Rerunning on another emulator passes. Fix in scripts/emulator-selftest.sh, e.g. expand the app's own notification before a press in the shade, or clear the notice first.

## Acceptance Criteria

approval_from_notification passes on an emulator that shows the cooldown notice.

