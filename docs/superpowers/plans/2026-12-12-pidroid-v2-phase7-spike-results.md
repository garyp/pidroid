# Phase 7 Task 1 spike results: Rolldown on Android (2026-12-12)

Spike for the hard gate in `2026-12-12-pidroid-v2-phase7-editable-js.md` Task 1. The spike crate
(`core/spike-rolldown/`, throwaway, outside the workspace, not committed) bundles PiDroid's agent with
Rolldown 1.5.0 over an in-memory file system, then compiles every output module to QuickJS bytecode
with rquickjs 0.14.0 exactly as `core/runtime/build.rs::compile_module` does.

**Verdict: G1, G2, G3 and G4 all pass.** Three things need the controller's eye (section 9): Rolldown 1.5.0
needs rustc 1.98 (the repo toolchain is 1.97), the APK grows by about 8 MB compressed on arm64, and the repo's
metafile-based bundle tests need a Rolldown-shaped replacement.

## 1. Gate table

| Gate | Value | Limit | Result |
|---|---|---|---|
| G1 builds for `aarch64-linux-android` and `x86_64-linux-android` (NDK r30 flow), runs on the emulator | both ABIs built; ran on 4 run.cloud emulator sessions, in the app process and in an isolated process | builds and runs | **pass** |
| G2 runs inside the converter's limits (or raised limits named); works with files absent (R4) | peak RSS +228 MB over the process baseline (isolated process, uid 99001, no files); 0.8 to 0.9 s wall; the file tree lives only in memory | limits named in section 4 | **pass** (limits named) |
| G3 cached boot, same session and emulator class | Rolldown bundle median 899.7 ms (5 sessions); esbuild bundle median 914.1 ms (4 sessions) | at most 955 ms | **pass** |
| G3 preinstalled scenario | Rolldown 524.5 ms; esbuild 530.3 ms | at most 557 ms | **pass** |
| G4 first build (Rolldown plus QuickJS compile of all 33 modules, cold) | 0.81 to 0.94 s on the emulator, 4 sessions (worst 936 ms) | under 20 s | **pass** (about 21 times under) |

Reported, not gated: APK size, closure size (R2), peak memory, arm64 estimate; sections 5 to 8.

## 2. What was built and how

- Toolchain: Rolldown 1.5.0 declares `rust-version = "1.98.0"` and edition 2024; the repo's rustc is 1.97.0.
  I installed `1.98.0` (minimal profile plus the two Android targets) beside it and built the spike with it
  (`RUSTUP_TOOLCHAIN=1.98.0`). Not attempted on 1.97 (Cargo refuses a crate whose `rust-version` is newer).
- oxc: Rolldown 1.5.0 pulls `oxc 0.162.0` (R3 as decided), one copy in the spike.
- Crates used: `rolldown`, `rolldown_common`, `rolldown_fs` (`memory`), `rolldown_plugin`,
  `rolldown_resolver`, `arcstr`, `anyhow` (all in Rolldown's own tree), `rquickjs =0.14.0`, `serde_json`, `tar`,
  `flate2`, `tokio`, `jni` (all already in the repo). No other crate.
- Input: `fn spike_build(tar_gz) -> Output` reads a tar.gz of the closure (section 5) into a
  `MemoryFileSystem` at `/ws/runtime-js/...` (the directory does not exist on any real file system),
  builds a `BundleFactory` with options mirroring `build.mjs` and calls `create_bundle_with_fs(fs, resolver)`
  with a `Resolver<MemoryFileSystem>` built by hand (`BundleFactory::new` always makes an `OsFileSystem`
  resolver, so `create_bundle_with_fs` is the way in; `rolldown-1.5.0/src/bundle/bundle_factory.rs`).
- Options: `platform: Neutral`, `format: Esm`, `code_splitting: true`, entry name `agent`,
  `entry_filenames agent.mjs`, `chunk_filenames chunks/[name]-[hash].mjs`, resolve `mainFields
  ["module","main"]`, `conditionNames ["import","default"]`, `inject Buffer` from `src/node-shims/buffer-inject.ts`.
- Plugins (the minimum port): `pidroid-modules` (virtual `pidroid:surface|device|html` per built-in extension;
  an import from outside `src/builtins/<ext>/` is an error) and one plugin for the node-shim aliases (exact
  match, as `build.mjs`'s `alias`, both `node:<n>` and `<n>`) plus `unusedPrelude` (a relative
  `vm.js` or `prelude-source.js` under `pi-codemode/dist/runtime/` resolves with `sideEffects: false`).
- JNI entry `Java_app_pidroid_debug_SpikeJni_run` (Android only), run on an 8 MiB-stack thread like
  `ConvertService.CONVERT_STACK_BYTES`. Reached from temporary debug-only code (suite `spike` in
  `SelfTestActivity`, and a temporary `isolatedProcess` `SpikeService` for the isolated run). All of it was
  reverted; nothing of it is committed.

## 3. Step 1: upstream reading and R4

Files read: `rolldown-1.5.0/src/bundle/bundle_factory.rs`, `rolldown_fs-1.5.0/src/memory.rs` and
`file_system.rs`, `rolldown_plugin-1.5.0/src/plugin.rs`, `rolldown_resolver-1.5.0/src/resolver.rs`,
`rolldown-1.5.0/src/utils/prepare_build_context.rs` and `load_source.rs`.

**R4 fact: `rolldown_fs` `memory` works; the extraction fallback is not needed.**
- `Resolver<Fs>` is generic over `Fs: FileSystem + Clone` and `MemoryFileSystem` implements it (and
  oxc_resolver's `FileSystem`), so oxc_resolver runs over it. Package `exports` with the `import` and `default`
  conditions, `mainFields` `["module","main"]`, nested `package.json` lookups and extensionless and `.ts`
  imports all resolved: the build resolved every one of the closure's 1,270 files and produced a working
  bundle (section 6). Symlinks are absent in `MemoryFileSystem` (`read_link` always fails, `metadata` is never
  a symlink), which matches this tree (`runtime-js/node_modules` has none in the closure; `npm ci` does not make any here).
- Rolldown's source loading goes through the `Fs` the bundle was given (`load_source.rs`:
  `fs.read_to_string`); there is no `std::fs` use in `rolldown`, `rolldown_plugin` or `rolldown_common` source.
- The tree is read in 25 to 56 ms (gunzip, untar, insert into the VFS; 10.9 MB).
- Cost of using it: `create_bundle_with_fs` and a hand-built `Resolver` (about 10 lines), and
  `BundleFactory::new(..)` still builds a throwaway `OsFileSystem` resolver (harmless; it touches no file).
- `PluginContext::resolve` from inside a plugin returned `Err(NotFound("./vm.js"))` for a relative specifier
  that the default resolver resolves fine in the same build (seen with `SPIKE_DEBUG`:
  `prelude-candidate ./vm.js from Some("/ws/runtime-js/node_modules/@earendil-works/pi-codemode/dist/runtime/inline.js") -> Err(NotFound("./vm.js"))`).
  I did not find out why (possibly `skip_self` with a single plugin); the spike's `unusedPrelude` computes the
  path itself instead. Task 2's port of `unusedPrelude` should do the same or investigate.

## 4. Step 3 and Step 5: cross-compile, the converter's limits, G1 and G2

### Cross-compile (G1, build half)

`cargo ndk -t x86_64` and `-t arm64-v8a`, `build --release --lib`, with `scripts/build-android-libs.sh`'s
environment (`LIBCLANG_PATH`, `BINDGEN_EXTRA_CLANG_ARGS_<triple>` with the API-21 versioned triple and
sysroot), NDK 30.0.16248370. Both finished (x86_64 3m24s and 4m02s, arm64 3m33s, 4 cores).

Dependency findings:
- rquickjs on Android needs the `bindgen` feature; the first build failed exactly as the repo's other crates
  say: `warning: rquickjs-sys@0.14.0: rquickjs probably doesn't ship bindings for platform
  `x86_64-linux-android(n/a)`. try the `bindgen` feature instead.` then ``error: could not compile
  `rquickjs-sys` (lib) due to 1 previous error``. With `features = [..., "bindgen"]` (as `core/runtime`) it builds.
- **`oxc_sourcemap` is built as a cdylib**, and `cargo ndk` copies it into the output:
  `liboxc_sourcemap-<hash>.so` (462,312 B x86_64, 490,952 B arm64). `Cargo.toml` already says (the
  `oxc_codegen` note) that this would ship unused in the APK. Rolldown needs sourcemaps, so the converter's
  build must delete that file (as `build-android-libs.sh` already does for `libpidroid_runtime.so` in the core's
  output) or the Gradle packaging must exclude it.
- Rolldown has no allocator crate (`mimalloc` and `jemalloc` are in the npm binding only, not the library).
  It uses `rayon` (global pool) and `tokio` (the spike builds a multi-thread runtime itself).
- Threads in the isolated process: rayon and tokio worker threads start and run (4 CPUs here, so the pool is
  4 workers; thread count 14 to 23, +9). `RAYON_NUM_THREADS` is the knob if a lower thread count is wanted.
- Binary size (the single oxc copy is inside these numbers, not separated; `cargo bloat` was not run):

  | Library (stripped with `llvm-strip`) | x86_64 | arm64-v8a |
  |---|---|---|
  | `libspike_rolldown.so` (Rolldown + oxc 0.162 + QuickJS + the embedded 2.17 MB closure archive) | 24,713,944 B | 22,481,448 B |
  | today's `libpidroid_convert.so` (oxc 0.158 transformer, html2text, image) | 5,654,256 B | 5,214,744 B |
  | gzip -6 of the above spike | 10,996,266 B | 10,282,463 B |
  | gzip -6 of today's convert | 2,230,792 B | 2,102,610 B |

  Unstripped spike: 34,022,632 B x86_64, 33,759,424 B arm64 (profile: `opt-level 2`, no LTO, `codegen-units 16`;
  a size-tuned profile with LTO would be smaller; not tried).

### Emulator runs (Step 5)

Method: run.cloud emulator, Android 16 (API 36), `sdk_gphone64_x86_64`, 4 CPUs, debug APK built from this
repo with `libspike_rolldown.so` added to `src/debug/jniLibs/x86_64`, the spike started with
`pidroid-debug://selftest/spike` (in the app process) or `spikeiso` (bound `isolatedProcess` service, uid 99001,
no app data, no files). `runcloud android` has no shell command, so the temporary JNI entry through
`SelfTestActivity` was used, as the brief says. Each session did 3 runs in one process (run 0 is cold).
All emulators were deleted; `runcloud android list --json` ends at `[]`.

Wall time per run, ms (`load` = untar into the VFS, `build` = Rolldown, `compile` = QuickJS bytecode of all 33
modules):

| Session | run 0 load+build+compile | run 1 | run 2 | median load+build | median compile |
|---|---|---|---|---|---|
| app process #1 | 37 + 352 + 452 = 841 | 26 + 278 + 436 | 25 + 256 + 437 | 304 | 437 |
| app process #2 | 35 + 342 + 441 = 818 | 26 + 258 + 421 | 26 + 255 + 443 | 284 | 441 |
| app process #3 | 56 + 408 + 472 = 936 | 27 + 302 + 461 | 27 + 283 + 478 | 329 | 472 |
| isolated process | 34 + 344 + 430 = 808 | 25 + 267 + 428 | 25 + 263 + 431 | 292 | 430 |

Median over the four sessions: build (load+Rolldown) **298 ms**, QuickJS compile **439 ms**; cold first
build total **0.81 to 0.94 s**.

Host (this container, x86_64, 4 cores, same code, 3 runs): load 31 to 37 ms, Rolldown 403 to 431 ms, compile
538 to 562 ms (median 456 ms and 544 ms). The emulator host is faster than this container (about 0.65 times the
Rolldown time).

Sizes: input 1,270 files, 10,933,545 B; output 33 files, 7,628,042 B (entry 4,596,058 B + 32 chunks 3,031,984 B);
QuickJS bytecode 4,439,589 B. Today's esbuild output: 35 files, 7,429,176 B.

Memory, isolated process (`/proc/self/status`): `VmHWM` 114,512 kB before, **342,236 kB peak after 3 runs
(+227,724 kB)**; `VmRSS` 183,568 kB after (retained +69 MB: allocator and the rayon pool); `VmData` +158 MB;
threads 14 to 23. `VmSize` is about 16.6 GB because ART reserves address space, so an address-space
limit cannot apply to that process (see below). In the app process: `VmHWM` 454,952 kB to 663,600 kB (+209 MB).
Standalone on the host (a bare process): `VmHWM` 250 to 318 MB, `VmPeak` 945 MB.

**The converter's limits for a build op** (`convert.rs`; `ConvertService.kt`):
- Today: desktop `TRANSPILE_CHILD_MEMORY_BYTES` = 1 GiB `RLIMIT_AS`, `TRANSPILE_TIMEOUT` = 10 s (`ext/transpile.rs`),
  CPU limit = deadline + 2 s. Android: no memory cap (the isolated process is the bound; the low-memory killer
  reclaims it first), the client's deadline plus a watchdog `WATCHDOG_MARGIN_MS`, an 8 MiB thread stack.
- Desktop address space, measured on the host with `ulimit -v`: **fails at 512 MiB** (`The global thread pool has not been
  initialized.: ThreadPoolBuildError { kind: IOError(Os { code: 11, kind: WouldBlock, message: "Resource
  temporarily unavailable" }) }`) **and at 768 MiB** (`memory allocation of 56 bytes failed`); **passes at 1 GiB**
  (peak 945 MB, so with little room) and at 1.5 GiB. The build op needs **`RLIMIT_AS` of 2 GiB** on desktop (or
  fewer threads through `RAYON_NUM_THREADS` to keep the 1 GiB cap; not tested).
- Android memory: no limit to raise; budget about **+230 MB RSS** for the converter during a build, plus the
  retained 70 MB if the process is kept. The low-memory killer risk on small devices is not measured.
- Time: 0.8 to 0.94 s cold (emulator) against the 10 s transpile deadline, so the existing 10 s would already
  pass here; **name 30 s for the build op** (headroom for arm64 phones, section 8), watchdog margin as today.
- The run has no file access: the isolated process had no data directory, and the build read only the memory tree.

## 5. R2 fact: the closure

The closure is built from `runtime-js/dist/agent.meta.json`'s inputs (1,228 entries, 10,740,029 B; 4 of them
are virtual `pidroid-virtual:` modules, so 1,224 real files) plus every `package.json` from each input's
directory up to its package root, plus all of `runtime-js/src`. Result: **1,270 files, 10,933,545 B raw,
2,165,603 B as tar.gz** (Python `tarfile`, gzip level 9). That is 46 files more than the metafile lists: 39
`package.json` files and 7 other `src` files nothing imports. The Rolldown build succeeded with exactly these
files and nothing else in the file system, so the esbuild-derived closure is enough for Rolldown. The
`package.json` files esbuild's metafile does not list but Rolldown's resolver needs must be in the manifest. This
is about 11 MB raw, as R2 expected. The tar.gz of the 33 Rolldown outputs is 1,486,700 B (gzip level 6).

## 6. Step 2 and Step 4: the output, and `bundle.test.mjs`

- Output: `agent.mjs` plus 32 lazy chunks; one chunk is `rolldown-runtime-<hash>.mjs` (Rolldown's runtime
  helpers, imported by `agent.mjs` first). Names are `chunks/<name>-<hash>.mjs` with a mixed-case, base64url
  hash (`[A-Za-z0-9_-]{8}`); esbuild's are upper-case `[A-Z0-9]{8}`. `core/runtime/build.rs` accepts them
  (alphanumeric, `-`, `_`, `.`), but `build.mjs`'s own check and the `chunks_split_per_api` test pattern
  `^chunks\/[\w-]+-[A-Z0-9]{8}\.mjs$` do not.
- Exports of `agent.mjs`: the same 64 names as esbuild's (compared by parsing the export lists).
- Boot-loaded set (the entry and its static imports): `agent.mjs` plus 8 shared chunks (`buffer-inject`,
  `crypto`, `env-api-keys`, `estimate`, `fs`, `models`, `rolldown-runtime`, `streaming-json`); the API chunks
  (`anthropic-messages`, `openai-*`, `google-generative-ai`, `mistral-conversations`, `openrouter-*`, ...) are
  all lazy, as with esbuild.
- The codemode prelude: with a naive port the prelude stayed in `agent.mjs` (`vm.js` kept as a side-effect
  module) and the test failed with `AssertionError [ERR_ASSERTION]: agent.mjs holds the codemode prelude`.
  With the `unusedPrelude` port above (`sideEffects: false` for `vm.js` and `prelude-source.js` under
  `pi-codemode/dist/runtime/`) no output holds it.
- `node --test test/bundle.test.mjs` against the Rolldown output: 4 of 5 pass (`bundle is self-contained and
  Node-free`, `pi_packages_are_1_8_0`, `bundle_holds_every_shipped_factory`, `prelude_in_no_chunk`).
  `chunks_split_per_api` fails at its first assertion, `the manifest lists every output`: it compares
  `dist/agent.meta.json`, which is **esbuild's metafile** (an esbuild-specific file with per-output `inputs`
  and `bytesInOutput`), with the manifest, so it cannot pass against any other bundler's output. The test
  also needs `bytesInOutput` per module (Rolldown's `OutputChunk.modules` has rendered lengths). So the
  brief's "passes against it" holds for every assertion that reads the output; the metafile-shaped ones need a
  Rolldown metafile (Task 2 or 3 should write one from `OutputChunk.modules`) and `build.mjs`'s check
  regex relaxed for the new hash alphabet. Note: `test/extensions.test.mjs`, `mcp-http.test.mjs` and
  `mcp-shims.test.mjs` read the esbuild bundle or metafile and some of them rebuild `dist/` with esbuild, so
  they are not evidence either way; the evidence that the Rolldown bundle works is the emulator boot (section 7).
- Step 4: the QuickJS compile (`compile_module`, copied exactly: a runtime per module with the other chunks as
  `BuiltinResolver` and `BuiltinLoader`) compiled all 33 modules on the host in 538 to 562 ms (4,439,589 B of
  bytecode) and on the emulator in 421 to 478 ms.

## 7. Step 6: the boot measurement (G3)

Method: two debug APKs from the same tree (x86_64, the debug-with-test-hooks library, as the Phase 4 perf):
the embedded `runtime-js/dist/agent` is esbuild's (A) or the spike's Rolldown output with a regenerated
`manifest.json` (B), via `PIDROID_JS_BUILT=1` so Gradle does not rebuild it. A temporary suite `boot` in the
debug `SelfTest.kt` runs only `boot_bytecode` and `boot_bytecode_preinstalled` (the `bootTimes` of
`core/pidroid-core/src/perf.rs`, 5 fresh agents each, as the Phase 4 numbers). Each run is a fresh run.cloud
emulator with the APK installed, deep link `pidroid-debug://selftest/boot`. Runs alternated B, A, B, A, B, A, B, A, B
(the `runcloud` CLI cannot install a second APK on a live emulator, so "the same emulator" is the same
emulator class, interleaved, with the baseline re-measured in this session).

| Run | boot_bytecode median (ms) | boot_bytecode_preinstalled median (ms) |
|---|---|---|
| Rolldown 1 | 878.6 | 517.4 |
| esbuild 1 | 930.6 | 529.6 |
| Rolldown 2 | 899.7 | 524.5 |
| esbuild 2 | 900.1 | 530.9 |
| Rolldown 3 (slow instance: the `resources` phase, unrelated to the bundle, took 500.8 ms against about 380) | 1124.8 | 591.4 |
| esbuild 3 | 928.1 | 539.2 |
| Rolldown 4 | 880.1 | 517.4 |
| esbuild 4 | 875.1 | 508.1 |
| Rolldown 5 (slow instance: `resources` 478.8 ms) | 1059.7 | 546.2 |
| **Median of the runs, Rolldown** | **899.7** | **524.5** |
| **Median of the runs, esbuild** | **914.1** | **530.3** |
| Phase 4 record (not re-used) | 868 | 506 |
| Gate | at most 955 | at most 557 |

In the quiet runs the `load` phase (reading and instantiating the bytecode) is 378 to 384 ms for Rolldown
and 374 to 393 ms for esbuild, and `js_boot` 14.3 to 15.8 ms for both: the Rolldown bundle does not boot
slower. Medians drift between emulator instances (esbuild alone ranged 875 to 931 ms and 508 to 539 ms),
as the plan said; the two slow Rolldown runs show whole-instance slowness in unrelated phases. Both gates pass.
The Rolldown bundle boots and runs the agent on Android (agent boot, `js_boot` phase), which is the functional
check of the output.

**Reading the bytecode from a file instead of `include_bytes!`**: not measured as a boot: the spike's runs
read all 33 output files (7.6 MB of source text, as a stand-in; the bytecode is 4.4 MB) from the app's cache dir in
**1.5 to 2.2 ms** (warm page cache, 5 reads per session, 3 sessions: 1.54 to 2.24 ms). Cold-flash reads were not
measured (no way to drop caches). The extra cost of a file read is therefore about 1 to 2 ms warm, against a
380 ms `load` phase; whether a cold read on a phone's flash adds more is open.

## 8. Step 7: size, and the arm64 estimate

I did not build release-style APKs with and without the archive: the repo's release build needs the full
Gradle `assembleRelease` flow for each of the two variants, there was 2 to 3 GB of free disk, and the delta
comes from two numbers measured directly. So the figures below are measured parts, added up, not built APKs.

- Rolldown in the converter: stripped `.so` 22.48 MB against 5.21 MB today (arm64), +17.3 MB raw,
  **+8.2 MB compressed (gzip -6; the APK deflates `.so` files)**, including oxc 0.162 (the one copy R3 keeps; today's
  convert already has oxc 0.158, so the real increase is smaller by about oxc's transformer and codegen share,
  not measured) and the spike's own QuickJS and 2.17 MB closure archive. x86_64: +19.1 MB raw, +8.8 MB compressed.
  Estimate for the device APK (arm64 only): **about +7 to +8 MB**.
- Bytecode embedded against the archive: Rolldown's bytecode is 4,439,589 B (esbuild's: 110,088 B larger,
  from the `libpidroid_runtime.so` sizes 15,492,344 and 15,382,256 B). Deflated (ratio 0.41, measured on an older build directory's `.qbc` files, not on this bytecode), about 1.8 MB. The closure tar.gz (source plus closure) is 2,165,603 B, already
  compressed, so replacing the embedded bytecode with the archive costs **about +0.4 MB** in the APK.
- Debug APK sizes (x86_64, for the record): 274,531,044 B with the spike library and esbuild bundle;
  275,668,332 B with the Rolldown bundle (`libpidroid_core.so` +1.1 MB: it embeds the bundle's source with test
  hooks).

**arm64 estimate (not measured; run.cloud has no arm64).** The emulator host is faster than this
container (Rolldown 0.65 times the host time), so I have no phone ratio at all. Phone CPUs run Rolldown (rayon
over cores) and QuickJS compile (single thread) about 2 to 4 times slower than a server core, which would put a
cold first build at about 2 to 4 s; even a 10 times slowdown gives about 9 s, under 20 s. This is a guess to
show the margin, not a measurement; the Pixel run (README item 38) is where to confirm it.

## 9. Concerns for the controller

1. **rustc 1.98 is required by Rolldown 1.5.0** (`rust-version = "1.98.0"`); the repo's toolchain and
   `core/Cargo.toml`'s oxc note say 1.97. R3's oxc 0.162.0 also needs it (the note says 0.159+ do). Task 2a
   must move the workspace toolchain (and CI, the Flutter/NDK cloud images) to at least 1.98 first. The
   spike used a side-installed 1.98.0 and the NDK flow worked unchanged with it.
2. **`liboxc_sourcemap-*.so` is emitted next to the libraries** and must be excluded.
3. **APK +7 to +8 MB (arm64)**, compressed, as above; the controller decides (no numeric gate, R9).
4. **Build output differences to handle in Task 2/3**: no esbuild-shaped metafile (the `bundle.test.mjs`
   `chunks_split_per_api` test and `build.mjs`'s checks use it), a new `rolldown-runtime-<hash>.mjs` chunk, a
   different hash alphabet, and the `unusedPrelude`/`alias` ports done in a plugin (plugin-side
   `ctx.resolve` returned `NotFound` here).
5. Memory: about +230 MB RSS in the converter during a build; low-memory-killer behaviour on small phones is
   untested. Desktop `RLIMIT_AS` for the build op needs 2 GiB (1 GiB passes only with 5 percent to spare).
6. Boot numbers come from run.cloud emulators, as the baselines did; two of nine Rolldown runs hit slow
   instances (noted), and the medians include them without being worse than the gate.
7. The spike source stays at `core/spike-rolldown/` on this machine, excluded from git through
   `.git/info/exclude`, with its `closure.tar.gz`; no workspace member, nothing committed except this file.
