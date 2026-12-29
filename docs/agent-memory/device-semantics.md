---
name: Screen reads turn semantics on in the app
description: each run.cloud accessibility read turns Android accessibility on for about 50 ms; Flutter holds a SemanticsHandle meanwhile
last-checked: 2026-12-29
---

- While the emulator run's driver reads the screen (`wait_node`, a drive's `tap`, `pick` or `expect`), Android
  accessibility is on for about 50 ms and Flutter's binding holds a `SemanticsHandle` for it (seen by polling
  `debugOutstandingSemanticsHandles` in a journey on run.cloud: 1, then 2, then 1 at each read).
- `flutter_test` reports a handle held as a test ends as "A SemanticsHandle was active at the end of the test".
  `pidroidTest` releases it (`ui/integration_test/platform_semantics.dart`); a `testWidgets` of its own in an
  integration test needs the same.
