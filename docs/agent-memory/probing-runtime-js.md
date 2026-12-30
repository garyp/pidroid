---
name: Probing the runtime's JavaScript on an emulator
description: The runtime's console output never reaches logcat, and an updated debug APK can keep running the old JavaScript; put a probe's result in the sent message and install on a new emulator
last-checked: 2026-12-30
---

- `console.log` in the isolated `:runtime` process does not show in `runcloud android logs` (no logger there).
- To read a value from the running runtime, append it to `text` at the top of `admitSend`
  (`runtime-js/src/harness-adapter.ts`, the path the composer takes), send a message and read the bubble.
- Installing a new debug APK over the old one did not pick up changed runtime JavaScript (2026-12-30); create a new
  emulator for each build. A probe that throws shows as "Couldn't send that; try again."
