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

