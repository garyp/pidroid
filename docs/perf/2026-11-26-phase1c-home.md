# Phase 1c Home cold start (measured 2026-11-27)

## What is timed

`PidroidUi home_ms=<n>` (tag `flutter`). Home logs it once, after the first frame that shows
the first `home()` value. `n` is `SystemClock.elapsedRealtime() - Process.getStartElapsedRealtime()`,
so the time runs from the process start to Home on screen. That includes `Native.init`, the
Flutter engine start, `RustLib.init`, the read-only `surfaces.db` read and the first frame. Each
run takes the first `home_ms=` its process logs, which is the only one.

These are measurements, not tests. Home's target is spec §4's **1 s to Home**, and it is
checked on the owner's Pixel. (The 300 ms figure elsewhere is plan 1b's guideline for the core
and agent boot, not Home's target.) Emulator numbers are indicative only.

**Every counted cold start ran with the agent paused** (a user Stop: see "Agent state"
below), so these numbers time Home without an agent booting beside it.

## Results

| Device | Build | Home | Runs | `home_ms` per run | Median | Max |
|---|---|---|---|---|---|---|
| run.cloud emulator, Android 16 / API 36, `sdk_gphone64_x86_64` (session 1) | release (`app.pidroid.dev`, x86_64) | empty | 5 cold starts | 311, 311, 263, 314, 284 | **311 ms** | 314 ms |
| run.cloud emulator, API 36 x86_64 (session 2, a new emulator) | release | empty | 5 cold starts | 469, 540, 511, 554, 503 | **511 ms** | 554 ms |
| Pixel (owner's device) | release | empty | — | — | pending owner run | — |
| Pixel (owner's device) | release | three surfaces | — | — | pending owner run | — |

- **Method.** Push the release APK with `runcloud asset push` and create an emulator with it
  installed. Grant `POST_NOTIFICATIONS` so its dialog does not cover the first frame. Follow
  the log, then run `runcloud android launch-app --terminate-running <emu> app.pidroid.dev` five
  times, 12 s apart. Each launch started a new process (`ActivityManager: Start proc …`), so all
  five are cold starts. The emulator was deleted after each session.
- **Excluded.** `runcloud android create --install-asset` itself started the app once, before
  the five launches. That was the first run after install, which creates the Keystore key and
  the data key. It logged `home_ms=478` (session 1) and `home_ms=533` (session 2). It is not
  counted in the table.
- **Agent state.** `--terminate-running` is a force stop, which is a user Stop (README:
  User Stop). So the core started `paused` in each counted run (`core init: 8–13 ms`). Home
  does not wait for the agent: it reads `surfaces.db` read-only. No provider key was set.
- **The two sessions differ by about 200 ms.** They ran on different run.cloud hosts. In
  session 2 the system's own `Displayed … MainActivity` figures were 1.2–1.5 s, against
  0.38–0.47 s in session 1, so the host was slower across the board.
- **Release Home is empty.** Nothing in 1c pins a surface outside the debug integration test
  (1c-R1, C16). The pinned-surface case (`home_shows_pinned_surface`, which shows the pinned
  fixture within 2 s) was measured on the debug build only. For the device build with three
  surfaces, see the owner's checklist item 14 in `ui/android/README.md`.

## Against the target

With the agent paused, both emulator sessions are under Home's 1 s target: the medians are 311 ms and 511 ms, and the worst run is
554 ms. The Pixel numbers decide, and they are pending (checklist item 14: empty, then with
three surfaces restored from a debug-made backup).

## Sizes (x86_64 only, built for this measurement)

| Artifact | Bytes |
|---|---|
| `app-release.apk` (device build, with Flutter) | 57,560,429 |
| of which `lib/x86_64/libpidroid_core.so` | 22,911,632 |
| of which `lib/x86_64/libflutter.so` (engine) | 12,467,088 |
| of which `lib/x86_64/libapp.so` (Dart AOT) | 8,455,128 |
| of which `classes.dex` + `classes2.dex` | 12,868,620 |
| 1b `app-release.apk` without Flutter, for comparison (`2026-11-26-phase1b-boot.md`) | 23,013,681 |

The release APK holds no `integration_test` plugin: release builds leave dev-dependency plugins
out, and `scripts/test.sh` writes the release `GeneratedPluginRegistrant` with
`flutter build apk --release --config-only`.
