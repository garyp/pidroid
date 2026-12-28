---
id: pid-5ehv
status: in_progress
deps: []
links: []
created: 2026-12-27T20:23:24Z
type: task
priority: 3
tags: [core, ux]
---
# Tell the user when a scheduled agent run fails for want of a provider

With no usable provider a scheduled run ends with an error row in its conversation ("Provider is not configured: <id>") and no notification or Inbox notice (seen in core/pidroid-core/tests/app.rs schedules_with_no_provider, pid-82bs). Same as after removing the last key while running. The architect asked for one notice; product decides the wording.

## Acceptance Criteria

A scheduled run refused for want of a provider shows one notice, or product records that the transcript row is enough.


## Notes

**2026-12-28**

A `report` schedule still posts `"<label>" didn't finish.` besides the no-provider notification. No clean fix found:
the schedule built-in must not know of the core's notice (owner decision 35), and Rust could drop the built-in's post
only by guessing it from conversation and title, which would also drop a reminder of the same label, and would race:
Durable calls `onRunEnd` after publishing the commit that wakes the report task (pi-durable `harness/run-ends.js`).
Product decides: accept two notifications, or an official `pidroid:*` API that says a run was refused for want of a
provider, which the built-in can use once built-ins have moved (pid-10x0).
