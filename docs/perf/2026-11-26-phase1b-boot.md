# Phase 1b boot measurements (2026-11-26)

What is timed: `Agent::start` for a fresh agent (fresh data dir holding `test-key` under a plain
key, the in-app mock as origin), until the agent runtime is ready. Each agent is closed before
the next boot. Two modes: the embedded QuickJS **bytecode** (what both builds ship) and the JS
**source** (the `debug_boot_from_source` control, test-hooks only). These are measurements,
not tests.

## Results

| Mode | Host | Runs | Median | Max |
|---|---|---|---|---|
| bytecode | Linux, Rust `--release` (4 vCPU Xeon @ 2.30 GHz) | 3 × 5 boots | 454.7 / 470.8 / 440.5 ms | 567.7 / 499.0 / 447.6 ms |
| source | Linux, Rust `--release` | 3 × 5 boots | 587.0 / 576.2 / 564.5 ms | 618.1 / 594.5 / 594.3 ms |
| bytecode | run.cloud emulator, Android 16 / API 36, `sdk_gphone64_x86_64` | 2 × 5 boots | **384.6 / 374.5 ms** | 387.0 / 378.9 ms |
| source | run.cloud emulator, API 36 x86_64 | 2 × 5 boots | 526.8 / 522.9 ms | 604.3 / 606.5 ms |
| source (spike 0.1, for comparison) | run.cloud emulator, API 36 x86_64 | 1 × 5 cold boots | 521 ms | 728 ms |
| bytecode, plan 1d runtime (2026-11-28) | run.cloud emulator, API 36 x86_64 | 2 × 5 boots | **722.0 / 726.1 ms** | 742.4 / 740.9 ms |
| source, plan 1d runtime (2026-11-28) | run.cloud emulator, API 36 x86_64 | 2 × 5 boots | 886.5 / 877.5 ms | 985.7 / 949.9 ms |
| bytecode, resources pre-installed (2026-11-28) | run.cloud emulator, API 36 x86_64 | 2 × 5 boots | **369.5 / 365.9 ms** | 374.1 / 369.2 ms |
| bytecode / source | Pixel (owner's device) | — | pending owner run | — |

- **Linux:** `cd core && cargo test --release -p pidroid-core --features test-hooks --test
  agent_lifecycle boot_times_source_vs_bytecode -- --ignored --nocapture`, run three times.
- **Emulator:** `scripts/emulator-selftest.sh perf`, run twice (a fresh emulator each time,
  deleted after). The build is the debug APK (`app.pidroid.debug`), whose
  `libpidroid_core.so` is a `--release` build with `test-hooks`. Suite `perf`, ops `bootTimes
  {n: 5, source}`:

  ```
  run 1  boot_source:   ms=[604.3, 522.4, 533.2, 525.4, 526.8] median=526.8 max=604.3
         boot_bytecode: ms=[384.6, 384.6, 387.0, 380.0, 384.2] median=384.6 max=387.0
  run 2  boot_source:   ms=[606.5, 565.1, 522.9, 518.4, 522.6] median=522.9 max=606.5
         boot_bytecode: ms=[371.5, 376.8, 378.9, 372.6, 374.5] median=374.5 max=378.9
  ```

  Source ran first in each run; its first boot (about 605 ms) includes the warm-up of a just
  started process. On the emulator source runs before bytecode in one warm process (the
  app's), while on Linux bytecode runs first in a fresh test process on other hardware: the
  Linux and emulator setups differ, so compare modes within a host, not hosts.
- The source figures match the spike's (521 ms median), so the setups are comparable.
  Bytecode saves about 145 ms (about 28 %) on the emulator and about 120 ms on Linux.

- **Plan 1d (2026-11-28, Task 18):** the same suite on the 1d runtime (`dist/agent.mjs`
  3,719,985 bytes, the built-ins installed), two fresh emulators:

  ```
  run 1  boot_source:   ms=[985.7, 901.5, 886.5, 853.8, 879.4] median=886.5 max=985.7
         boot_bytecode: ms=[722.0, 726.0, 709.8, 742.4, 716.7] median=722.0 max=742.4
  run 2  boot_source:   ms=[949.9, 882.8, 877.5, 862.8, 860.5] median=877.5 max=949.9
         boot_bytecode: ms=[740.9, 733.3, 711.0, 726.1, 705.1] median=726.1 max=740.9
  ```

  Bytecode boot is about 1.9 times the 1b figure (375–385 ms), now about 2.4 times the 300 ms
  guideline. Not investigated here (Task 18 only records it).

- **Boot split (2026-11-28, final fix wave):** `Agent::start` now records its phases (test
  hooks; `agent.rs` `boot_phase`), and suite `perf` adds `boot_bytecode_preinstalled`: the same
  fresh dir per boot, but with `/resources` unpacked before the clock starts. **Caveat:** every
  `boot_source`/`boot_bytecode` figure above (1b and Task 18 alike) uses a fresh data dir, so
  the 1d ones include the first-start `/resources` unpack (1,456 files, about 7.6 MB, one fsync
  per file, `resources.rs`), which an ordinary restart skips (its digest matches). Two fresh
  emulators (medians of 5 boots, ms; phases in order):

  | Run | Mode | Total | data_dir | resources | stores | runtime_spawn | load | js_boot | after_boot |
  |---|---|---|---|---|---|---|---|---|---|
  | 1 | source | 850.8 | 0.0 | 319.5 | 1.7 | 2.6 | 517.1 | 9.4 | 0.1 |
  | 1 | bytecode | 683.7 | 0.0 | 314.5 | 1.5 | 2.6 | 356.0 | 9.2 | 0.1 |
  | 1 | bytecode, resources pre-installed | **369.5** | 0.0 | 0.0 | 1.3 | 2.6 | 356.1 | 9.4 | 0.1 |
  | 2 | source | 840.9 | 0.0 | 318.3 | 1.5 | 2.8 | 507.7 | 9.7 | 0.1 |
  | 2 | bytecode | 682.2 | 0.0 | 313.3 | 1.4 | 2.6 | 355.3 | 9.6 | 0.1 |
  | 2 | bytecode, resources pre-installed | **365.9** | 0.0 | 0.1 | 1.3 | 2.6 | 353.1 | 8.8 | 0.1 |

  (A third run, with an earlier probe build, gave 923.3 / 736.0 / 390.6 ms, the same split.)
  `load` is `load_bytecode` (or `load_module` from source): reading the 3.7 MB bundle and
  evaluating the module's top level; `js_boot` is the JS `boot` call (harness, storage,
  conversation selection); `stores` opens the policy, secrets and surfaces databases.

  Reading: the "regression" from about 380 ms (1b) to about 724 ms (Task 18) is almost all the
  first-start unpack (about 315 ms). An ordinary restart boots in about 366–370 ms, the 1b
  figure, of which module load and evaluation is about 355 ms (96 %). Follow-ups (not done in
  this wave): measure the evaluation of the bundle's top level (the built-ins' module-level
  work, the catalog, `@a2ui/agent`), defer what can wait until first use; and measure how much of the first-start unpack is
  the per-file fsync (`export::sync_tree`); Task 4's `resourcesUnpack` probe recorded 71 ms
  (1d-R6), a quarter of the 315 ms seen here, which was not investigated. Desktop (Linux, `--release`,
  `agent_lifecycle boot_times_source_vs_bytecode`, one run, a loaded dev host): bytecode
  976 ms median, of which resources 353–504 ms and load 452–583 ms; js_boot 17–31 ms.

## Against the guideline (OD-18)

The spec's guideline is "Rust core plus agent runtime ready within 300 ms". **Bytecode still
misses it on the emulator: median 375–385 ms, about 25 % over.** Source misses it by about 75 %.
Linux release is slower than the emulator here (440–470 ms bytecode), so it says nothing for
the guideline. The emulator is not representative hardware; the Pixel numbers decide. **For the
project owner to decide (OD-18).**

The app's own process start is not on this path: `Native.init` returns after one Keystore call
and the agent boots in the background (`App::boot_ms` records it; the status JSON shows it as
`bootMs`).

## Kill recovery (from the `all` run of this task, emulator)

`kill_resume_via_alarm`: the heartbeat alarm was due 57.0 s after the kill; the process started
57.1 s after the kill (start reason `ALARM`); restart to answered 10.6 s, including the mock's
deliberate 10 s stall; kill to answered 67.7 s, inside the 90 s target. (Task 8's run: 57.7 s
with no stall.)

## Sizes (x86_64 builds, from `scripts/test.sh`)

| Artifact | Bytes |
|---|---|
| `app-release.apk` (device build, x86_64 only) | 23,013,681 |
| `libpidroid_core.so`, release (no features) | 20,649,888 |
| `app-debug.apk` (x86_64 only) | 73,130,749 |
| `libpidroid_core.so`, debug APK (`test-hooks`) | 35,507,288 |
| `runtime-js/dist/agent.mjs` (source bundle) | 3,593,238 |
| `agent.qbc` (embedded bytecode, `strip_source`) | 2,241,871 |

## Pixel

Pending owner run: checklist item 10 in `ui/android/README.md` (debug build,
`pidroid-debug://selftest/perf`). Add a row per mode above.
