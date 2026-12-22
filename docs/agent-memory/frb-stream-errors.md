---
name: A refused frb watch is an unhandled Dart error
description: a `watch_*` that returns Err reaches Dart as an unhandled error, not the stream's onError; never call one with input it refuses
last-checked: 2026-12-19
---

- flutter_rust_bridge's generated code for a `StreamSink` function runs the call in `unawaited(handler.executeNormal(...))`
  and returns the sink's stream (`ui/lib/src/rust/frb_generated.dart`, `crateUiApiWatchUiSlots`). When the Rust function
  returns `Err`, that future rejects outside the stream: `listen(..., onError:)` never sees it, and in a widget or
  integration test it fails the test as "The following UiError was thrown running a test: Instance of 'UiError'". The
  generated `UiError` has no `toString`, so the message is blank.
- Guard the Dart side so it never asks a `watch_*` for input Rust refuses. Example: `UiSlotsBuilder._subscribe`
  (`ui/lib/conversation/ui_slots.dart`) skips `watch_ui_slots` for an empty conversation id, which Rust refuses as
  `invalid`.
- `ui/test/fake_gateway.dart`'s `uiSlots` raises the same unhandled error for an empty id, so a widget test catches a
  missing guard.
- When a test fails with a bare `Instance of 'UiError'` and its body didn't throw it (the journey harness names a
  thrown UiError's code and message, `ui/integration_test/app_test.dart`), look for a `watch_*` call with refused input.
