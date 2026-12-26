---
id: pid-2vpx
status: in_progress
deps: []
links: []
created: 2026-12-24T17:17:57Z
type: bug
priority: 2
tags: [ui, tests, daily-reliability]
---
# Look into one app freeze on a run.cloud emulator (ANR on Back with the keyboard up)

Seen once on the debug APK of PR 185 on 2026-12-24: after a Back press with the keyboard up in Chat (a write approval card shown), Android showed 'PiDroid debug isn't responding' (input dispatching timed out, 5 s). adb commands and accessibility reads on that emulator also timed out, so it may be the emulator. The ANR's CPU sample showed RenderThread in the kernel. Not tried again on a fresh emulator. Reproduce on a release or dev build before looking further.


## Acceptance Criteria

Checked before 2.2.0 is released: the same steps are run on a release build, and if that freezes too, they are tried on a
real phone.

A release build has no in-app mock, so parking a run on an approval needs another way (a real provider, or another state
that shows the same layout). A real phone needs the owner.

## Notes

**2026-12-24T17:57:28Z**

Reproduced 2026-12-24 with a temporary main-thread watchdog in the debug build. Froze on 1 of 5 run.cloud emulator runs of main (6c893c82) and 5 of 9 of PR #185. Logged cases on both: main thread waits in HardwareRenderer.nSyncAndDrawFrame while Android's RenderThread and Flutter's 1.raster thread are runnable and accumulate only kernel CPU time, for over 10 s. Looks like the emulator's graphics stack rather than app code; not tried on a real phone. Repro: debug APK, park a run on an approval (pidroid-tool-write), then repeatedly paste into the composer, press Back with the keyboard up, open the drawer, press Back.

## Trace and counts, 2026-12-24

Same steps on every build, one fresh run.cloud emulator per run (model "pixel", API 36), six cycles.

| Build | Runs that froze |
| --- | --- |
| PR #185, Impeller (the default) | 5 of 9 |
| main 6c893c82 | 1 of 5 |
| v2.0.0, debug build of the tag | 0 of 4 |
| PR #185, Impeller off (EnableImpeller=false) | 0 of 4 |

One further Impeller-off run is not counted: its taps landed in a Google sign-in screen. The last two rows ran about an
hour after the first two, with no default PR build beside them, so a change on run.cloud's side is not ruled out.
2.0.0 has no Stop button beside Send, so its composer differs from the PR's.

Trace from a frozen main run (watchdog in the debug build; CPU times in clock ticks, dumps about 5 s apart):

```
main blocked, dump 1
    at android.graphics.HardwareRenderer.nSyncAndDrawFrame(Native Method)
    at android.graphics.HardwareRenderer.syncAndDrawFrame(HardwareRenderer.java:487)
task 5941 p.pidroid.debug state=S utime=963 stime=43 wchan=futex_wait_queue
task 5968 RenderThread state=R utime=14 stime=333 wchan=0
task 5975 1.raster state=R utime=138 stime=407 wchan=0
main blocked, dump 2
    at android.graphics.HardwareRenderer.nSyncAndDrawFrame(Native Method)
    at android.graphics.HardwareRenderer.syncAndDrawFrame(HardwareRenderer.java:487)
task 5941 p.pidroid.debug state=S utime=963 stime=43 wchan=futex_wait_queue
task 5968 RenderThread state=R utime=30 stime=861 wchan=0
task 5975 1.raster state=R utime=147 stime=944 wchan=0
main blocked, dump 3
    at android.graphics.HardwareRenderer.nSyncAndDrawFrame(Native Method)
    at android.graphics.HardwareRenderer.syncAndDrawFrame(HardwareRenderer.java:487)
task 5941 p.pidroid.debug state=S utime=963 stime=43 wchan=futex_wait_queue
task 5968 RenderThread state=R utime=41 stime=1400 wchan=0
task 5975 1.raster state=R utime=159 stime=1481 wchan=0
```

**2026-12-25T08:26:31Z**

Owner, 2026-12-25: on a real phone, the back gesture with the composer open in a chat worked fine over a few tries. Taken to be the released 2.1.0, which does not have PR #185's composer, and no approval waiting was mentioned, so this does not by itself meet the check before 2.2.0.

**2026-12-25T11:16:18Z**

Seen once more on a run.cloud emulator (2026-12-25), on a v2.1.0 debug APK: "PiDroid debug isn't responding" at the first model picker. Relaunching the app recovered.

**2026-12-25T16:27:40Z**

"PiDroid debug isn't responding" appeared twice on 2026-12-25 during the 2.1.0 to 2.2.0 upgrade check: once on main 1befc0d1 (new conversation, keyboard opening) and once on 2.1.0. No trace captured; relaunching recovered.

**2026-12-26T07:56:00Z**

Owner, 2026-12-26: checks before 2.2.0 are skipped ("I'm ok skipping those checks and just validating the release build later"), so the release-build and phone check in the acceptance criteria does not gate 2.2.0; priority lowered to 2. Another project thread reported no freeze in six rounds on a run.cloud emulator, debug build of main plus PR 229.

**2026-12-26T14:49:46Z**

Moved out of the released 2.2.0 epic (pid-40lr) on 2026-12-26, unfinished; it has no parent until it is prioritised.

**2026-12-26T16:47:18Z**

Seen twice more on 2026-12-26 on a run.cloud emulator, debug APK of main near 41724b04 plus the own-code work (pid-b99w, pid-xeuj, pid-d25a), each recovered by waiting or relaunching. (1) 16:33 UTC, first model picker after saving a key, keyboard up, before any git or proposal call. ANR log: 194% kernel over 18 s; RenderThread 95% and 1.raster 90% kernel in the sample, memory and CPU pressure low. Same signature as the earlier trace. (2) 17:44 UTC (emulator clock), Back with the keyboard up then the drawer, after a proposal; no ANR log kept. Not from those changes: (1) ran none of their code, and neither touches the UI thread (the clone runs in the runtime process, the new check on a blocking task). main was not rerun; the table above records it freezing there.
