---
id: pid-05tj
status: open
deps: []
links: []
created: 2026-12-28T07:56:33Z
type: chore
priority: 3
tags: [android, tests]
---
# Confirm the release build logs whether the prefilled cache loaded

pid-ysfy asks the owner for one adb logcat line on an arm64 phone ('base installed' with seeded=true, or 'cached base build'), but names an old dev APK. Check on an emulator that a release build prints those lines, so the owner can run the one command on the installed release with no special APK; if it does not, say what the owner should look at instead, and update pid-ysfy.

## Acceptance Criteria

pid-ysfy names a check that works on the installed release.

