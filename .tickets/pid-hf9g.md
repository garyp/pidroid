---
id: pid-hf9g
status: open
deps: []
links: [pid-6d6n]
created: 2026-12-29T12:36:10Z
type: task
priority: 2
tags: [release-2-6, runtime-js]
---
# Drop the DeviceError export from pidroid:device

DOMException fits only partly (device errors carry fields), so the error stays, and extensions test e.name === "DeviceError" and e.code as web code does, with no exported class. Breaks an installed extension that imports the class, so it ships with the other 2.6.0 API changes and goes in the release notes. Update the built-ins and the guide.

Source: the software architect's note of 2026-12-29 (project files, architecture/extension-api-choice-decision.md, sections 3 to 5).

## Acceptance Criteria

The class is no longer exported, and the guide and release notes say what to test instead.

