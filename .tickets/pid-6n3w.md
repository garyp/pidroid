---
id: pid-6n3w
status: in_progress
deps: []
links: []
created: 2026-12-31T05:34:50Z
type: bug
priority: 2
parent: pid-8far
tags: [core, review, release-2-7]
---
# Resolving fails when an optional dependency has no matching version or lacks a dependency of its own

core/convert/src/resolve: an optional dependency that exists but has no version matching its range, or whose own required dependency cannot be had, fails the whole resolution. npm leaves such an optional dependency out. Only an optional dependency whose name there is no package of is done without (Registry::drop_absent, mod.rs reqs filter). Source: re-review of the on-phone resolver (pid-vdfw).

## Acceptance Criteria

Converter tests for both cases give a lock without the optional package.

