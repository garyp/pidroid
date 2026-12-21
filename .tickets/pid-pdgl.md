---
id: pid-pdgl
status: open
deps: [pid-d2n7]
links: []
created: 2026-12-19T14:21:43Z
type: chore
priority: 3
external-ref: gh-146
parent: pid-zjnl
tags: [phase-15, review]
---
# Schedule early slice: deferred review minors

Small review findings deferred from the early schedule slice (PR #146). Tick each when fixed; drop any the final branch review fixes.

- [x] SystemClock::local_offset_secs uses libc while Clock::zone uses jiff (two sources of zone truth): fixed, `local_offset_secs` now derives from `Clock::zone`. Verifying time_now's zone on a device remains.
- [x] Closed: no `preserve_order` feature is enabled in `core/`, and the JS `scheduleRequest` sorts keys too, so both orders match.
- [ ] A schedule sleeping past due could re-fire the alarm once per cap window (bounded); a pause test uses a fixed 200 ms sleep; doc wrapping in agent.rs from_js and the app.rs module doc.
- [ ] A forging app can store unbounded tap signals on a live task; a second pending tap overwrites the first during a cold start.
- [x] USER_SIDE in harness-adapter.ts omits the scheduled kinds: fixed; both scheduled kinds are user-side, and `transcript` skips an entry with no model content (a reminder's notice).
- [x] Closed: an empty label renders "Scheduled: ", but the tool refuses an empty or blank label, so the case is unreachable.
- [ ] Schedule dedupe relies on the item not being pruned (a createTask key would be sturdier); long lines in tools.ts; the section shows "due" for waiting and running items.
- [ ] A cancel between the due snapshot and the post can still show the reminder; the notice entry is written even when the post failed; cancelSchedule doc wrap.
- [ ] Loose regex assertions in the schedule copy test.
- [x] A cancelled schedule in its report phase still counted toward the live limit for up to 24 hours: fixed, the report sleep lists a `cancel-report` `Cancel` key, so the cancel ends the task at once.
- [x] `App::notification_tapped` mapped every `AgentError` to `AppError::Invalid`: fixed, it checks the tap itself (`Invalid`) and maps other errors through the usual agent-error conversion. Only the malformed-tap path has a test (`notification_tapped_reaches_the_runtime`); a runtime failure needs fault injection.
- [x] A time the clocks skip is refused before the approval card (the `/schedules` request carries the raw `at`; the broker checks it in `zone` or the clock's zone), not after approval in the tool; the tool keeps its own check as defence in depth.
