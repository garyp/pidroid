---
id: pid-v21k
status: open
deps: []
links: [pid-i1eq]
created: 2026-12-28T21:54:40Z
type: task
priority: 3
tags: [runtime-js, core, ux]
---
# Look for the network when the app is opened, for a held scheduled run

A scheduled prompt held for want of a network (pid-i1eq, runtime-js/src/core/schedule/task.ts) looks again on a pause of up to 30 minutes, so a user who comes back online and opens PiDroid may wait that long. The product manager asked for a look on app open if cheap; it is not: nothing tells the runtime's sleeping tasks that the UI attached, so it needs a new path from App::app_opened or set_ui_visible into JS, which is new core surface.

## Acceptance Criteria

Opening the app with a network starts a held run without waiting for its next look.

