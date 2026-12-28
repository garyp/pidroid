---
id: pid-g15b
status: open
deps: []
links: []
created: 2026-12-28T07:56:33Z
type: chore
priority: 3
tags: [android, security, tests]
---
# A small test overlay app, so the overlay shield is checked on an emulator (README item 39a)

ui/android/README.md item 39a checks that taps through an overlay app are dropped on approval cards and the sensitive Settings pages. It was an owner phone check (pid-dzh4) and has not been run, because it needs an overlay app. Product manager, 2026-12-28: build a minimal test app that holds SYSTEM_ALERT_WINDOW and draws a partial or full overlay, kept with the test tooling and never shipped, and run item 39a with it on a run.cloud emulator at release.

## Acceptance Criteria

Item 39a passes on an emulator with the test overlay app and is in the release checklist.

