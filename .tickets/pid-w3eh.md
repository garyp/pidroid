---
id: pid-w3eh
status: in_progress
deps: []
links: []
created: 2026-12-27T22:33:00Z
type: feature
priority: 2
parent: pid-brni
tags: [runtime-js, core, release-2-5]
---
# Build extensions as objects the harness registers

Build the design in docs/superpowers/specs/2026-12-27-extension-objects-design.md: definePiDroidExtension in pidroid:extension wraps Pi Durable's extension (owner chose wrapping, 2026-12-27), the runtime registers the exported object, registerCommand and onAction go away, and the built-ins, agent docs, examples and test sandbox move to the new shape.

## Acceptance Criteria

The design is built; an old-style extension from the 2.4.0 fixture is turned off with the notice, the assistant rewrites it offline from the bundled docs and it turns on again; a tool-only one stays on; the release notes name the break.

