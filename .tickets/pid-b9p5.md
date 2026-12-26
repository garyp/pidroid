---
id: pid-b9p5
status: closed
deps: [pid-40lr]
links: []
created: 2026-12-25T10:12:46Z
type: bug
priority: 1
parent: pid-2jly
tags: [security, core, runtime-js, conversation-and-approvals]
---
# A lasting answer on a reminder's schedule card also covers scheduled agent runs

schedule_create declares write /schedules/<conversation> for both a reminder and an agent run with a prompt (core/pidroid-core/src/broker/request.rs, Request::schedule). Grants are keyed by verb and path, so a 'This conversation' or '1 hour' permission given on a reminder's card also covers later unattended agent runs, which cost money. Found while fixing pid-0g0f (docs/superpowers/plans/2026-12-25-tinfoil-fetch-approval.md, Other findings).

## Acceptance Criteria

A permission given for a reminder does not allow scheduling an agent run, with a test.


## Notes

**2026-12-26T15:03:34Z**

Fixed: Rust grants a schedule with a `prompt` on /schedules/<conversation>/run (docs/superpowers/plans/2026-12-26-schedule-run-permission.md). Release note (for the PR and release notes, not docs/CHANGELOG.md): "Reminders and scheduled AI runs are now allowed separately. A permission given for scheduled work in 2.2.0 covers reminders only, so the next AI run asks; a lasting Deny given in 2.2.0 still blocks both. From now on, denying an AI run blocks AI runs only, and denying a reminder blocks both."

**2026-12-26T16:44:59Z**

Shown on a run.cloud emulator (debug build, mock model): after a reminder was allowed for This conversation, a schedule with a prompt in the same conversation asked with its own card mentioning cost, and Settings, Permissions listed the two grants apart.
