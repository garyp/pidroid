---
id: pid-356j
status: open
deps: []
links: []
created: 2026-12-07T00:00:00Z
type: feature
priority: 4
tags: [core, android]
---
# Calendar writes

Phase 6 shipped the calendar read-only, as a device provider. Writes come later (owner's v2 list, 2026-12-07). The Phase 6 design leaves the verb defined but the host unimplemented: no WRITE_CALENDAR permission in release and no device.write host function (docs/superpowers/specs/2026-12-10-pidroid-v2-phase6-permissions-and-device-sources-design.md, "Calendar writes"). Needs its own design: permission cards, the write verb's grant shape, and an upstream check of Android's CalendarContract.

