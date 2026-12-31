---
id: pid-o3g1
status: closed
deps: [pid-1l8y, pid-vdfw]
links: []
created: 2026-12-28T12:56:21Z
type: chore
priority: 2
parent: pid-8far
tags: [tests, release-2-6]
---
# Check npm packages end to end against the real registry on an emulator

A quick check against registry.npmjs.org after the mock tests pass (owner, 2026-12-26). Design: docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md, section 12.

## Acceptance Criteria

Install and update of an extension with dependencies pass against the real registry.

