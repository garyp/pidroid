---
id: pid-csvm
status: open
deps: []
links: []
created: 2026-12-24T22:34:59Z
type: task
priority: 3
tags: [release-ci, android, tests]
---
# Release check: nothing runs the shipped arm64 APK

The release pipeline builds and inspects the arm64-v8a APK but never runs it: run.cloud has only x86_64 emulators, whose ARM translation crashes it at Core.init (docs/agent-memory/arm64-on-runcloud.md). Decide how a release gets a run of the shipped file before it is published, for example an ARM device service or a phone step before publishing.


## Notes

**2026-12-25T01:09:59Z**

Option to weigh: mask jni ExceptionCheck's result to its low byte (under run.cloud's ARM translation it arrives with extra bits set; a build with the mask starts normally, see docs/agent-memory/arm64-on-runcloud.md). If that is safe to keep in the real app, the release flow could run the exact published arm64 file on an emulator while it is still a draft.
