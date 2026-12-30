---
id: pid-a3mv
status: in_progress
deps: []
links: [pid-74kb]
created: 2026-12-29T17:08:44Z
type: chore
priority: 3
tags: [release-2-6, tooling]
---
# Make the early emulator APK build actually happen

2.5.0 retrospective. The 2.4.0 fix (pid-74kb, docs/agent-memory/early-apk-build.md: start the debug APK build once implementation is finished) was not followed in at least two threads: pid-i1eq and pid-qabj started the build only after review and PR checks (their checklists, 2026-12-28 20:54 and 2026-12-29 00:47 UTC). The reason was not asked. Find out whether building beside the tests in one container really saves time (CPU, disk); then either have a script start the build or drop the note.

## Acceptance Criteria

The time with and without a parallel build is measured, and the note is replaced by a script step or removed.

