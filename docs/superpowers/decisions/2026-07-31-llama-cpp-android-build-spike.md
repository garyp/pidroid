# llama.cpp-in-the-Tauri-plugin build-integration spike

Date: 2026-07-31 · Branch: `claude/llama-cpp-backend-eval-tski0q` · Host: 4 vCPU / 15 GB, no KVM
All rungs 0–4 were reached and completed. Runtime/on-device verification was out of scope (no emulator).

---

## 1. Verdict

**Viable, and considerably less work than Ensu's setup.** `llama-cpp-sys-2` cross-compiles, links and
packages cleanly for Android through PiDroid's existing `tauri android build` path. It needs **one**
environment variable that neither cargo-mobile2 nor `scripts/android-env.sh`'s stated contract
guarantees today (`ANDROID_NDK_ROOT`, which `android-env.sh` happens to already export) — and
**none** of Ensu's `CC_*`/`CXX_*`/`AR_*`/`RANLIB_*` gymnastics, because cargo-mobile2 already
supplies `TARGET_CC`/`TARGET_CXX`/`TARGET_AR` and llama-cpp-sys-2 drives CMake through the NDK's own
`android.toolchain.cmake`. `libc++_shared.so` is packaged **automatically** by cargo-mobile2 — zero
manual work. The LiteRT-LM Kotlin plugin coexists with no conflict.

Cost: **+3.14 MiB** of native code (arm64, release, stripped) plus **8.9 MiB** for `libc++_shared.so`,
and **~2.5 min** of cold CMake build per ABI. The measured debug-APK delta is much larger
(+93.4 MiB) but that is almost entirely Rust debug info from the bindgen-generated sys crate, not
shipped code — see Q3.

Two things a future implementer *must* handle, both found here:
`llama-cpp-2 = "=0.1.144"` does **not** pin `llama-cpp-sys-2`, and the mismatch is a hard compile
error; and the CMake sub-build silently targets **API 28** while the app's `minSdk` is 24.

---

## 2. Q1 — did cargo-mobile2's env suffice?

**No, but the missing piece is not what Ensu's script suggests.** Ensu exports
`CC_<target>`/`CXX_<target>`/`AR_<target>`/`RANLIB_<target>`. Those are **not** what is missing here.
The single missing variable is an NDK path under one of the three names `llama-cpp-sys-2` accepts.

### How cargo-mobile2 actually invokes cargo

`cargo-mobile2-0.22.4/src/android/target.rs:247-265` layers exactly these onto the cargo child:

```
ANDROID_NATIVE_API_LEVEL = <minSdk>
TARGET_AR   = $NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-ar
TARGET_CC   = $NDK/.../bin/aarch64-linux-android24-clang
TARGET_CXX  = $NDK/.../bin/aarch64-linux-android24-clang++
```

plus `ANDROID_HOME` and `NDK_HOME` from `src/android/env.rs`'s `ExplicitEnv`. Crucially these are
applied via `DuctExpressionExt::vars` → `duct::Expression::env` (`src/lib.rs:37-46`), which **adds
to** the inherited environment rather than replacing it (contrast `full_env`, used on the Apple
path). So the developer's shell env — including anything `source scripts/android-env.sh` exported —
*does* reach the build script.

### What llama-cpp-sys-2 needs

`build.rs` has two separate NDK lookups with **different** fallback behaviour:

* bindgen stage (`build.rs:296-330`): `ANDROID_NDK` → `ANDROID_NDK_ROOT` → `NDK_ROOT` →
  `CARGO_NDK_ANDROID_NDK` → **auto-detect via `ANDROID_HOME/ndk/<latest>`**.
* CMake stage (`build.rs:658-671`): `ANDROID_NDK` → `NDK_ROOT` → `ANDROID_NDK_ROOT` → **`panic!`**.
  No `NDK_HOME` and no `ANDROID_HOME` fallback.

### Evidence — exact cargo-mobile2 env, nothing else

```
$ env -i HOME=/root PATH=... TERM=dumb \
    ANDROID_HOME=/root/Android/Sdk NDK_HOME=$NDK ANDROID_NATIVE_API_LEVEL=24 \
    TARGET_AR=$BIN/llvm-ar TARGET_CC=$BIN/aarch64-linux-android24-clang \
    TARGET_CXX=$BIN/aarch64-linux-android24-clang++ \
    cargo build --release -p llama-cpp-sys-2 --target aarch64-linux-android
EXIT=101

  CXX_aarch64_linux_android = None
  TARGET_CXX = Some(/root/Android/Sdk/ndk/29.0.14206865/.../aarch64-linux-android24-clang++)
  cargo:rustc-link-lib=c++_shared

  --- stderr
  thread 'main' panicked at .../llama-cpp-sys-2-0.1.144/build.rs:662:17:
  Android NDK not found. Please set one of: ANDROID_NDK, NDK_ROOT, ANDROID_NDK_ROOT
```

Note what got *past*: the bindgen stage succeeded (auto-detected via `ANDROID_HOME`) and the cc-rs
compile of `wrapper_common.cpp` succeeded using `TARGET_CXX` — `CXX_aarch64_linux_android = None`.
**cargo-mobile2's env is sufficient for the cc-rs half.** Only CMake fails.

### Evidence — same env + `ANDROID_NDK_ROOT`, still no `CC_*`/`CXX_*`/`AR_*`/`RANLIB_*`

```
$ env -i ... ANDROID_NDK_ROOT=$NDK TARGET_AR=... TARGET_CC=... TARGET_CXX=... \
    cargo build --release -p llama-cpp-sys-2 --target aarch64-linux-android
EXIT=0   COLD_ELAPSED_S=151
    Finished `release` profile [optimized] target(s) in 2m 31s

$ grep -E 'ANDROID_PLATFORM|ANDROID_STL|CMAKE_BUILD_TYPE' .../out/build/CMakeCache.txt
ANDROID_PLATFORM:UNINITIALIZED=android-28
ANDROID_STL:UNINITIALIZED=c++_shared
CMAKE_BUILD_TYPE:STRING=Release
```

**One variable is the whole difference.** No `RANLIB_*` was ever needed — CMake gets its whole
toolchain from `CMAKE_TOOLCHAIN_FILE=$NDK/build/cmake/android.toolchain.cmake`, which
`build.rs:679-680` sets itself.

### Control — is `TARGET_CC`/`TARGET_CXX` load-bearing?

Yes. NDK vars present, `TARGET_*` removed:

```
$ env -i ... ANDROID_HOME=... NDK_HOME=... ANDROID_NDK_ROOT=... (no TARGET_*) cargo build ...
EXIT=101
  error occurred in cc-rs: failed to find tool "aarch64-linux-android-clang++": No such file or directory
```

So `TARGET_CC`/`TARGET_CXX`/`TARGET_AR` *are* required — cargo-mobile2 provides them under
`tauri android build`, and `scripts/android-env.sh` provides the `CC_*`/`CXX_*`/`AR_*` equivalents
for bare `cargo check`. Neither needs new work.

### Practical consequence for PiDroid

`scripts/android-env.sh` already exports `ANDROID_NDK_ROOT` (as a side effect of NDK resolution), so
**the documented PiDroid flow works today with no changes** — which is exactly what Rungs 2–4 below
demonstrate. But that is incidental, not contractual. A developer following Tauri's own docs
(`ANDROID_HOME` + `NDK_HOME` only) hits the panic. Recommended hardening, in preference order:

1. `src-tauri/.cargo/config.toml` with an `[env]` block setting `ANDROID_NDK_ROOT` — survives any
   invocation path and any shell.
2. Or make `android-env.sh`'s export of `ANDROID_NDK_ROOT` explicit and commented as load-bearing,
   and add it to `.github/workflows/android-build.yml`'s APK job.

### Rung 2 / Rung 3 results (with `source scripts/android-env.sh`)

| Rung | Command | Result |
|---|---|---|
| 2 | `cargo check --target aarch64-linux-android` | **PASS**, 157 s (2m36s) |
| 3 | `cargo build --release --target aarch64-linux-android` (whole app) | **PASS**, 362 s first / 54 s relink |

Rung 2 initially FAILED — see Q6, item 1 — for a version-skew reason unrelated to the build env.
Fixed by pinning `llama-cpp-sys-2`; it passed on the retry.

Proof the aarch64 native build is real:

```
$ find .../build/llama-cpp-sys-2-*/out -name '*.a'
  out/build/src/libllama.a            (65,775,268 bytes)
  out/build/ggml/src/libggml.a
  out/build/ggml/src/libggml-cpu.a
  out/build/ggml/src/libggml-base.a
  out/build/common/libllama-common.a
  out/libllama_cpp_sys_2_common_wrapper.a
$ readelf -h ... | grep Machine
  Machine: AArch64
```

---

## 3. Q2 — `libc++_shared.so`: automatic

**Fully automatic. No manual copying, no Gradle change, no `jniLibs` edit.**

`cargo-mobile2/src/android/target.rs:317-325` runs `llvm-readelf -d` on the freshly-built cdylib,
and if `libc++_shared.so` appears in `DT_NEEDED` it symlinks the NDK's copy into
`app/src/main/jniLibs/<abi>/` (`ndk.rs:251-269`, `jnilibs.rs`). Gradle then packages it.

Baseline APK — no `libc++_shared.so`:

```
$ unzip -l app-universal-debug.apk | grep '\.so$'
 24649544  lib/x86_64/liblitertlm_jni.so
194497408  lib/x86_64/libpidroid_lib.so
```

With llama.cpp:

```
$ unzip -l app-universal-debug.apk | grep '\.so$'
  9015544  lib/x86_64/libc++_shared.so        <-- appeared, unprompted
 24649544  lib/x86_64/liblitertlm_jni.so
267620720  lib/x86_64/libpidroid_lib.so

$ ls -la src-tauri/gen/android/app/src/main/jniLibs/x86_64/
libc++_shared.so -> /root/Android/Sdk/ndk/29.0.14206865/toolchains/llvm/prebuilt/
                    linux-x86_64/sysroot/usr/lib/x86_64-linux-android/libc++_shared.so
libpidroid_lib.so -> /home/user/pidroid/src-tauri/target/x86_64-linux-android/debug/libpidroid_lib.so

$ readelf -d src-tauri/target/x86_64-linux-android/debug/libpidroid_lib.so | grep NEEDED
  [liblog.so] [libandroid.so] [libc++_shared.so] [libdl.so] [libm.so] [libc.so]
```

Same on arm64 release: baseline `DT_NEEDED` = `libandroid libdl liblog libm libc`; with llama.cpp
`libc++_shared.so` is added.

llama.cpp is **statically** linked into `libpidroid_lib.so` (via `libllama.a`, `libggml*.a`) — there
are no separate `libllama.so`/`libggml.so` entries in the APK. Only the C++ runtime is shared.

**Coexistence with LiteRT-LM: clean.** `liblitertlm_jni.so` links its C++ runtime statically —
`readelf -d` shows `liblog libandroid libz libGLESv2 libEGL libGLESv3 libdl libm libc` and no
`libc++_shared.so`. So adding `libc++_shared.so` to the APK introduces no second-libc++/ODR hazard
between the two engines at the packaging level. (Runtime unverified — no emulator.)

Alternative worth noting: `android-static-stdcxx` (`ANDROID_STL=c++_static`) would drop the 8.9 MiB
`libc++_shared.so` entirely. Not tested in this spike.

---

## 4. Q3 — APK size delta

Both APKs built identically with `npm run test:android:build` (debug, `--target x86_64`).

| | baseline | with llama.cpp | delta |
|---|---|---|---|
| **APK file** | 235,464,777 B (224.6 MiB) | 333,433,286 B (318.0 MiB) | **+97,968,509 B (+93.4 MiB, +41.6%)** |
| `libpidroid_lib.so` in APK | 194,497,408 B | 267,620,720 B | +73,123,312 B (+69.7 MiB) |
| `libc++_shared.so` in APK | absent | 9,015,544 B | +9,015,544 B |

**That number badly overstates shipping cost.** It is a *debug, unstripped* build; the bulk of the
growth is Rust debug info for the bindgen-generated `llama-cpp-sys-2` bindings and the generic-heavy
`llama-cpp-2`, not code that would ship. The honest figure comes from a release build, measured
separately (`cargo build --release --target aarch64-linux-android`, same probe, with/without the
dependency):

| arm64 `libpidroid_lib.so` | baseline | with llama.cpp | delta |
|---|---|---|---|
| unstripped | 20,617,304 B | 24,667,024 B | +4,049,720 B (+3.86 MiB) |
| **stripped** (`llvm-strip`) | 15,133,992 B | **18,429,792 B** | **+3,295,800 B (+3.14 MiB)** |

Plus `libc++_shared.so` for arm64: 9,290,184 B (8.9 MiB), unstripped as shipped by the NDK.

**Realistic per-ABI release cost: ≈ 3.1 MiB of llama.cpp/ggml code + 8.9 MiB of libc++.** All APK
native entries are `Stored` (0% compression), so these are download bytes, not just install bytes.

Methodological note, because it changes the answer by ~15x: my first probe called only
`LlamaBackend::init()`, and `--gc-sections` discarded nearly all of llama.cpp — the linked `.so`
contained just **16** `ggml` and **19** `llama_` symbols and grew only 0.57 MiB. The numbers above
use the strengthened probe (load → tokenize → decode → sample → detokenize), which retains **1341**
`ggml` and **1573** `llama_` symbols. A minimal linkage test would have produced a badly optimistic
size estimate.

---

## 5. Q4 — build time

All on 4 vCPU. Cold = empty `target/.../build/llama-cpp-sys-2-*`.

| Measurement | Time |
|---|---|
| **Cold `llama-cpp-sys-2` alone, one ABI (aarch64, release): bindgen + full CMake llama.cpp** | **151 s (2m31s)** |
| Same, via `cargo check` (aarch64, debug profile) | 157 s (2m36s) |
| Rung 0 baseline full APK (`npm run test:android:build`, x86_64) | 607 s (10m07s) |
| Rung 4 full APK with llama.cpp, cold native build | 300 s (5m00s) — warm JS/Gradle caches |
| Rung 4b full APK, warm llama.cpp | 121 s (2m01s) |
| Rung 3 full aarch64 release build of the whole app | 362 s (6m01s) first, 54 s relink |

**≈ 2.5 min of added cold build per ABI**, cached thereafter (`cargo:rerun-if-env-changed` on the
NDK vars is the only thing that forces a rebuild). `build:apk` builds two ABIs → ~5 min added cold.
Note the CI cache key is `hashFiles('src-tauri/Cargo.lock')` (sccache) — sccache does **not** cache
the CMake sub-build, so CI pays the ~2.5 min/ABI on every cache-cold run.

---

## 6. Surprises / gotchas

1. **`llama-cpp-2 = "=0.1.144"` does not pin `llama-cpp-sys-2`, and the skew is a hard error.**
   The `=` pin applies only to the facade; the sys dependency is declared `version = "0.1.144"`,
   i.e. caret, so cargo resolved **0.1.153**. Result — 22 compile errors:
   ```
   error[E0425]: cannot find function `llama_rs_apply_chat_template_oaicompat` in crate `llama_cpp_sys_2`
   error[E0422]: cannot find struct ... `llama_rs_chat_template_result` in crate `llama_cpp_sys_2`
   error[E0282]: type annotations needed for `&[_]`   (x4)
   error: could not compile `llama-cpp-2` (lib) due to 22 previous errors
   ```
   Ensu is presumably shielded by a committed `Cargo.lock`. Fixed here with
   `cargo update -p llama-cpp-sys-2 --precise 0.1.144`; the pin lives in `src-tauri/Cargo.lock`
   (which *is* tracked). If a real implementation lands, pin `llama-cpp-sys-2` explicitly in
   `Cargo.toml` rather than relying on the lockfile alone — a `cargo update` would silently re-break it.
   Note this cost ~3.5 min of wasted CMake work: the sys crate builds *before* the facade fails.

2. **The CMake sub-build targets API 28, the app's `minSdk` is 24.** `CMakeCache.txt` shows
   `ANDROID_PLATFORM:UNINITIALIZED=android-28` — `build.rs:683-691` reads the `ANDROID_PLATFORM` /
   `ANDROID_API_LEVEL` env vars and defaults to `android-28`. It does **not** read
   `ANDROID_NATIVE_API_LEVEL`, which is the one cargo-mobile2 sets (to the real `minSdk`). So
   llama.cpp objects may reference symbols unavailable on API 24-27 devices, while Gradle happily
   ships `minSdk 24`. A real implementation must export `ANDROID_API_LEVEL=24` (or
   `ANDROID_PLATFORM=android-24`) alongside `ANDROID_NDK_ROOT`. **Unverified** whether an actual
   API-24 link failure occurs — no device here.

   Related trap: `scripts/android-versions.env` defines `ANDROID_PLATFORM=36` (compileSdk).
   `android-env.sh` deliberately `unset`s it before returning, which is the only reason it does not
   leak into llama-cpp-sys-2 as `android-36`. Anything that sources `android-versions.env` directly
   would silently build llama.cpp against API 36 with `minSdk 24`.

3. **`--gc-sections` will lie to you about size.** See Q3's methodological note. Any future
   size/perf measurement needs a probe that walks a real inference path.

4. **The C sub-build is Release even in a debug Rust profile.** `CMAKE_BUILD_TYPE:STRING=Release`.
   Good — on-device inference speed in debug APKs is not sabotaged, and it is why `libllama.a` is
   "only" 66 MB. (`build.rs` has an explicit workaround, cmake-rs issue #240, for the MSVC case.)

5. **Default features are fine as-is on Android.** `llama-cpp-2`'s defaults are
   `openmp` + `android-shared-stdcxx`. `build.rs:813` explicitly skips OpenMP on Android
   (`if cfg!(feature = "openmp") && !matches!(target_os, TargetOs::Android)`), so no
   `default-features = false` dance is needed. `android-shared-stdcxx` is what sets
   `ANDROID_STL=c++_shared` and emits `cargo:rustc-link-lib=c++_shared`.

6. **Scoping the dependency to `[target.'cfg(target_os = "android")'.dependencies]` matters a lot.**
   Otherwise `npm run rust:ci` / a plain host `cargo check` triggers a full host llama.cpp CMake
   build. The existing `jni` dependency in `src-tauri/Cargo.toml` already establishes this pattern.

7. **Disk cost.** `target/aarch64-linux-android/debug/build/llama-cpp-sys-2-*/out` is **519 MB**
   (653 MB for the 0.1.153 attempt) per version × per profile × per ABI. Four of those and you are
   at 2 GB of `target/`. CI runners and dev laptops will notice.

8. **The crate itself is 22 MB unpacked** (vendored llama.cpp source) — a one-time registry cost.

9. **libclang and cmake are hard prerequisites** beyond the normal PiDroid toolchain (bindgen 0.72
   needs libclang at build-script runtime). Both happened to be preinstalled in this sandbox
   (`cmake 3.28.3`, `libclang-18`); `scripts/setup-android-env.sh` does **not** install them, so it
   would need updating.

10. **`RANLIB_*` is never needed** — worth stating plainly since Ensu's `build-rust.sh` exports it.
    So is `CC_*`/`CXX_*`/`AR_*` under `tauri android build` (cargo-mobile2 supplies the `TARGET_*`
    forms). Ensu needs all of that because it drives cargo from a hand-rolled Gradle task with no
    cargo-mobile2 in the picture. PiDroid does not.

### Not verified

* Anything at runtime: no KVM, no emulator. Whether `LlamaBackend::init()` actually succeeds on a
  device, whether the API-28-vs-24 mismatch bites, and whether two C++ runtimes (static in
  `liblitertlm_jni.so`, shared for llama.cpp) coexist at process level are all **untested**.
* Release-signed APK size (only debug APKs were built; `test:android:build` is `--debug`).
* `armeabi-v7a` / 32-bit ABIs — only `aarch64` and `x86_64` were built.
* `android-static-stdcxx` as an alternative to shipping `libc++_shared.so`.

---

## 7. Exact diff applied

Left uncommitted in the working tree. `src-tauri/Cargo.lock` also changed (+161/-5: adds
`llama-cpp-2 0.1.144`, `llama-cpp-sys-2 0.1.144`, `bindgen`, `cmake`, `clang-sys`, `encoding_rs`,
`enumflags2` and friends) — omitted here for length; regenerate with
`cargo update -p llama-cpp-sys-2 --precise 0.1.144`.

```diff
diff --git a/src-tauri/plugins/tauri-plugin-local-llm/Cargo.toml b/src-tauri/plugins/tauri-plugin-local-llm/Cargo.toml
index 4d95891..3aacca2 100644
--- a/src-tauri/plugins/tauri-plugin-local-llm/Cargo.toml
+++ b/src-tauri/plugins/tauri-plugin-local-llm/Cargo.toml
@@ -12,3 +12,12 @@ tauri = { version = "2" }
 serde = { version = "1", features = ["derive"] }
 serde_json = "1"
 thiserror = "1"
+
+# SPIKE ONLY (2026-07-31 llama.cpp backend evaluation) — not for merge.
+# Android-only so a host `cargo check` never triggers the CMake/C++ sub-build.
+# Default features are `openmp` + `android-shared-stdcxx`; llama-cpp-sys-2's
+# build.rs skips openmp on Android anyway, and android-shared-stdcxx is what
+# makes the CMake build use ANDROID_STL=c++_shared and emit
+# `cargo:rustc-link-lib=c++_shared`.
+[target.'cfg(target_os = "android")'.dependencies]
+llama-cpp-2 = "=0.1.144"
diff --git a/src-tauri/plugins/tauri-plugin-local-llm/src/lib.rs b/src-tauri/plugins/tauri-plugin-local-llm/src/lib.rs
index 48e2cb6..9ccb93b 100644
--- a/src-tauri/plugins/tauri-plugin-local-llm/src/lib.rs
+++ b/src-tauri/plugins/tauri-plugin-local-llm/src/lib.rs
@@ -6,6 +6,10 @@ use tauri::{
 
 mod models;
 
+// SPIKE ONLY (2026-07-31 llama.cpp backend evaluation) — not for merge.
+#[cfg(target_os = "android")]
+mod llama_probe;
+
 #[cfg(desktop)]
 mod desktop;
 #[cfg(mobile)]
@@ -128,6 +132,17 @@ pub fn init<R: Runtime>() -> TauriPlugin<R> {
             get_device_soc,
         ])
         .setup(|app, api| {
+            // SPIKE ONLY (2026-07-31 llama.cpp backend evaluation) — not for merge.
+            // The env read is opaque to the optimizer, so this call site keeps
+            // llama.cpp reachable from the final cdylib without ever running at
+            // boot in practice.
+            #[cfg(target_os = "android")]
+            if let Ok(model_path) = std::env::var("PIDROID_LLAMA_PROBE") {
+                eprintln!(
+                    "[pidroid-spike] {}",
+                    llama_probe::probe(std::path::Path::new(&model_path))
+                );
+            }
             #[cfg(mobile)]
             let local_llm = mobile::init(app, api)?;
             #[cfg(desktop)]
```

New file `src-tauri/plugins/tauri-plugin-local-llm/src/llama_probe.rs`:

```rust
//! SPIKE ONLY (2026-07-31 llama.cpp backend evaluation) — not for merge.
//!
//! Reference to `llama-cpp-2` broad enough that the linker cannot
//! garbage-collect llama.cpp/ggml out of the final `libpidroid_lib.so`.
//!
//! A one-call probe (`LlamaBackend::init()` only) is NOT enough: with
//! `--gc-sections` the linker keeps only the reachable subgraph, so the
//! measured size delta comes out ~15x too small. This walks a realistic
//! load → tokenize → decode → sample → detokenize path instead, which is what
//! a production backend would pull in.

use std::path::Path;

use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::{AddBos, LlamaModel, Special};
use llama_cpp_2::sampling::LlamaSampler;

/// Runs a minimal inference round-trip and reports the outcome as a string.
///
/// Never called in normal operation — see `lib.rs`'s env-gated call site.
pub fn probe(model_path: &Path) -> String {
    let backend = match LlamaBackend::init() {
        Ok(backend) => backend,
        Err(err) => return format!("backend init failed: {err}"),
    };

    let model = match LlamaModel::load_from_file(&backend, model_path, &LlamaModelParams::default())
    {
        Ok(model) => model,
        Err(err) => return format!("model load failed: {err}"),
    };

    let mut ctx = match model.new_context(&backend, LlamaContextParams::default()) {
        Ok(ctx) => ctx,
        Err(err) => return format!("context creation failed: {err}"),
    };

    let tokens = match model.str_to_token("hello", AddBos::Always) {
        Ok(tokens) => tokens,
        Err(err) => return format!("tokenize failed: {err}"),
    };

    let mut batch = LlamaBatch::new(512, 1);
    for (i, token) in tokens.iter().enumerate() {
        let is_last = i == tokens.len() - 1;
        if let Err(err) = batch.add(*token, i as i32, &[0], is_last) {
            return format!("batch add failed: {err}");
        }
    }
    if let Err(err) = ctx.decode(&mut batch) {
        return format!("decode failed: {err}");
    }

    let mut sampler = LlamaSampler::chain_simple([LlamaSampler::temp(0.7), LlamaSampler::dist(42)]);
    let next = sampler.sample(&ctx, batch.n_tokens() - 1);
    sampler.accept(next);

    match model.token_to_str(next, Special::Tokenize) {
        Ok(text) => format!("n_ctx={} sampled={text:?}", ctx.n_ctx()),
        Err(err) => format!("detokenize failed: {err}"),
    }
}
```

### Raw logs

All under `/tmp/claude-0/-home-user-pidroid/40d56573-c596-5f17-bcf3-c4bdb7f6e49e/scratchpad/`:
`rung0-baseline.log`, `rung2-check.log` (version-skew failure), `rung2b-check.log`,
`q1-cargomobile-env.log` (the NDK panic), `q1-no-targetcc.log` (cc-rs failure),
`q1-fix-ndkroot.log`, `q4-cold-sys.log`, `rung3-full-release.log`, `rung3b-full-release.log`,
`baseline-aarch64-release.log`, `rung4-apk.log`, `rung4b-apk.log`,
`baseline-apk-listing.txt`.
