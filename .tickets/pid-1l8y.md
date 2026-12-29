---
id: pid-1l8y
status: open
deps: [pid-u2z3]
links: []
created: 2026-12-28T12:56:21Z
type: feature
priority: 2
parent: pid-8far
tags: [core, runtime-js, ui, security, release-2-6]
---
# Build an extension from its lock and show its packages on the card

Bundle a version that has a lock; keep shared packages out with PiDroid's Rolldown plugin; warn on a version mismatch; the Packages section on the install and update cards; locks stored per version and packages carried in backups; old versions with unused dependencies keep loading. Design: docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md, sections 4.2, 5.1 and 5.6. Ships together with the resolver.

## Acceptance Criteria

An extension with a dependency installs from a lock, runs on an emulator, and turns back on and restores offline.

