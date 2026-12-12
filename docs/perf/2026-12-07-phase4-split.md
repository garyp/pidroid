# Phase 4 runtime split: M5 lifecycle probe (2026-12-07) and the split's cost (Task 11, 2026-12-08)

## Decision (Task 11): go, provisional until the Pixel run (README item 38)

**Go (provisional until the Pixel run, README item 38).** On two fresh run.cloud emulators the
isolated runtime adds, against the in-process one, M2 (streaming delay per chunk) at most +0.6 ms
at the median and +2.2 ms at p95, and M7 (first token) at most +3.1 ms. Both gates (≤ 16 ms, ≤
50 ms) hold in both runs with a wide margin, and M5 passes (Task 1's probe, ruled, plus
`splitlifecycle`). M1 (added work per turn T) is +11.7 and +12.3 ms, below the 50 ms that would
send the work to batching, so no batching lever is applied. Decisions 8–10 make this an emulator
go; the Pixel run (item 38) can reverse it. Task 12 takes its go branch.

## Task 11: what the split costs

Method (the design's "Measurement method"; suite `perf`, test `turn_times`): one debug APK, the
agent runtime in process (A, `QuickJsFactory`) or in a `RuntimeService` child (B, `RemoteFactory`
over `AndroidRuntimeSpawner`, instance `runtime_<n>`), chosen per block by the debug op
`selectRuntime`. Blocks A B A B; each block boots 5 fresh agents (`bootTimes`, preinstalled, M3),
then a fresh scratch agent runs 10 turns T and 10 long-reply turns (`turnTimes`) against the
in-app mock (`pidroid-perf:`): turn T is 200 text chunks, three tool calls (a `/workspace` write,
`render_ui`, `tool_search`) and 100 more chunks; the long reply is 2,000 chunks; chunks are 5 ms
apart. Each mode's number is the mean of its two blocks; "added" is B minus A.

- **M1** is the median per turn of wall time minus the mock's serve time.
- **M2** is each chunk's delay from the mock's write (the chunk's arrival; with no network, the
  egress side of the device) to the first UI feed push (`Agent::ui_window`) that shows it,
  pooled over every chunk of the block's turns (about 3,000 for T and 20,000 for long). The mock's
  write is the zero rather than egress's `fetch_read`, because the runtime pulls chunks: a chunk
  waits in the socket until the runtime asks, so a zero at the read would hide the crossing.
- **M7** is the median time from the submit to the first push showing chunk 0.
- **M4** is the child's own PSS (`IRuntime.memory()`, a self-report, hostile, for this record only)
  and the main process's `Debug.getMemoryInfo` total PSS, both read after the turns T.
- **M6** counts host calls by name across the factory (every runtime's host table wrapped); each
  host call is one `HostCall` and one `HostReply` frame in B.

Device: run.cloud emulator, Android 16 / API 36, `sdk_gphone64_x86_64`, debug APK (x86_64, release
`libpidroid_core.so` with test hooks).

| Metric | Run 1 (emulator `95ab57e0`) A / B / added | Run 2 (emulator `5740a4b4`) A / B / added | Gate |
|---|---|---|---|
| M1 turn T overhead (ms) | 64.8 / 76.5 / **+11.7** | 61.7 / 74.0 / **+12.3** | > 50 sends to batching |
| M1 long-reply overhead (ms) | 25.6 / 28.3 / +2.7 | 23.9 / 26.1 / +2.2 | |
| M1 per crossing (565 host calls per turn T) | +0.021 ms | +0.022 ms | |
| M2 turn T delay p50 (ms) | 106.7 / 106.4 / **−0.3** | 108.4 / 106.6 / **−1.9** | ≤ 16 |
| M2 turn T delay p95 (ms) | 165.1 / 167.4 / **+2.2** | 167.0 / 167.5 / **+0.6** | ≤ 16 |
| M2 long delay p50 (ms) | 66.1 / 66.7 / +0.6 | 66.4 / 66.7 / +0.3 | ≤ 16 |
| M2 long delay p95 (ms) | 129.1 / 130.2 / +1.1 | 131.9 / 131.8 / −0.1 | ≤ 16 |
| M7 turn T first token (ms) | 196.4 / 199.5 / **+3.1** | 196.5 / 198.1 / **+1.6** | ≤ 50 |
| M7 long first token (ms) | 197.7 / 199.8 / +2.1 | 200.9 / 199.8 / −1.0 | ≤ 50 |
| M3 boot, preinstalled (ms) | 396.5 / 558.8 / +162.2 | 393.0 / 528.4 / +135.4 | recorded (guideline +150) |
| M4 child PSS (KiB) | 83,099 | 78,518 | recorded |
| M4 main PSS (KiB) | 293,843 / 240,742 / −53,101 | 377,271 / 339,048 / −38,223 | recorded |
| M4 net (child + main change) | +29,998 KiB (29 MiB) | +40,295 KiB (39 MiB) | guideline 60 MB |
| M6 turn T shares | `sql_*` 39.1 %, `fetch_read` 54.3 % | the same | |
| M6 long-reply shares | `sql_*` 8.0 %, `fetch_read` 86.6 % | the same | |
| M5 | `splitlifecycle` 2/2 (below) | | pass |

Every chunk reached the feed (`unseen=0` in every block) and every turn answered.

**Reading M2 and M7.** Both modes show about 100–170 ms from a chunk to the screen. That is
upstream's own pacing, not the split: Durable commits the streaming partial every
`partialIntervalMs` = 100 ms (pi-durable 1.8.0 `dist/harness/agent.js` L18–19, `DEFAULT_PROGRESS_POLICY`;
the design's "1 s" is older upstream), and the feed pushes at most once per `UI_PUSH_MS` = 100 ms
(`runtime-js/src/ui-feed.ts`). The split's share is the difference, which is within ±2 ms; with
those 100 ms steps, a difference below about 2 ms is noise.

**Reading M3.** The child adds about 135–160 ms to a cold agent start (bind the isolated
`RuntimeService`, start its process, load `libpidroid_runtime.so`, then the same bytecode load).
It is recorded, not gated (Decision 8); with the preinstalled boot at about 530–560 ms, Home stays
well under the spec's 1 s.

**M6 and batching.** `fetch_read` is the largest share, but M1 is far below the batching band, so
no lever applies. Host calls per turn T: `fetch_read` 307, `sql_run` 109, `sql_all` 38, `sql_get`
24, `sql_begin`/`sql_commit` 24 each, `ui_conversation` 19 (the full breakdown is in the
`block … callsPerTurn` lines).

### M5 (Task 11 part): `splitlifecycle`

Emulator `0f10ff8e` (2026-12-07), suite `splitlifecycle`, 2/2:

- `runtime_child_kill_mid_turn`: restarts 0 → 1, child 7069 killed during a stalled turn while
  its engine ran a 1.5 s JS loop, gone (binder dead) and replaced by 7095; the Harness reopened
  540 ms after the kill.
- `runtime_child_kill_idle`: restarts 0 → 0, child 7118 gone, fresh child 7142; reopened 513 ms
  after the kill (found at the next call).

### Desktop cross-check (`runtime_remote.rs` `turn_times_cross_check`, `#[ignore]`d)

Linux x86_64 cloud container, the unoptimized `dev` test build (`cargo nextest … --run-ignored only
turn_times_cross_check`), the same workload, A B A B, 10 turns of each kind per block, means of the two blocks:

| Metric | A (in process) | B (child) | added |
|---|---|---|---|
| M1 turn T overhead (ms) | 139.5 | 234.1 | +94.6 |
| M1 long overhead (ms) | 65.9 | 84.2 | +18.3 |
| M2 turn T delay p50 / p95 (ms) | 102.6 / 158.5 | 87.6 / 142.6 | −15.0 / −15.9 |
| M2 long delay p50 / p95 (ms) | 59.6 / 105.4 | 56.9 / 104.6 | −2.7 / −0.8 |
| M7 turn T / long first token (ms) | 198.9 / 201.4 | 198.2 / 201.2 | −0.7 / −0.2 |

A cross-check only, not a gate: the gates hold here too (M2 and M7 do not grow). M1 is larger than on
the emulator because the desktop test build is unoptimized (debug serde and frame code on both
sides of each of the 565 crossings), while the APK's libraries are release builds. Chunks reach
the feed slightly sooner from the child, likely because the in-process engine shares the core's process with the
host calls it makes, and in the child the JS runs on its own CPU.

### Pixel (owner, README item 38)

| Device | Android version (API) | M1 T added | M2 T p50 / p95 added | M7 T added | M3 added | `splitlifecycle` |
|---|---|---|---|---|---|---|
| Pixel (owner's device) | pending | pending | pending | pending | pending | pending |

# Task 1: M5 lifecycle probe (measured 2026-12-07)

## Verdict

**M5 FAILED on the emulator under the brief's strict criterion. The failure is by one adj point, and AOSP
does it on purpose.** In both runs the isolated child stayed alive for all 11 minutes, under both flags.
At every sample its `oom_score_adj` was the main process's **plus one** (201 against 200). Adding
`BIND_IMPORTANT` did not change that. Decision 9 applies: the owner and the Pixel (README item 38) decide.

**Ruling (controller, Task 1 fix round 1): M5 passes on the emulator, provisionally.** The plan's
Step 4 defines failure as "neither keeps the child alive", and the child lived. "Child adj ≤ main
adj" cannot be met on API 36 by AOSP design, so the criterion becomes **"child alive, and child adj ≤
max(main + 1, 100)"**, which `splitprobe` now judges (fix round 1b). The 100 is AOSP's
`VISIBLE_APP_ADJ`: a plain-bound child of a client below `PERCEPTIBLE_APP_ADJ` is held at
`max(clientAdj, VISIBLE_APP_ADJ)`. So right after Home, while the main is still at 50, a child at
100 is in the visible band, which is not a demotion. The test still logs the strict comparison. Pixel item 38 (memory pressure,
Doze) remains the real check. Cost if wrong: under pressure, lmkd may kill `:runtime` just before the
main process, and a turn fails.

## What is measured

Self-test `runtime_child_importance`, suite `splitprobe` (not in `all`), run with
`scripts/emulator-selftest.sh splitprobe`:

1. A stalled mock turn (`mockArmStall` with `ms` = 12 min) keeps `AgentService` in the foreground.
   No run needed a re-arm: each held one turn (`turns 1`).
2. Three `RuntimeService` instances (`android:isolatedProcess="true"`, `:runtime`) are bound with
   `bindIsolatedService`:
   - `child`: `RuntimeClient.BIND_FLAGS` = `BIND_AUTO_CREATE` (1). This is the one judged.
   - `important`: `BIND_AUTO_CREATE or BIND_IMPORTANT` (65). This is the brief's fallback.
   - `control`: `BIND_AUTO_CREATE or BIND_NOT_PERCEPTIBLE` (257), as codemode's binding.
3. Each process reads its own `/proc/self/oom_score_adj` (the children through `IRuntime.probe()`).
   The test logs one reading in the foreground, then `DRIVE home`, then one sample a minute for 11
   minutes. One `DRIVE memwarn` (`runcloud android simulate-memory-warning`) follows the minute-5 sample.
4. **Pass:** `child` is alive at every sample (same pid, no `DeadObjectException`), and its adj is at most
   the main process's at every sample after Home.

## Results

Device: run.cloud emulator, Android 16 / API 36, `sdk_gphone64_x86_64`, debug APK (x86_64).

### Run A (fresh emulator `3c5dc729`)

| | fg | m1 | m2 | m3 | m4 | m5 | m6 | m7 | m8 | m9 | m10 | m11 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| main | 0 | 50 | 200 | 200 | 200 | 200 | 200 | 200 | 200 | 200 | 200 | 200 |
| child (`BIND_AUTO_CREATE`) | 100 | 100 | 201 | 201 | 201 | 201 | 201 | 201 | 201 | 201 | 201 | 201 |
| important (`+BIND_IMPORTANT`) | 1 | 51 | 201 | 201 | 201 | 201 | 201 | 201 | 201 | 201 | 201 | 201 |
| control (`+BIND_NOT_PERCEPTIBLE`) | 250 | 250 | 250 | 250 | 250 | 250 | 250 | 250 | 250 | 250 | 250 | 250 |

At m1 the main process was still at 50 (`PERCEPTIBLE_RECENT_FOREGROUND_APP_ADJ`, just after Home).
The plain child was held at 100 (`VISIBLE_APP_ADJ`) and the `BIND_IMPORTANT` child at 51.

### Run B (fresh emulator `bf924b57`)

| | fg | m1 | m2 | m3 | m4 | m5 | m6 | m7 | m8 | m9 | m10 | m11 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| main | 0 | 200 | 200 | 200 | 200 | 200 | 200 | 200 | 200 | 200 | 200 | 200 |
| child (`BIND_AUTO_CREATE`) | 100 | 201 | 201 | 201 | 201 | 201 | 201 | 201 | 201 | 201 | 201 | 201 |
| important (`+BIND_IMPORTANT`) | 1 | 201 | 201 | 201 | 201 | 201 | 201 | 201 | 201 | 201 | 201 | 201 |
| control (`+BIND_NOT_PERCEPTIBLE`) | 250 | 250 | 250 | 250 | 250 | 250 | 250 | 250 | 250 | 250 | 250 | 250 |

### Summary

| | Run A | Run B |
|---|---|---|
| Minutes alive: child / important / control | 11 / 11 / 11 | 11 / 11 / 11 |
| Child adj above main's | 11 of 11 samples (+50 at m1, +1 after) | 11 of 11 samples (+1) |
| Flag that passes the strict criterion | none | none |
| `AgentService` running at every sample | yes (importance 125, `IMPORTANCE_FOREGROUND_SERVICE`) | yes |
| Effect of the memory warning | none seen (no adj change, no kill) | none seen |

An earlier run (emulator `6521b0b5`) used the first version of the test, which stopped at the first
bad sample. It read `child=201 main=200` at m1, the same result.

### Run C, under the ruled criterion (fresh emulator `d077499f`, fix round 1)

| | fg | m1 | m2 | m3 | m4 | m5 | m6 | m7 | m8 | m9 | m10 | m11 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| main | 0 | 50 | 200 | 200 | 200 | 200 | 200 | 200 | 200 | 200 | 200 | 200 |
| child (`BIND_AUTO_CREATE`) | 100 | 100 | 201 | 201 | 201 | 201 | 201 | 201 | 201 | 201 | 201 | 201 |
| important (`+BIND_IMPORTANT`) | 1 | 51 | 201 | 201 | 201 | 201 | 201 | 201 | 201 | 201 | 201 | 201 |
| control (`+BIND_NOT_PERCEPTIBLE`) | 250 | 250 | 250 | 250 | 250 | 250 | 250 | 250 | 250 | 250 | 250 | 250 |

**FAIL under "alive, adj ≤ main + 1" (fix round 1's rule), at m1 only** (`m1 100>50+1`). It
passes under fix round 1b's `max(main + 1, 100)`, which Run D checks. All three instances stayed
alive for 11 minutes, and the stalled turn was released at the end. At m1 the main process was
still at 50 (`PERCEPTIBLE_RECENT_FOREGROUND_APP_ADJ`, just after Home). For a client below
`PERCEPTIBLE_APP_ADJ`, AOSP holds a plain-bound child at `max(clientAdj, VISIBLE_APP_ADJ)` = 100
(the `else` branch below), so it cannot be within one point of the main. Run A shows the same m1;
Run B's m1 was already 200. Under that rule the result depended on timing, hence fix round 1b's rule.

### Run D, under the final rule (fresh emulator `32b0de26`, fix round 1b)

The same series as Run C:

| Instance | Series |
|---|---|
| main | `50,200,…,200` |
| child | `100,201,…,201` |
| important | `51,201,…,201` |
| control | `250 ×11` |

All three instances were alive for 11 minutes, with one turn. **PASS** under "child alive, and
child adj ≤ max(main + 1, 100)": `PASS runtime_child_importance (666622 ms)`,
`SELFTEST DONE passed=1 failed=0 expected=1`. The strict line still reads `not met at 11 of 11
samples`.

## Why: AOSP gives a bound isolated process its client's adj plus one

AOSP `services/core/java/com/android/server/am/OomAdjuster.java` sets a bound service's adj in
`computeServiceHostOomAdjLSP`. The file was read from the `aosp-mirror/platform_frameworks_base`
`main` branch on 2026-12-07. It matches every value measured here:

- `clientAdj >= PERCEPTIBLE_APP_ADJ` gives `newAdj = clientAdj` (200 for a foreground-service
  client). Then the isolated-process rule applies:
  `if (newAdj == clientAdj && app.isolated) { // Make bound isolated processes have slightly worse score than their client
  newAdj = clientAdj + 1; }`. That gives 201.
- `BIND_IMPORTANT` or `BIND_ABOVE_CLIENT` gives `newAdj = clientAdj` when
  `clientAdj >= PERSISTENT_SERVICE_ADJ` (-700, always true for an app). The same `+1` then gives 201,
  so `BIND_IMPORTANT` cannot help while the app is in the background. It changes the result only
  while the client is visible or in the foreground (1 against 100, and 51 against 100, in the runs
  above).
- `BIND_NOT_PERCEPTIBLE` with `clientAdj <= PERCEPTIBLE_APP_ADJ` gives `PERCEPTIBLE_LOW_APP_ADJ`
  (250). That is the control's value.
- With `clientAdj < PERCEPTIBLE_APP_ADJ` and no other flag, the result is
  `max(clientAdj, VISIBLE_APP_ADJ)`. That is the child's 100 while the app was in the foreground
  (adj 0) and at Run A's m1 (adj 50).

The `Context` reference agrees. `BIND_NOT_FOREGROUND` says a bound service "will still be raised
to at least the same memory priority as the client". `BIND_IMPORTANT` "should be brought to the
foreground process level when the client is" and otherwise does not help. Source:
developer.android.com/reference/android/content/Context.

So no bind flag can meet "child adj ≤ main adj" for an isolated child of a background
foreground-service app on API 36. The criterion is one point stricter than the platform allows.

**The +1 is Android 16 behaviour.** The rule is found by the reviewer and checked again here on
2026-12-07 in the same mirror. The block (`newAdj = clientAdj + 1` under "Make bound isolated
processes have slightly worse score than their client") is in `OomAdjuster.java` on
`android16-release` (line 2980) and `main` (line 2955). It is absent from `android15-release` and
`android14-release`. `OomAdjusterModernImpl.java` has no such rule on `android15-release` or
`android16-release`. So a Pixel on Android 15 or earlier would likely show the child **equal** to
the main process (200 against 200), and one on Android 16 the +1 measured here. Item 38 records
the Pixel's Android version for this reason.

## What the one point means (for the owner's ruling, not decided here)

- The child is not demoted to a lower band. It stays in the perceptible band (201 < 225/250),
  50 points above the control's 250, which lmkd reclaims earlier. It lived through all 11 minutes
  and the memory warning in both runs.
- When lmkd kills by adj (highest first), the child (201) dies just before the main process
  (200) at a pressure level that would reach the main process anyway. The core then sees the child
  die (closed pipes), and its own process is next in line. This reading comes from lmkd's
  general design. lmkd's source was not checked in this task, because the mirror could not be
  reached from this session.
- The emulator shows no real memory pressure: the memory warning changed nothing. Item 38 in
  `ui/android/README.md` (Pixel, `deviceidle force-idle` for 10 minutes) is the real-device check.

## Pixel (owner)

| Device | Android version (API) | Child alive 11 min | adj series | Control | Notes |
|---|---|---|---|---|---|
| Pixel (owner's device) | pending | pending | pending | pending | README item 38 |
