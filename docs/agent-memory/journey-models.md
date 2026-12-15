---
name: Journey models
description: device journeys run on ant-ling's text-only model by default; desktop tests on an Anthropic row
last-checked: 2026-12-15
---

- The debug app keys the first built-in row (`providers::BUILTINS.first()`, `ant-ling` as of pi-ai 1.8), and new
  conversations start on that row's first model, `Ling-3.0-flash`, which takes text only. The desktop tests'
  `common::keyed_row` picks an Anthropic-messages row, whose models all take images.
- So a capability the desktop tests see can be missing on the device. pi-ai replaces images sent to a text-only
  model with a note, silently (found 2026-12-15 in `attachments_pick_and_send`).
- A journey that needs a capability picks a model that has it (`UiModel.images`, then `openModelPicker` and
  `pickModel`), as `attachments_pick_and_send` does.
