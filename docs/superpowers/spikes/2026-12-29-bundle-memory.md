# Bundling memory on a device (2026-12-29)

Measurements for the limits amendment to `docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md`
(step (a): measure before the converter's caps change). No limit changed.

## How

- Debug build on a run.cloud Android 16 emulator, x86_64, model `pixel`: **2.4 GiB of RAM** (`MemTotal` 2531832 kB)
  with about 1 GiB of zram swap. This is below an ordinary phone. No phone was measured.
- The probe (`core/pidroid-core/src/convert_probe.rs`, debug op `packageBundleProbe`) writes the base tree (16.8 MB
  of tar) plus generated modules to a tar file, each imported by the agent's entry, and bundles it in the isolated
  converter with the converter's input and output caps lifted (`UNCAPPED`). The generated code is dense: one-line
  functions of about 60 bytes, 100 KiB to a file. "N MiB" below is the size of the generated code.
- **Whole** is how a bundle goes today: the app holds the input and output (`Converter::run`; the service's 64 MiB
  input cap still applies). **Stream** is `Converter::open`: from a file to a file.
- Run it again with `scripts/emulator-selftest.sh packagesperf`, `packagesperf_bg` (press Home when the log says
  "waiting for Home") or `probe_<stream|whole>_<MiB>`.

## Results

| Set | Tar (MB) | Output (MB) | Time | Converter peak RSS (MiB) | Result |
|---|---|---|---|---|---|
| base tree alone | 16.8 | 10.2 | 0.6 s | 420 | built |
| 1 MiB in one `.js` file | 17.9 | 11.6 | 0.8 s | | built |
| 8 MiB | 25.3 | 21.1 | 1.2 s | 806 | built |
| 16 MiB | 33.8 | 32.2 | 1.7 s | 1193 | built |
| 20 MiB | 37.9 | 37.8 | 2.0 s | 1342 | built |
| 24 MiB | 42.2 | 43.3 | 2.4 s | 1475 | built |
| 28 MiB | 46.4 | 48.9 | 2.7 to 3.0 s | 1418 (and swap) | built |
| 32 MiB | 50.6 | | | about 1500 | converter killed |
| 64, 128, 256, 494 MiB; 64 MiB in 5000 files | 85 to 540 | | | | converter killed |

Whole and stream give the same output; whole built 16 MiB and was killed at 32 MiB.

- **The largest set that bundled: 28 MiB of generated code** (46.4 MB of tar) on this emulator. Its output
  (48.9 MB) is over `BUNDLE_MAX_OUTPUT_BYTES`.
- **The caps and this device.** The 64 MiB input cap is never reached: a 50.6 MB tar, within the cap, already gets
  the converter killed. The 32 MiB output cap is reached first, between 16 and 20 MiB of this code.
- **Converter memory per input byte:** about 48 bytes of resident memory per byte of generated code, over about
  110 MiB for the idle service. The base tree alone, which is real code with comments, is about 20 per byte.
- **App memory per byte.** Stream: no measurable growth at any size. Whole: peak resident memory rose by 44, 49 and
  65 MiB while 27, 46 and 66 MB of input plus output passed through, so about 1 to 1.7 bytes per byte. That is a
  lower bound: it is sampled every 20 ms and freed memory is used again. The app's resident memory before a
  measurement was about 520 MiB in a fresh process (debug build).
- **Output files:** 37 at every size. The added modules go into the chunks there already are, so
  `MAX_COMPILE_MODULES` (256) is unaffected.
- **Time** is about 3 s at the largest size that built, on an emulator on a server. It says little about a slow
  phone.

## What gets killed

- **What a killed converter looks like.** Whole: `ConvertError::Crashed("Remote side is dead")`. Stream on Android:
  the output ends with no status byte, and no reason. (A desktop child's stream ends in a `ConvertError`.) A
  refusal inside a streamed Android converter, such as an input over its cap, looks the same as a kill, so a caller
  checks sizes itself.
- **App in front** (every size): the app process lived, the runtime process kept its pid and a model turn after
  each measurement was answered. Android's low-memory
  killer took converters only, among our processes, **after killing dozens of other apps' cached processes**.
- **App in the background, a turn running** (foreground service, importance 125), up to 494 MiB: the same. Only
  converters died (`oom_score_adj` 250).
- **App in the background with no foreground service** (importance 400, one run): the app process lived, but the
  killer took **the runtime process** as well as the converter, both at `oom_score_adj` 701, the runtime first. The
  core starts another. A build outside a turn would need the foreground service to avoid this.

## Can Android limit the converter's memory?

Yes. The isolated process can lower its own `RLIMIT_AS` or `RLIMIT_DATA`
(`ConvertNative.limitMemory`, set as the service is bound). Both were honoured:

| Limit, as room over what the process held at its start | Set | Result |
|---|---|---|
| `RLIMIT_AS` +3072 MiB | 8 MiB | built |
| `RLIMIT_AS` +768 MiB | 32 MiB | `malloc` fails, the converter aborts |
| `RLIMIT_DATA` +3072 MiB | 8 MiB | built |
| `RLIMIT_DATA` +768 MiB | 32 MiB | the converter aborts |

An abort under a limit came with no low-memory kills at all. `VmSize` is about 16 GB and `VmData` about 2.1 GB
before any work, so the limit has to be set relative to them. `VmData` grew by about 1.5 times the resident growth,
and the room a given set needs was not searched for.

## Under the limit each build sets

A build's converter limits its own data (`RLIMIT_DATA`) to what it holds at its start plus what the phone has free
(`availMem` less `threshold`). Same emulator, same day, with 610 to 640 MB free:

| What | Result |
|---|---|
| Base tree, limit of 256, 336 or 384 MiB | converter aborts |
| Base tree, limit of 448 or 512 MiB | built |
| Base tree, and a downloaded `yaml` 2.9.1 bundled from the store, limit of what was free | built |
| 64 MiB set, size stated | refused at once: "needs about 3590 MB of memory and 632 MB is free" |
| 64 MiB set, size not stated | converter aborts; app and runtime keep their pids, a turn is answered |

- The base tree needs between 384 and 448 MiB of the limit, so the estimate takes 28 bytes for each byte of
  PiDroid's own code. A phone with less than about 470 MB free does not build it, where without a limit the
  low-memory killer would have made room. This suggests the limit counts address space well above what the build
  touches. A build whose whole input is under a size cap, the base tree included, therefore runs without the limit.
- The limit does not keep the low-memory killer away. In two of three runs of the set that was not stated, it killed
  cached processes of other apps (`oom_score_adj` 905 and up) while the converter filled its limit; in the other it
  killed nothing. No PiDroid process was killed in any.
- To repeat the caps: `scripts/emulator-selftest.sh probe_stream_0_data<MiB>`.

## For the caps (pid-1l8y)

- No size took down the app, so the amendment's input stand-in is not needed to protect the app process, on the
  streamed path and in front or in a turn.
- A limit on the converter, sized from the memory free at the time, would fail a too-large set cleanly instead of
  after other apps have been killed for it.
- Both directions have to stream to drop the output cap. The core still builds the tree's tar in memory
  (`jsbuild/pipeline.rs`); the converter holds the tar and the tree read from it at once, and could read the tar as
  it arrives.
- Still to measure: a real phone, real package code, and the time on a slow one.

## Real packages (2026-12-30)

The same emulator model, the debug build, packages from registry.npmjs.org built by an install or a proposal; the
figures are Settings → Diagnostics' (the converter's resident growth over what it held at its start).

| Packages | Input | Resident growth | Per input byte |
|---|---|---|---|
| 0.6 MB | 1.0 MB | 29 MB | 29 (mostly the fixed cost) |
| 3.6 MB | 4.4 MB | 58 MB | 13 |
| 12.5 MB (`mathjs`, `rxjs`, `zod`) | 16.1 MB | 165 MB | 10 |
| 13.9 MB (those and `lodash`) | 18.3 MB | 180 MB | 10 |

The last one built under a limit of 559 MB, what was free; at 48 a package byte it would have been refused.

The limit counts data, about one and a half times the resident growth (above), so real packages need about 15 to 20
bytes of the limit for each byte of input, under the 24 to 28 the base tree needs. The estimate takes 28 for every byte
of a build's input (`bundle_memory_need`). At 48 for each package byte it refused 13 MB of packages that were expected
to need more than twice what a build of that size uses.
