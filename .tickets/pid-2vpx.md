---
id: pid-2vpx
status: open
deps: []
links: []
created: 2026-12-24T17:17:57Z
type: bug
priority: 3
tags: [ui, tests]
---
# Look into one app freeze on a run.cloud emulator (ANR on Back with the keyboard up)

Seen once on the debug APK of PR 185 on 2026-12-24: after a Back press with the keyboard up in Chat (a write approval card shown), Android showed 'PiDroid debug isn't responding' (input dispatching timed out, 5 s). adb commands and accessibility reads on that emulator also timed out, so it may be the emulator. The ANR's CPU sample showed RenderThread in the kernel. Not tried again on a fresh emulator. Reproduce on a release or dev build before looking further.

