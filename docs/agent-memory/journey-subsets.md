---
name: Journey subsets
description: device journeys build on earlier ones; a UI_ONLY subset must include what they depend on
last-checked: 2026-12-15
---

- The journeys in `ui/integration_test/app_test.dart` share one app install and run in file order, and some read
  what an earlier one left. `new_conversation_isolated` opens the `hello` conversation and waits for the
  `Sign in to your account` surface, which `render_ui_inline_and_pin` makes; without it, it times out after 5 s.
- Before choosing `UI_ONLY=...`, read each chosen journey for text it expects from earlier ones and add those
  journeys (in their file order). `set_key_boots` comes first in every subset.
