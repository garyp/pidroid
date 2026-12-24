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


## Notes

**2026-12-24T17:57:28Z**

Reproduced 2026-12-24 with a temporary main-thread watchdog in the debug build. Froze on 1 of 5 run.cloud emulator runs of main (6c893c82) and 5 of 9 of PR #185. Logged cases on both: main thread waits in HardwareRenderer.nSyncAndDrawFrame while Android's RenderThread and Flutter's 1.raster thread are runnable and accumulate only kernel CPU time, for over 10 s. Looks like the emulator's graphics stack rather than app code; not tried on a real phone. Repro: debug APK, park a run on an approval (pidroid-tool-write), then repeatedly paste into the composer, press Back with the keyboard up, open the drawer, press Back.
