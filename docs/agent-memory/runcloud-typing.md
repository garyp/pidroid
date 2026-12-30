---
name: Typing into a run.cloud emulator
description: type_text drops text at a colon; set the clipboard and paste with Control+V instead
last-checked: 2026-12-30
---

- The run.cloud `type_text` tool stopped at the first `:` on a PiDroid debug APK, so a `pidroid-call:<tool> <args>`
  message (the in-app mock's tool-call marker) did not arrive whole. Use `runcloud android set-clipboard <id> <text>`,
  focus the field, then press `v` with Control.
- The debug app needs any key saved for the first built-in provider and a model picked before the mock answers.
- To clear a prefilled field (Rename), Ctrl+A does nothing: press `end`, then hold the on-screen keyboard's backspace
  with a 5 s `gesture` (2026-12-30).
