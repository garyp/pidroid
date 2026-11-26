# PiDroid Android app

The Android host for the Rust core (`core/pidroid-core`). The core is the app's only security
boundary: Kotlin carries out what Rust decides (wake plans, the Keystore, platform calls) and
never sees a secret value except the provider key on its way from the key field to Rust.

Gradle root: this directory. App module `:app`, namespace `app.pidroid`.

## Build profiles

| Build type | applicationId | Rust library | Contents |
|---|---|---|---|
| `debug` | `app.pidroid.debug` | `--release --features test-hooks` | adds the debug source set (`src/debug`: `DebugHooks`, `MockServer`) and the debug assets (`conformance.mjs`, `anthropic_hello.sse`) |
| `release` (the **device build**) | `app.pidroid.dev` | `--release`, no features | production code only (`src/release/.../DebugHooks.kt` is a no-op). Signed with the debug key until release signing (Phase 4); not minified |

The debug build starts the in-app mock provider on `127.0.0.1:18080` before the core starts and
points the core at it, so it never talks to the real API. The device build talks to the real
provider; it is the owner's real-key path (paste the key in the app's key field).

## Toolchain

| Item | Version |
|---|---|
| Rust | 1.97.0, targets `aarch64-linux-android`, `x86_64-linux-android` |
| JDK | 17 or newer (21 used) |
| Platform | `platforms;android-37.2` (compileSdk 37.2; targetSdk 37; minSdk 36 so it installs on run.cloud's Android 16 emulators) |
| build-tools | 37.0.0 |
| NDK | r30, `ndk;30.0.16248370` |
| cargo-ndk | 4.1.2 |
| Gradle | 9.9.2 (wrapper committed, distribution SHA-256 pinned) |
| AGP | 9.5.2 |
| Kotlin Gradle plugin | 2.4.21 (AGP 9 built-in Kotlin; pinned from the root `build.gradle.kts`) |
| Node | the version `runtime-js` uses |

Install the SDK and NDK (the standard sequence for these versions):

```sh
export ANDROID_HOME=/opt/android-sdk
mkdir -p "$ANDROID_HOME/cmdline-tools"
curl -fLo /tmp/cmdline-tools.zip https://dl.google.com/android/repository/commandlinetools-linux-16111833_latest.zip
unzip -q /tmp/cmdline-tools.zip -d "$ANDROID_HOME/cmdline-tools"
mv "$ANDROID_HOME/cmdline-tools/cmdline-tools" "$ANDROID_HOME/cmdline-tools/latest"
yes | "$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" --licenses
"$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" \
  "platform-tools" "platforms;android-37.2" "build-tools;37.0.0" "ndk;30.0.16248370"
rustup target add aarch64-linux-android x86_64-linux-android
cargo install cargo-ndk --version 4.1.2 --locked
```

## Build

```sh
export ANDROID_HOME=/opt/android-sdk
export ANDROID_NDK_HOME=/opt/android-sdk/ndk/30.0.16248370   # optional: Gradle passes its NDK
cd android
./gradlew :app:assembleDebug :app:assembleRelease             # arm64-v8a and x86_64
./gradlew -Ppidroid.abis=x86_64 :app:assembleRelease          # one ABI (the emulator's)
```

- APKs: `app/build/outputs/apk/{debug,release}/app-{debug,release}.apk`.
- The Gradle tasks `buildRustDebug` and `buildRustRelease` run
  `scripts/build-android-libs.sh <outDir> <abis> [test-hooks]`, and the variant picks the output
  up as generated `jniLibs` (AGP places it under `app/build/generated/jniLibs/<task>/`). Nothing
  generated is committed.
- The script builds the JS bundles (`runtime-js`: `npm ci` only if `node_modules` is missing,
  then `npm run build` and `npm run build:conformance`; the core embeds the agent bundle) and
  then runs `cargo ndk ... build --release -p pidroid-core` from `core/`:
  - from `core/`, so `core/.cargo/config.toml` applies (SQLite without `load_extension`);
    cargo-ndk 4.1.2 ignores `--manifest-path`;
  - `LIBCLANG_PATH` and the `BINDGEN_EXTRA_CLANG_ARGS_<triple>` variables are set for rquickjs's
    bindgen: NDK r30's `sys/cdefs.h` refuses the unversioned target triples cargo-ndk passes.
- `scripts/test.sh` builds both APKs for x86_64 when `ANDROID_HOME` and `ANDROID_NDK_HOME` are
  set; arm64 is built by the default-ABI builds above.
- Maven Central sometimes answers 429 (the release build's lint step downloads its tool on
  first use). Run the build again after a minute.

## Run on a run.cloud emulator

No adb on run.cloud. Upload with the `runcloud` CLI (see `CLAUDE.md` for its setup) and drive
the emulator with `runcloud android ...`:

```sh
npx runcloud asset push --name pidroid-dev --json app/build/outputs/apk/release/app-release.apk
npx runcloud android create --install-asset <assetId> --json      # prints the emulator id
npx runcloud android launch-app <id> app.pidroid.dev
npx runcloud android logs <id> --tail 200
npx runcloud android delete <id>                                   # always: billed while it runs
```

Logcat tags: `Pidroid` (Kotlin), `pidroid` (Rust). A fresh install logs
`keys/secret.key format=1 kind=1` (the Keystore-wrapped data key) and
`core status=missing_key` (no provider key stored yet).

## Process start

`PidroidApp.onCreate`:

1. sets `TMPDIR` to the app's cache directory, before anything loads the library;
2. in the `:restore` process, stops there (Task 10);
3. otherwise calls `Core.init`: `DebugHooks.beforeInit` (debug: starts the mock), then
   `Native.init` on the main thread. Init opens `filesDir/pidroid/keys/secret.key` with one
   Keystore call (alias `pidroid-secrets-wrap-v1`; the first run creates the Keystore key and a
   fresh data key) and returns while the agent boots in the background.

If the Keystore key is gone but the data stays (credentials cleared), init reports `failed` with
an error naming the key file, and changes nothing. There is no migration before release: delete
the app's data and start again.

## Self-tests (debug build)

The debug APK carries in-app self-tests (`src/debug/java/app/pidroid/debug/SelfTest.kt`), started
by the deep link `pidroid-debug://selftest/<suite>` (`all` or a suite name) and reported to
logcat under the tag `PidroidTest`: `PASS <name> (<ms> ms)`, `FAIL <name>: <reason>`,
`SKIP <name>: <reason>`, `INFO <name>: <detail>`, and last
`SELFTEST DONE passed=<n> failed=<m>`. They reach the core through
`DebugNative.debugCall(op, json)` (`core/pidroid-core/src/jni/debug.rs`, `test-hooks` only), use
the dummy key `test-key` against the in-app mock, and wrap with their own Keystore alias
`pidroid-selftest-wrap`, never the app's.

```sh
scripts/emulator-selftest.sh core
```

builds the debug APK for x86_64, pushes it, creates a run.cloud emulator, launches the app, opens
the deep link, prints the `PidroidTest` lines until `SELFTEST DONE` and deletes the emulator. It
exits non-zero on any `FAIL` or after 25 minutes.

Suite `core`: `keystore_roundtrip`, `keystore_alias_missing`, `sqlite_no_load_extension`,
`storage_conformance` (33 passed), `env_conformance` (Durable's `ExecutionEnv` suite, the exec
cases the only expected failures) and `turn_against_mock`.
