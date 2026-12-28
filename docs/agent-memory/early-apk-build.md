---
name: early-apk-build
description: start the debug APK build in the background once implementation is finished
last-checked: 2026-12-28
---

When the implementation is finished and the change will need an emulator run, start the debug APK build in the
background and do code review and PR checks meanwhile. If review changes code, rebuild incrementally. A cold build
started only after review has cost about 40 minutes of waiting.
