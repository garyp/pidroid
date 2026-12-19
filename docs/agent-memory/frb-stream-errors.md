---
name: A refused frb watch is an unhandled Dart error
description: a Rust `watch_*` that returns Err reaches Dart as an unhandled error, not the stream's onError; don't call one with input it refuses
last-checked: 2026-12-19
---

- flutter_rust_bridge's generated code for a `StreamSink` function runs the call in `unawaited(handler.executeNormal(...))`
  and returns `sink.stream`. When the Rust function returns `Err`, that future rejects outside the stream: `listen(...,
  onError:)` never sees it, and in a widget or integration test it fails the test as "The following UiError was thrown
  running a test: Instance of 'UiError'" with a stack ending in `SseCodec.decodeObject` (no message: the generated
  `UiError` has no `toString`).
- Seen 2026-12-19: the chat page built with an empty conversation id before any conversation existed, and
  `watch_ui_slots` refused it as `invalid`; every device journey run failed on its first test.
- Guard the Dart side so it never asks (e.g. skip the watch for an empty id). `ui/test/fake_gateway.dart`'s `uiSlots`
  raises the same unhandled error for an empty id, so widget tests catch a regression.
- When a test fails with a bare `Instance of 'UiError'` and the body didn't throw it (the journey harness names a
  thrown UiError's code and message), look for a `watch_*` call with refused input.
