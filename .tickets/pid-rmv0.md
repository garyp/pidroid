---
id: pid-rmv0
status: open
deps: [pid-d2n7]
links: []
created: 2026-12-19T14:21:39Z
type: feature
priority: 3
external-ref: gh-146
parent: pid-zjnl
tags: [phase-15, ui, ux]
---
# Scheduling: show a user Stop's effect on schedules (paused since you stopped the app)

After a Task Manager or in-app Stop Rust does not auto-resume, so schedules wait until the app is opened (design F6 item 3, R4). Show that: the schedule section and later the Schedules screen say schedules are paused since the user stopped the app. Needs the Stop state exposed to the runtime or UI.

