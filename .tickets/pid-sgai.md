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

`SurfaceView` (`ui/lib/home/surface_view.dart:83-89, 252-257`) gets the `pidroid-app` catalog, whose `openModelPicker` action (`ui/lib/app_catalog.dart:18-38`), only when an `openModelPicker` callback is passed. The gate holds by construction but has no test (`ui/test/ui_slots_test.dart`, `catalog_test.dart` and `model_picker_test.dart` cover the picker itself).

Add a Flutter widget test that:
- a chat `SurfaceView` (no `openModelPicker`) cannot run a `pidroid-app` `openModelPicker` action;
- the slot-dialog and custom-input surfaces cannot either;
- the status line (host-owned) can.

## Acceptance Criteria

The widget test fails when the gate in `surface_view.dart` is removed.
