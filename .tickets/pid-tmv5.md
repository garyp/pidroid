---
id: pid-tmv5
status: open
deps: []
links: []
created: 2026-12-29T21:19:31Z
type: bug
priority: 3
tags: [tests, flaky, android]
---
# Flaky: the emulator run sometimes fails before any journey: ui-go did not open

scripts/emulator-selftest.sh ui failed once in 24 runs on run.cloud (2026-12-29, UI_APK rerun of one journey) with 'FAIL: pidroid-debug://ui-go did not open': the screen 'UI journeys may start' was not seen within 60 s. No journey ran. Cause not looked into.

