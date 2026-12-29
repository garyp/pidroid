---
id: pid-g0fy
status: open
deps: []
links: []
created: 2026-12-29T12:36:42Z
type: task
priority: 3
tags: [release-2-6, runtime-js, owner-observations]
---
# Drop the DeviceError export from pidroid:device

Owner decision 39, docs/superpowers/specs/2026-12-29-extension-api-choice.md section 3 and section 5 item 4: keep our device error and its fields, but drop the exported class; extensions test e.name === "DeviceError" and e.code, as web code does. Small. A break for an installed extension that imports the class, so it ships with the other 2.6.0 breaking changes and is named in the release notes.

## Acceptance Criteria

The export is gone, built-ins test e.name, and the release notes name the break.

