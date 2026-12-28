---
id: pid-rwgz
status: open
deps: []
links: []
created: 2026-12-28T07:56:32Z
type: chore
priority: 3
tags: [android, security, tests]
---
# Check the release APK's exported components on an emulator (README item 39)

ui/android/README.md item 39 probes every activity, service, receiver and provider of the release APK with adb. It was an owner phone check (pid-dzh4) and has never been run. Product manager, 2026-12-28: run it on a run.cloud emulator instead. First find whether a release ships an x86_64 APK signed with the release key that an emulator can install (an arm64 APK crashes on run.cloud: docs/agent-memory/arm64-on-runcloud.md); if not, say what would be needed. Then add it to the release's emulator checks in docs/release/checklist.md.

## Acceptance Criteria

Item 39 passes on an emulator with a release APK and is in the release checklist, or a note says why an emulator cannot run it.

