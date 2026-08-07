# Bundling the Google Tensor NPU runtime into the APK

**Status:** implemented, pending Pixel 10 Pro hardware confirmation. `scripts/fetch-npu-runtime.sh`,
the `packaging { jniLibs { useLegacyPackaging = true } }` flag, the `LiteRtLmEngineHost` dispatch-library
diagnostics, and the `android-versions.env` pins + consistency test are all in place; the only
outstanding item is the on-device NPU load verification (no emulator can exercise it — see
`docs/dev/local-llm-emulator-runsheet.md`).
**Problem:** loading `gemma-4-E2B-it_Google_Tensor_G5.litertlm` on a Pixel 10 Pro crashes instead of
running on the NPU, because the app ships no LiteRT dispatch library for Google Tensor.

**Related:** `docs/architecture/local-llm.md` (the plugin seam this lands in),
`docs/superpowers/specs/2026-07-25-per-soc-model-selection-design.md` (how the `_Google_Tensor_G5`
variant gets selected in the first place), `src-tauri/plugins/tauri-plugin-local-llm/README.md`.

---

## Root cause

`com.google.ai.edge.litertlm:litertlm-android:0.14.0`'s AAR contains exactly one native library:

```
jni/arm64-v8a/liblitertlm_jni.so   20,790,656 bytes
jni/x86_64/liblitertlm_jni.so      24,649,544 bytes
```

No vendor dispatch library. LiteRT resolves that at runtime out of a directory the caller names —
which is what `LiteRtLmEngineHost.kt`'s `Backend.NPU(nativeLibraryDir = appContext.applicationInfo.nativeLibraryDir)`
supplies. Nothing has ever put a dispatch library there, so every NPU attempt fails inside
`Engine.initialize()`.

The lookup, in LiteRT's own source (`litert/runtime/dispatch/litert_dispatch.cc`,
`litert/core/dynamic_loading.cc`):

```cpp
// GetSharedLibraryPath()
LiteRtGetEnvironmentOptionsValue(env_options, kLiteRtEnvOptionTagDispatchLibraryDir, &dispatch_lib_dir);
litert::internal::FindLiteRtDispatchSharedLibs(dispatch_lib_dir.str_value, dispatch_lib_paths);
if (dispatch_lib_paths.empty()) {
  LITERT_LOG(LITERT_ERROR, "No dispatch library found in %s", dispatch_lib_dir.str_value);
```

`FindLiteRtDispatchSharedLibs` → `FindLiteRtSharedLibsHelper`, which is a **filesystem directory
walk** — `Exists(search_path)`, then `std::filesystem::directory_iterator`, `access(path, R_OK)`,
`entry.is_regular_file()` — collecting every entry whose stem starts with `libLiteRtDispatch`, then
`dlopen`ing the absolute path it found. Two consequences drive the whole design below: the file has
to exist as a **real regular file in a real directory**, and any `libLiteRtDispatch*.so` in that
directory will do (the vendor is chosen by which one is present, not by name matching).

`"No dispatch library found in <path>"` in logcat is the confirming symptom.

## Scope: Google Tensor only

Bundle exactly one file:

| File | Why |
|---|---|
| `libLiteRtDispatch_GoogleTensor.so` | The AOT dispatch library. This is the whole fix. |

Deliberately **not** bundled:

- `libLiteRtCompilerPlugin_google_tensor.so` — JIT only. Our catalog ships AOT-compiled
  `.litertlm` artifacts (`gemma-4-E2B-it_Google_Tensor_G5.litertlm`), so there is nothing to compile
  on device. Evidence: `deploy_and_run_on_android.sh` in `google-ai-edge/litert-samples` pushes the
  compiler plugin only under `if [[ "$USE_JIT" == "true" ]]`.
- The Tensor NPU driver itself. On Pixel it is a **system library** at
  `/vendor/lib64/libedgetpu_litert.so` (LiteRT hardcodes that path in
  `litert/vendors/google_tensor/adapter_odc.cc`), like MediaTek's NeuroPilot and Samsung's Eden. The
  same deploy script pushes a vendor driver stack only for Qualcomm; the Google Tensor branch pushes
  the dispatch library and nothing else.

  **But not bundling it is not the same as not declaring it** — see "Build wiring" below. This
  section originally stopped at "it's a system library", and that omission is what cost a full
  Pixel 10 Pro debugging session.
- **Qualcomm**, despite the catalog carrying `qcs8275`/`sm8750` variants. Qualcomm needs the whole
  QNN stack (`libQnnHtp.so`, `libQnnSystem.so`, `libQnnHtpPrepare.so`, plus a stub/skel pair per HTP
  version across v69–v81) — tens of MB, and it realistically wants the Play device-group split
  delivery described under "Rejected" below. Separate piece of work.
- **MediaTek / Samsung**. Each is a single dispatch library and would be cheap, but no catalog
  variant targets either vendor today, so it would be dead weight.

## Acquisition: `scripts/fetch-npu-runtime.sh`

Google publishes the runtimes as GitHub release assets on `google-ai-edge/LiteRT`, not on Maven
(confirmed against `dl.google.com/dl/android/maven2/com/google/ai/edge/litert/group-index.xml`,
which lists only `litert`, `litert-api`, `litert-gpu`, `litert-metadata`, `litert-support` — no NPU
artifact). Release **v2.1.6** carries three assets, of which we want the first:

- `litert_npu_runtime_libraries.zip` ← AOT
- `litert_npu_runtime_libraries_jit.zip`
- `litert_cc_sdk.zip`

Pins go in `scripts/android-versions.env`, the existing single-source-of-truth file:

```
LITERT_NPU_RUNTIME_VERSION=2.1.6
LITERT_NPU_RUNTIME_SHA256=      # trust-on-first-download until filled in; see below
```

The script:

1. Downloads `https://github.com/google-ai-edge/LiteRT/releases/download/v${VERSION}/litert_npu_runtime_libraries.zip`
   into `~/.cache/pidroid-npu-runtime/`, so repeat builds and CI re-runs cost no network.
2. Verifies sha256 against the pin. Empty pin → computes it, prints it prominently as a
   trust-on-first-download baseline, and continues. Non-empty pin → mismatch is a hard error. This
   mirrors the TOFU sidecar already used for test-model provisioning
   (`tests/android/global-setup.ts`), for the same reason: we cannot know a third party's hash ahead
   of the first fetch, and pretending otherwise means either a fabricated constant or no check at all.
3. Extracts exactly
   `litert_npu_runtime_libraries/google_tensor_runtime/src/main/jni/arm64-v8a/libLiteRtDispatch_GoogleTensor.so`
   to `src-tauri/plugins/tauri-plugin-local-llm/android/src/main/jniLibs/arm64-v8a/`.
4. **Fails loudly, printing the zip's real listing, if that member is absent.** The path comes from
   `litert-samples`' Bazel `BUILD` file, which references the sibling MediaTek module as
   `litert_npu_runtime_libraries/mediatek_runtime/src/main/jni/arm64-v8a/libLiteRtDispatch_MediaTek.so`.
   It has not been verified against the actual Google Tensor zip (see "Unverified" below), so a
   layout mismatch must abort rather than quietly produce an APK with no dispatch library — which is
   precisely the failure mode this whole document exists to remove.
5. Checks the ELF's `LOAD` segment alignment with `llvm-readelf` when the NDK is on `PATH`, warning
   if it is not 16 KB. Pixel 10 runs 16 KB pages; a 4 KB-aligned library cannot be loaded there at
   all. Skipped when the tool is absent — advisory, never fatal.
6. Is idempotent: an already-present file matching the expected hash is a no-op.

Exposed as an `android:fetch-npu-runtime` npm script and added to the three existing pre-hooks that
already run `android:sync-sources` — `preandroid:dev`, `preandroid:build`, `pretest:android:build` —
plus `android:init`, so a fresh checkout cannot silently build an NPU-less APK. It stays a separate
script rather than being folded into `sync-android-sources.sh`, which owns the shadow-dir rsync and
the K2 toolchain rewrite and has no business fetching third-party binaries. `PIDROID_SKIP_NPU_RUNTIME=1` skips it, for
environments with no route to GitHub release assets (including the Claude Code remote sandbox, whose
GitHub gateway is scoped to this repository) and for CI jobs that only `cargo check`.

The extracted `.so` is gitignored. It is a Google-built binary; the repository stays binary-free and
version bumps stay one-line edits to the pins.

## Build wiring

**The plugin module carries the library.** `src-tauri/plugins/tauri-plugin-local-llm/android/src/main/jniLibs/arm64-v8a/`
is AGP's default source set, so this needs **no Gradle change in the plugin** — library-module
jniLibs merge into the consuming app and land in `nativeLibraryDir`, exactly where
`LiteRtLmEngineHost.kt:925` already points `Backend.NPU`. The plugin is the only caller of
`Backend.NPU`, so the dependency sits with the code that needs it, and the module stays
extraction-ready (`fetch-npu-runtime.sh` is the only PiDroid-side piece that would travel with it).

**The app module gets one line**, in `src-tauri/android/app/build.gradle.kts`:

```kotlin
packaging { jniLibs { useLegacyPackaging = true } }
```

Packaging is inherently an app-level decision, so this cannot live in the plugin.

This flag is load-bearing, and the reason is *not* the one Google's sample gives. That sample
comments it `// Needed for Qualcomm NPU runtimes`, which would lead a reader to skip it for a
Tensor-only build. The real constraint is the directory walk quoted under "Root cause": with AGP's
default (`useLegacyPackaging = false`) native libraries are stored uncompressed inside the APK and
never extracted, so `nativeLibraryDir` names a directory that is empty or absent.
`std::filesystem::directory_iterator` cannot walk an APK-internal `base.apk!/lib/arm64-v8a` path, so
the scan returns zero entries and NPU initialization fails. Had LiteRT instead called
`dlopen("libLiteRtDispatch_GoogleTensor.so")` by soname, bionic would have resolved it against the
app's native library search path — which *does* include `base.apk!/lib/arm64-v8a` — and no flag
would be needed. It doesn't, so the flag is needed, on the Tensor path as much as any other.

Qualcomm has an *additional* reason stacked on top: its `libQnnHtpV*Skel.so` files are loaded by the
cDSP via `ADSP_LIBRARY_PATH`, i.e. by the DSP's own loader outside bionic entirely, which cannot see
into an APK under any packaging. That is what the sample's comment is presumably pointing at, but it
is the narrower of the two requirements.

**Cost of the flag:** every native library in the APK is now compressed-in-APK plus extracted at
install time, including the 20 MB `liblitertlm_jni.so` and the Rust library. Install footprint grows
accordingly. Accepted — there is no per-library form of this setting.

**Not changed:**

- `minSdk` stays 28. Google's NPU sample pins 31, but every Tensor G5 device ships Android 16, so the
  gap is unreachable in practice; raising the floor would drop devices for no gain.
- No ABI filter. The library is arm64-only and simply absent from x86_64 outputs, which is correct —
  the emulator has no NPU regardless.
**Changed after on-device testing — this section originally said the opposite:**

- **A `<uses-native-library android:name="libedgetpu_litert.so" android:required="false"/>` entry
  IS required**, in the plugin's `AndroidManifest.xml` alongside the existing GPU entries. The
  original text here read "No `<uses-native-library>` entry. The NPU backend is pointed at a
  directory, not resolved through the platform's native-library namespace" — inferred from the
  sample deploy script pushing no vendor driver on the Google Tensor branch, and from the plugin
  manifest's own pre-existing comment. It is wrong, and it is the single reason the first
  correctly-bundled build still crashed.

  Both halves are needed, and they cover different libraries:

  | Library | Who supplies it | How LiteRT finds it |
  |---|---|---|
  | `libLiteRtDispatch_GoogleTensor.so` | us, via `fetch-npu-runtime.sh` → jniLibs | directory walk of `nativeLibraryDir`, passed via `Backend.NPU(...)` |
  | `libedgetpu_litert.so` | the device, `/vendor/lib64/` | `dlopen` **from inside the dispatch library**, subject to namespace isolation |

  With the dispatch library correctly bundled and loaded, `Engine.initialize()` still aborted.
  Verbose native logging (see "Diagnostics") showed why:

  ```
  litert : Loading shared library: .../lib/arm64/libLiteRtDispatch_GoogleTensor.so
         : Failed to dlopen 'libedgetpu_litert.so': dlopen failed:
           library "libedgetpu_litert.so" not found
         : Failed to load SouthBound symbols
  litert : [dispatch_api.cc:83] Failed to initialize SB
  tflite : Replacing 1 out of 1 node(s) with delegate (DispatchDelegate) node
  ```

  LiteRT installs the dispatch delegate **anyway** after SouthBound init fails, and the process then
  dies on a native `abort()` inside `nativeCreateEngine`. The bare-name "not found" is the signature
  of Android's native-library namespace isolation (API 28+) — the same barrier `libOpenCL.so` hits
  on the GPU path, lifted by the same declaration. `required="false"` keeps devices without the
  driver installable.

  **Verified on a Pixel 10 Pro:** with the entry added, the Tensor variant loads and runs on the NPU.

- No ABI filter change and no `minSdk` change were needed for any of this.

## Diagnostics

`LiteRtLmEngineHost` gains a file-existence check on the dispatch library before the NPU attempt:

- Under `backend: "auto"` (`npu → gpu → cpu`), a missing library logs why NPU was skipped instead of
  burning a ~10 s `Engine.initialize()` on a foregone conclusion — the same "fail fast on a definite
  unsupported" shape the MTP `Capabilities` probe already uses.
- Under an explicit `backend: "npu"`, the `loadModel` rejection says the dispatch library is not
  bundled, rather than surfacing a generic native failure.

This is what makes a recurrence self-diagnosing. The current symptom — a crash with no attribution —
cost a full investigation to trace back to a missing file.

## Compatibility risk

The dispatch ABI is versioned, and we are pairing litertlm-android **0.14.0** against a **v2.1.6**
dispatch library on faith. `liblitertlm_jni.so` contains the strings `"Found Dispatch API with an
unsupported version"`, `"Unsupported dispatch runtime version"`, and `"[%s:%d] Dispatch API version:
%d.%d.%d"`, so a mismatch is a real, reported outcome rather than a hypothetical.

`google-ai-edge/LiteRT` issue #7787 documents a Tensor G5 case where a reporter found no public
combination of runtime + dispatch + toolchain that produced a working NPU path, with a native
SIGSEGV on the strict path and a silent CPU fallback on the lenient one. That report predates v2.1.6
shipping `litert_npu_runtime_libraries.zip`, which is plausibly the fix, but it is not proof.

Treat a version rejection as the expected first failure, not a surprise. Escalation order: try
adjacent LiteRT release tags, then bump `litertlm-android` to 0.15.0 (now on Google Maven, published
2026-07-31). Both are pin edits, not redesigns.

## Verification

| Layer | What it covers |
|---|---|
| Unit (vitest) | Extend `tests/android-versions-consistency.test.ts` so `LITERT_NPU_RUNTIME_VERSION` cannot drift between `android-versions.env` and `fetch-npu-runtime.sh`. |
| Playwright | Nothing user-visible. None. |
| Android emulator | x86_64 — cannot exercise NPU at all. What it proves is the absence of a `useLegacyPackaging` regression: `tests/android/local-llm.spec.ts` must stay green. |
| Pixel 10 Pro | The only real test. Hardware acceleration on, load `gemma-4-E2B-it_Google_Tensor_G5.litertlm`, confirm `activeBackend === "npu"` and no crash. Added as a device item in `docs/dev/local-llm-emulator-runsheet.md`. |

`cargo check --target aarch64-linux-android` and `npm run test:android:build` (with the fetch
skipped) prove the Gradle and packaging changes compile without a device.

## Resolved by the first real fetch

The four items below were originally unverified, because the authoring session's GitHub gateway is
scoped to `garyp/pidroid` and 403s release assets on every HTTP path. GitHub Actions run
**30815031979** (`build-apk.yml`, dispatched against the implementing branch) performed the first
real download and settled three of them:

1. **The path inside the zip — the guess was WRONG, and the loud-failure branch caught it.** The
   vendor module directories sit at the **zip root**; there is no `litert_npu_runtime_libraries/`
   wrapper. Correct member:
   `google_tensor_runtime/src/main/jni/arm64-v8a/libLiteRtDispatch_GoogleTensor.so`. The original
   guess extrapolated from `litert-samples`' Bazel `BUILD`, which names the directory the sample
   expects *after* unzipping into its project root — not a path inside the archive. Keep step 4:
   it converted a silent NPU-less APK into a 14-second build failure with the real listing attached.
2. **sha256** of `litert_npu_runtime_libraries.zip` v2.1.6 (959 KB):
   `98aabbdce8607f6dc6ab7cb92217326eef24a8c97b973b69e62bd0ce14b7495b`. Pinned in both
   `android-versions.env` and the script literal — the latter is what actually enforces it, since the
   script deliberately does not source the env file; a consistency test now cross-checks the two.
3. **Library size: 314,624 bytes** (~307 KB). Comfortably negligible against the 20 MB
   `liblitertlm_jni.so` already in the APK, which retires the only real argument for conditional
   bundling.
4. **16 KB ELF alignment — PASSES.** `LOAD` segments are 16384-byte aligned, confirmed by run
   **30818351010** (the re-run against the corrected path), which reported
   `ELF LOAD alignment OK (16384 bytes, >= 16 KB)`. This was the one remaining item that could have
   been a hard blocker: a 4 KB-aligned library cannot be loaded on a Pixel 10 at all, and no amount
   of bundling would have helped. It is not.

That same run then built the universal debug APK end to end (aarch64 + x86_64) with
`useLegacyPackaging` on, and the second `fetch-npu-runtime.sh` invocation — `prebuild:apk` firing
after `android:init` had already run it — correctly no-opped, exercising the idempotence branch.

**Still unproven by CI:** that `libLiteRtDispatch_GoogleTensor.so` is actually *inside* the built
APK. AGP merging a library module's `jniLibs` into the app is standard behaviour and the build is
green, but nothing asserts it. A one-line `unzip -l "$APK" | grep libLiteRtDispatch_GoogleTensor.so`
guard after the "Locate APK" step in `build-apk.yml` would close that gap, and is worth adding —
a silently-absent library is the exact failure this document exists to prevent.

**Incidental finding, relevant to the deferred Qualcomm scope:** the AOT zip's 56 entries are
`google_tensor_runtime`, `qualcomm_runtime_v{69,73,75,79,81}`, `runtime_strings`, and a
`fetch_qualcomm_library.sh`. Each Qualcomm module ships only its own 412 KB
`libLiteRtDispatch_Qualcomm.so` — the QNN stack proper is fetched separately by that script. No
MediaTek or Samsung module is present in this asset at all, so the design's "each is a single
dispatch library and would be cheap" note does not hold for this zip; they would need another source.

## Rejected

**Google's dynamic-feature / app-bundle setup.** The zip ships as Gradle dynamic-feature modules
(`:litert_npu_runtime_libraries:google_tensor_runtime`, `…:qualcomm_runtime_v69`, …) plus a
`runtime_strings` library, driven by `device_targeting_configuration.xml` and device groups
(`Google_Tensor_G5`), producing an `.aab` installed via `bundletool --local-testing`. That machinery
exists to avoid shipping five vendors' runtimes to every device on Play. We ship one vendor's single
dispatch library to a sideloaded APK, so it buys nothing and costs substantial Tauri/Gradle
plumbing. Revisit if and when Qualcomm support lands.

**Downloading the dispatch library at runtime** next to the model, via
`tauri-plugin-file-downloader`. Non-starter: the downloads root is external storage, and LiteRT
`dlopen`s the library it finds. Loading executable code from an app-writable path is exactly what
Android's W^X enforcement blocks — `nativeLibraryDir` is read-only precisely so this works.

**Committing the `.so` to git.** Reproducible and network-free, but puts a Google-built binary in
history and turns version bumps into binary diffs.
