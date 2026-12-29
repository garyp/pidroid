---
id: pid-74kb
status: closed
deps: []
links: [pid-a3mv]
created: 2026-12-28T11:57:02Z
type: chore
priority: 3
tags: [docs, release-2-5]
---
# Start the emulator APK build while code review runs

2.4.0 retrospective. Threads started the Android app build only after review and PR checks, then waited on a cold build (the pid-ntoq thread waited about 40 minutes, 03:40 to 04:23 UTC). Add an agent memory note: start the debug APK build in the background when the implementation is finished, and rebuild incrementally if review changes code.

## Acceptance Criteria

A memory note in docs/agent-memory says it.

