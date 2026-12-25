---
id: pid-88od
status: closed
deps: []
links: []
created: 2026-12-25T08:40:25Z
type: feature
priority: 1
parent: pid-40lr
tags: [core, daily-reliability]
---
# Replay and test code edits when the interface number changes

An APK update that bumps INTERFACE_VERSION sets every approved code edit aside without comparing anything (core/pidroid-core/src/jsbuild/reconcile.rs replay), and the Inbox says the change conflicts. The owner asked (2026-12-25): test the edits like in a normal update and accept them if they work with the new interface version. Replay and test them on the normal path; set aside only on a conflict, a failed test, or a call to a host function this version no longer has, and say so in the notice. Design: docs/superpowers/specs/2026-12-16-pidroid-v2-git-source-editing-design.md section 4.

## Acceptance Criteria

Edits approved on 2.1.0 are carried over by an update with a newer interface number, shown on a run.cloud emulator; an edit calling a removed host function is set aside with a notice naming it; PR workflow tests pass locally. In before 2.2.0 ships.


## Notes

**2026-12-25T09:12:27Z**

Downgrade ruling: edits made on a newer interface than the app's (a backup restored under an older PiDroid) stay set aside, since nothing lists what that version lacks.

**2026-12-25T11:39:30Z**

Fixed by PR 202, merged 2026-12-25.
