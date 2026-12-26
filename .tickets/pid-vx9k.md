---
id: pid-vx9k
status: closed
deps: []
links: []
created: 2026-12-26T13:55:38Z
type: bug
priority: 2
external-ref: gh-210
tags: [tests, ui]
---
# Fix model_picker_reaches_model: it expects the status row's token counts, not the percentage

The release journey model_picker_reaches_model (ui/integration_test/app_test.dart) failed on the 2.2.0 release commit 188fcb44: its last assertion waited for status-row text ending in '/ <context window>', while PR #210 (pid-lxgo) shows the context use as a percentage (e.g. 'Ling 3.0 Flash VL · high · <1%'). A test problem, not a product bug.

## Acceptance Criteria

The journey asserts the percentage form, which the row shows only when the context window is known, and passes on an emulator.


## Notes

**2026-12-26T13:55:38Z**

Fixed. The journey passed on a run.cloud x86_64 emulator (UI_ONLY=set_key_boots,model_picker_reaches_model, 2/2), with app code identical to 188fcb44.
