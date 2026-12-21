---
id: pid-rmv0
status: closed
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


## Notes

**2026-12-21T15:37:56Z**

Ruling (controller, 2026-12-21): a user Stop gives the app no chance to warn and the runtime is stopped, so a paused line would never be seen. Instead a schedule delivered more than 5 minutes late says so, cause-neutral: reminder text gets a 'Due <time>, shown late because PiDroid wasn't running.' line, feed entries carry lateMs and read '(late)', a late prompt tells the agent, and the item note says 'ran late'. Recorded in the conversation-tree design, Phase 9 early slice, 'Late deliveries'.
