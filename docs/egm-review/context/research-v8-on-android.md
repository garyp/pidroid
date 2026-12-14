# Research: V8 on Android for a Rust core, and Jetpack JavaScriptEngine (2026-11-24)

This is a subagent fact report.

## rusty_v8 (`v8` crate)

- **Latest:** 152.2.0 (2026-08-20), MIT.
- **No Android prebuilts.** `librusty_v8_release_aarch64-linux-android.a.gz` returns 404 for v152.2.0, v150.0.0, v145.0.0, v140.0.0, v137.0.0, v130.0.0, v129.0.0 and v0.106.0. The iOS and Linux aarch64 assets return 200.
- **CI:** the matrix has no Android target. Android was removed from CI (#1558).
- **Known breakage:** issue #1640 (open since 2024-10) reports that 129 worked on Android, while 130.x failed and needed patches (e.g. disabling relative vtables).
- **Source build:** `build.rs` has an Android path (NDK r26c). The README documents `V8_FROM_SOURCE=1 cargo build --target aarch64-linux-android`. This is documented but not CI-tested.
- **Prebuilt archives:** can be consumed via `RUSTY_V8_ARCHIVE` / `RUSTY_V8_MIRROR`. Community Android mirrors exist (e.g. a 152.2.0 "mirror" release), but they are unverified; one has already disappeared.

## Third-party V8 builds

These are not linkable with the rusty_v8 bindings. The bindings must match the exact V8 version and build flags (pointer compression, sandbox, Chromium libc++), and a mismatch causes silent memory corruption.

- **Javet** (`javet-v8-android` 6.0.4, 2026-11-22, V8 15.8): best maintained. Java/JNI API, Apache-2.0, includes an inspector. It suits a Kotlin host, not a Rust one.
- **Kudo `v8-android-jit`** 11.1000.4 (2023): stale.
- **NativeScript** (V8 14.9): built for its own runtime.
- **nodejs-mobile:** stuck on V8 10.2.
- **WebView's `libwebviewchromium`:** V8 symbols are not exported.

## Jetpack JavaScriptEngine (`androidx.javascriptengine`)

- **Versions:** 1.1.1 stable (2026-09-23); 1.2.0-alpha01 (2026-11-18) adds multiple sandboxes.
- **Engine:** the WebView provider's V8, running in an isolated sandboxed process.
- **Features:** promises, WASM compilation, ArrayBuffer passing, console callback, heap limits, termination, message ports (1.1.0+).
- **No host-function binding.** Host calls would be RPC over message ports, crossing Binder IPC each time.
- **Missing:** fetch, filesystem, modules, DevTools. Timers are likely missing (unverified).
- **Verdict:** fine for sandboxed snippets; poorly suited to hosting a full agent harness.

## Most practical V8 path

Build the pinned `v8` crate with `V8_FROM_SOURCE=1` for `aarch64-linux-android` once per version bump in our own CI. Publish the artifact and consume it via `RUSTY_V8_ARCHIVE`.

## Sources

- crates.io `v8`
- https://github.com/denoland/rusty_v8 (README, build.rs, ci.yml)
- https://github.com/denoland/rusty_v8/issues/1640
- Maven Central `com.caoccao.javet`
- https://developer.android.com/jetpack/androidx/releases/javascriptengine
- https://developer.android.com/develop/ui/views/layout/webapps/jsengine
