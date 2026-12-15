---
id: pid-1nm9
status: closed
deps: []
links: []
created: 2026-12-15T03:04:36Z
type: bug
priority: 1
tags: [android, runtime-js, tests]
---
# Fix Android attachments: a picked photo never reaches the model

Journey attachments_pick_and_send (ui/integration_test/app_test.dart) fails on the emulator: the mock's attach echo answers 'Images: 0 (). Paths: 20.jpg, plan.txt', so the photo is staged and its path line sent, but no image block reaches the request. The converter prepares it fine (logcat 'CONVERT op 2: 67474 bytes to 67495'). Found at the Phase 7b phase end (2026-12-15); it fails the same way on f68029e (main before 7b), so it predates 7b. It passed on 2026-12-05 (Images: 2). The desktop tests (core/pidroid-core/tests/attachments.rs, in-process runtime) pass. Suspects: the remote runtime child path on Android, image-budget putting the stored image back into the request (runtime-js/src/image-budget.ts), or the attachments built-in (runtime-js/src/builtins/attachments/index.ts). Start by running attachments.rs with PIDROID_TEST_RUNTIME=remote.

## Acceptance Criteria

attachments_pick_and_send passes on the emulator


## Notes

**2026-12-15T12:56:18Z**

Cause: the device journeys run on the first built-in row (ant-ling), whose first model, Ling-3.0-flash, takes text only, so pi-ai's transformMessages replaced the image with a note. The desktop tests use an Anthropic row. Models now report images (UiModel.images) and the journey picks an A model that takes them. Passed on the emulator 2026-12-15.
