# PiDroid spike app (Phase 0)

This app runs spike 0.1 on Android. It does 5 cold boots, 10 turns against an in-app mock, an in-process kill and resume, and Durable's storage conformance. It logs the results to logcat.

The steps below are the ones that worked on Linux x86_64. Run every command from the repository root unless a step says otherwise.

## 1. Toolchain

| Item | Version |
|---|---|
| Rust | 1.97.0 |
| JDK | 17 or newer (21 used) |
| Android cmdline-tools | `commandlinetools-linux-16111833` |
| Platform | `platforms;android-37.0` |
| build-tools | 37.0.0 |
| NDK | r29, `ndk;29.0.14206865` |
| cargo-ndk | 4.1.2 |
| Gradle | 8.14.3 (wrapper committed) |
| AGP | 8.13.2 |

Install the SDK and NDK. This is the standard install sequence for the versions above, not a recorded transcript of the commands run:

```sh
export ANDROID_HOME=/opt/android-sdk
mkdir -p "$ANDROID_HOME/cmdline-tools"
curl -fLo /tmp/cmdline-tools.zip https://dl.google.com/android/repository/commandlinetools-linux-16111833_latest.zip
unzip -q /tmp/cmdline-tools.zip -d "$ANDROID_HOME/cmdline-tools"
mv "$ANDROID_HOME/cmdline-tools/cmdline-tools" "$ANDROID_HOME/cmdline-tools/latest"
yes | "$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" --licenses
"$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" \
  "platform-tools" "platforms;android-37.0" "build-tools;37.0.0" "ndk;29.0.14206865"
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

```sh
export ANDROID_NDK_HOME=/opt/android-sdk/ndk/29.0.14206865
export LIBCLANG_PATH=$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/lib
cd core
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
- AGP 8.13 warns about API 37, and D8 warns too. `gradle.properties` sets `android.suppressUnsupportedCompileSdk=37,37.0`, and the build succeeds.

## 5. Run with the mock (default)

```sh
adb shell am start -S -W -n app.pidroid.spike/.MainActivity
adb logcat -s PidroidSpike pidroid
```

- Kotlin logs use tag `PidroidSpike`, and Rust logs use tag `pidroid`.
- Watch for `CpuBudgetExceeded` during boot; report it if it appears.
- The run is finished when `PidroidSpike: done` appears. It takes about a minute or more.
- Lines to capture:
  - `start:`
  - `runSpike: {...}`: `bootMs`, `turnOverheadMs`, `turnOk`, `killResumeOk`, `errors`;
  - `mockMs: ... median=...`
  - `conformance: {...}`

Compute these:

- the median of `bootMs`;
- the median of `turnOverheadMs` minus the `median=` value on the `mockMs` line.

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
