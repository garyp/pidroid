# PiDroid spike app (Phase 0)

This app runs spike 0.1 on Android. It does 5 cold boots, 10 turns against an in-app mock, an in-process kill and resume, and Durable's storage conformance. It logs the results to logcat.

The steps below are the ones that worked on Linux x86_64. Run every command from the repository root unless a step says otherwise.

## 1. Toolchain

| Item | Version |
|---|---|
| Rust | 1.97.0 |
| JDK | 17 or newer (21 used) |
| Android cmdline-tools | `commandlinetools-linux-16111833` |
| Platform | `platforms;android-37.2` (compileSdk 37.2; targetSdk 37; minSdk 36 so it installs on run.cloud's Android 16 emulators) |
| build-tools | 37.0.0 |
| NDK | r30, `ndk;30.0.16248370` |
| cargo-ndk | 4.1.2 |
| Gradle | 9.9.2 (wrapper committed, distribution SHA-256 pinned) |
| AGP | 9.5.2 |
| Kotlin Gradle plugin | 2.4.21 (AGP 9 built-in Kotlin; pinned from the root `build.gradle.kts`) |

Install the SDK and NDK. This is the standard install sequence for the versions above, not a recorded transcript of the commands run:

```sh
export ANDROID_HOME=/opt/android-sdk
mkdir -p "$ANDROID_HOME/cmdline-tools"
curl -fLo /tmp/cmdline-tools.zip https://dl.google.com/android/repository/commandlinetools-linux-16111833_latest.zip
unzip -q /tmp/cmdline-tools.zip -d "$ANDROID_HOME/cmdline-tools"
mv "$ANDROID_HOME/cmdline-tools/cmdline-tools" "$ANDROID_HOME/cmdline-tools/latest"
yes | "$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" --licenses
"$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" \
  "platform-tools" "platforms;android-37.2" "build-tools;37.0.0" "ndk;30.0.16248370"
```

Install the Rust targets and cargo-ndk:

```sh
rustup target add aarch64-linux-android x86_64-linux-android
cargo install cargo-ndk --version 4.1.2 --locked
```

## 2. Build the JS bundles

`pidroid-core` embeds `runtime-js/dist/agent.mjs` at compile time, so build it first. The app also copies `dist/conformance.mjs` into its assets.

```sh
cd runtime-js
npm ci
npm run build
npm run build:conformance
cd ..
```

## 3. Cross-compile the native library

- Run this from `core/`. cargo-ndk 4.1.2 ignores `--manifest-path`.
- `LIBCLANG_PATH` is required. On Android, rquickjs generates its bindings with `bindgen`, because rquickjs-sys 0.14.0 ships none for Android.
- The two `BINDGEN_EXTRA_CLANG_ARGS_<triple>` variables are required with NDK r30. Its `sys/cdefs.h` stops with "Unversioned target triples are not supported!", and cargo-ndk 4.1.2 leaves bindgen on the unversioned `--target=<triple>`. The dashed names take precedence over the ones cargo-ndk sets, so they must repeat its `--sysroot` and `-I` flags. API 21 matches cargo-ndk's default platform.

```sh
export ANDROID_NDK_HOME=/opt/android-sdk/ndk/30.0.16248370
export LIBCLANG_PATH=$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/lib
SYSROOT=$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/sysroot
cd core
env "BINDGEN_EXTRA_CLANG_ARGS_aarch64-linux-android=--target=aarch64-linux-android21 --sysroot=$SYSROOT -I$SYSROOT/usr/include/aarch64-linux-android" \
    "BINDGEN_EXTRA_CLANG_ARGS_x86_64-linux-android=--target=x86_64-linux-android21 --sysroot=$SYSROOT -I$SYSROOT/usr/include/x86_64-linux-android" \
  cargo ndk -t arm64-v8a -t x86_64 -o ../android/spike-app/app/src/main/jniLibs \
    build --release -p pidroid-core --features test-hooks
cd ..
```

This writes `app/src/main/jniLibs/{arm64-v8a,x86_64}/libpidroid_core.so`. The Gradle task `checkJniLibs` fails the build if either file is missing.

## 4. Build or install the APK

```sh
cd android/spike-app
ANDROID_HOME=/opt/android-sdk ./gradlew assembleDebug   # build only
ANDROID_HOME=/opt/android-sdk ./gradlew installDebug    # build and install on the connected device
```

- The APK is written to `app/build/outputs/apk/debug/app-debug.apk`.
- To install a prebuilt APK, run `adb install -r app/build/outputs/apk/debug/app-debug.apk`.
- The build runs without warnings; no compatibility flags are set in `gradle.properties`.

## 5. Run with the mock (default)

```sh
adb shell am start -S -W -n app.pidroid.spike/.MainActivity
adb logcat -s PidroidSpike pidroid
```

- Kotlin logs use tag `PidroidSpike`, and Rust logs use tag `pidroid`.
- Watch for `CpuBudgetExceeded` during boot; report it if it appears.
- The run is finished when `PidroidSpike: done` appears. On the emulator it took about 11 s from start to done; a slow device may take longer.
- Lines to capture:
  - `start:`
  - `runSpike: {...}`: `bootMs`, `turnOverheadMs`, `turnOk`, `killResumeOk`, `errors`;
  - `mockMs: ... median=...`
  - `conformance: {...}`

Compute these:

- the median of `bootMs`;
- the median of `turnOverheadMs` minus the `median=` value on the `mockMs` line.
  (The spike report quotes the turn time including the mock: median 6.9 ms on the emulator, about 6.3 ms net of the 0.62 ms mock median.)

## 6. Run one real cloud turn

```sh
adb shell am start -S -W -n app.pidroid.spike/.MainActivity \
  --es mode real --es apiKey "$ANTHROPIC_API_KEY" --ez skipConformance true
adb logcat -s PidroidSpike pidroid
```

- This does 5 cold boots and **1 real turn**. Kill/resume is skipped.
- Expected result: `"mode":"real"`, `"turnOk":true` and a non-empty `assistantText`.
- The app never logs or stores the key.
- The key does appear in the `am start` arguments, so it lands in shell history and is briefly visible in the device's process list. Use a throwaway or limited key.
