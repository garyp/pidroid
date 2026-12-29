# Plan: the idle trusted process and the trial build (pid-ln4k, first part)

Design: `docs/superpowers/specs/2026-12-28-trusted-side-design.md` sections 4 to 6 (step 0b); approved design note
"pid-ln4k: the idle trusted process" with the architect's and product manager's rulings. Measurements to beat:
`docs/superpowers/spikes/2026-12-28-trusted-process-cost.md`.

The process answers pings only and decides nothing. Nothing waits on it. No stored format changes: the record is one
new file, `process-record.json`, beside the data directory.

1. `pidroid-runtime`: the trusted bundle (`runtime-js/trusted/`, plus generated filler to 1 MB of source,
   `PIDROID_TRUSTED_FILLER_BYTES`) compiled to stripped bytecode by `build.rs` and embedded in the library; frames
   (`trusted_wire`), the child (`trusted_child`), the JNI entry and the desktop `trusted` mode. Test: the binary
   answers a ping with its payload and reports memory.
2. `pidroid-core`: `trusted_supervisor` (spawn, ping, respawn with backoff, the record). Tests first: record rules
   (which exits are unexpected, dedupe, bounds) and the supervisor over a fake and the real child.
3. Android: `:trusted` service and client of its own, `ProcessFacts` (exit reasons, app state, memory), the
   `HostBridge` calls, the JNI spawner; the core starts it once the first boot returns.
4. Diagnostics rows and the bug report's record file.
5. On main the process starts only in debug and dev builds, until step 2 of the design gives it work: the
   `trusted-process` feature of `pidroid-core` with `trusted-filler` of `pidroid-runtime`, chosen per build type in
   `ui/android/app/build.gradle.kts`. A release build still compiles the bundle into its runtime library
   (`scripts/release-check.sh` checks), shows no record in Diagnostics or the bug report, and leaves a
   `process-record.json` from the trial build where it is.
6. Focused tests, `scripts/pr-checks.sh`, the emulator check and the update check.
