---
id: pid-sgai
status: open
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: chore
priority: 2
tags: [phase-8, review, tests, security, ui]
---
# Security-boundary widget test: a chat SurfaceView cannot run openModelPicker

The gate that only hands pidroid-app actions to SurfaceView when openModelPicker is passed (ui/lib/surface_view.dart:252) holds by construction but has no test. Add a Flutter widget test that a chat SurfaceView (no openModelPicker) cannot run a pidroid-app openModelPicker action, and that the slot/dialog surfaces cannot either, while the status-line (host-owned) can. Source: Phase 8 final review, 2026-12-19 (docs/superpowers specs: extension UI surfaces, epic pid-3q46). (deferred Task 5 minor, ranked above the other test items)

## Acceptance Criteria

Widget test fails if the gate is removed.

