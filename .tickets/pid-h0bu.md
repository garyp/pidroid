---
id: pid-h0bu
status: open
deps: [pid-d2n7]
links: []
created: 2026-12-19T14:21:39Z
type: task
priority: 3
external-ref: gh-146
parent: pid-zjnl
tags: [phase-15, tests, android]
---
# Scheduling: fake-clock emulator journey (process kill, awake-cap pause, cancel)

Journey with a fake clock: a one-shot schedule fires across a process kill; the awake cap's pause still fires a sleeping schedule's alarm (alarmAt); cancel stops a waiting schedule and a running one. Durable supports now and setTimer (README L164). The early slice is covered by unit and focused tests only.


## Notes

**2026-12-21T15:04:30Z**

2026-12-21: two journeys now exist and passed on run.cloud (API 36): ui:schedule_reminder_fires (1-minute reminder fires with the app backgrounded, notification tap opens the conversation, feed entry) and ui:schedule_on_open_tap_delivers (zone card, skipped-time refusal, on_open tap delivers the prompt). Still open: a process kill before due, the awake-cap pause, and cancel, which need the fake clock.
