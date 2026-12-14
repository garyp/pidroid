---
id: pid-vx3n
status: open
deps: [pid-xefg]
links: [pid-dk3l]
created: 2026-12-13T15:15:41Z
type: task
priority: 2
external-ref: gh-113
tags: [phase-7, core, security]
---
# Bound describeDerived() output in Derived::compute

Rust validates the names and tool views that the booted code's describeDerived() returns, but not their counts and lengths. Add bounds (final review, Task 8a row; suggested for Phase 8). core/pidroid-core/src/jsbuild/.

