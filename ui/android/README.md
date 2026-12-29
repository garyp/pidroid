# PiDroid Android app

The Android host for the Rust core (`core/pidroid-core`) and the Flutter UI (`ui/`). The core
is the app's only security boundary: Kotlin carries out what Rust decides (wake plans, the
Keystore, platform calls), and the Flutter UI reaches the core only through the
flutter_rust_bridge API (`crate::ui::api`).

Gradle root: this directory (`ui/android`, inside the Flutter project `ui/`). App module `:app`,
namespace `app.pidroid`.

## Flutter UI (plan 1c)

- `MainActivity` is a `FlutterFragmentActivity`. `Native.init` (in `PidroidApp.onCreate`)
  installs the `App` and hands it, with the core runtime's handle, to `ui::api::attach`; Dart's
  `RustLib.init()` opens the already loaded `libpidroid_core.so` and calls into that `App`. Each
  frb call runs on the core runtime. A new Flutter engine (a recreate) attaches to the same
  core; nothing in Kotlin is per engine except the `app.pidroid/host` channel.
- Plan 1c moves the 1b screen's functions into Flutter: the key field, folders, export and
  restore are in Settings (Tasks 8 and 9), and the approval notifications in `notify/`.
- Debug build only: `pidroid-debug://recreate` recreates `MainActivity` (a new engine; the core
  is initialized once per process). Rotation does not recreate it (`configChanges`).
- The frb output (`ui/lib/src/rust/**`, `core/pidroid-core/src/frb_generated.rs`) is committed.
  Regenerate it from `ui/` with `flutter_rust_bridge_codegen generate` after changing
  `crate::ui::api`; `scripts/test.sh` fails when it is stale. The codegen sees only `crate::ui`
  (`frb_hidden!` in `lib.rs`).

## Build profiles

| Build type | applicationId | Rust library | Contents |
|---|---|---|---|
| `debug` | `app.pidroid.debug` | `--release --features test-hooks`, starts the idle trusted process | adds the debug source set (`src/debug`: `DebugHooks`, `MockProvider`, the handle of the core's Rust mock model server) and the debug assets (`conformance.mjs`) |
| `release` (the **device build**) | `app.pidroid` | `--release`, no features | production code only (`src/release/.../DebugHooks.kt` is a no-op), label "PiDroid", `versionName` 2.0.0, `arm64-v8a` only unless `-Ppidroid.abis` says otherwise. Signed only with the release key (below), else unsigned; not minified |

Until the owner's release key exists, the owner tests on the Pixel with the **dev build**: the
`dev` build type (`initWith(release)`: the release build's production code, `src/release`, no
test hooks, no debug assets, Dart in release/AOT mode), which is `app.pidroid.dev`, label "PiDroid
dev", signed with the debug key. Its native libraries differ from the release's in one thing: like
the debug build's, they start the idle trusted process. Unlike the debug build, it talks to real providers. It is a
separate package from `app.pidroid`, so it never blocks the real release. Its key is the building
machine's `~/.android/debug.keystore`, so an update installs only while that keystore is the same.
`scripts/release-check.sh` rejects it (package other than `app.pidroid`, debug certificate), so it
can never pass as a release. Build it with:

```sh
cd ui/android
./gradlew :app:assembleDev        # app/build/outputs/apk/dev/app-dev.apk
```

The `dev` build never uses the release key, even when one is configured; `release` is unchanged.
`-Ppidroid.versionCode` and `-Ppidroid.abis` apply as usual. Run `flutter build apk --release
--config-only` first, as for the release build. The device build signed with a throwaway key
(`scripts/emulator-release.sh`) is for run.cloud emulators only: never install a throwaway-signed
`app.pidroid` on a phone, since the release APK could not update it (a different key) and
uninstalling wipes its data.

The debug build starts the in-app mock provider on `127.0.0.1:18080` before the core starts and
points the core at it, so it never talks to the real API. The device build talks to the real
provider; it is the owner's real-key path (paste the key in the app's key field).

## Toolchain

| Item | Version |
|---|---|
| Rust | 1.98.0 (pinned by `rust-toolchain.toml`), targets `aarch64-linux-android`, `x86_64-linux-android` |
| JDK | 17 or newer (21 used) |
| Platform | `platforms;android-37.2` (gradle/libs.versions.toml; compileSdk 37.2; targetSdk 37; minSdk 36 so it installs on run.cloud's Android 16 emulators) |
| build-tools | 37.0.0 |
| NDK | r30, `ndk;30.0.16248370` |
| cargo-ndk | 4.1.2 (mise.toml) |
| cargo-nextest | 0.9.154 (mise.toml; `scripts/test.sh` runs the Rust tests with it) |
| Gradle | 9.9.4 (wrapper committed, distribution SHA-256 pinned) |
| AGP | 9.5.3 |
| Kotlin Gradle plugin | 2.4.21 (AGP 9 built-in Kotlin; pinned from the root `build.gradle.kts`) |
| Node | the version `runtime-js` uses |
| Flutter | 3.50.1 (Dart 3.14.0), installed by mise (mise.toml; the SHA-256 is in mise.lock) |
| flutter_rust_bridge_codegen | 2.13.0 (mise.toml; cargo-expand 1.0.130 with it) |

Install the SDK and NDK with mise. `ANDROID_HOME` is yours to choose: an `ANDROID_HOME` already in your environment
wins; when it is unset, mise uses the directory its `android-sdk` plugin installs into (mise.toml `[env]`). Nothing in
the repository names a path. `ANDROID_NDK_HOME` defaults to `$ANDROID_HOME/ndk/30.0.16248370` (scripts/android-env.sh).

```sh
rustup target add aarch64-linux-android x86_64-linux-android
mise install                    # Flutter, frb codegen, cargo tools, and the Android command-line tools (mise.toml)
# optional: export ANDROID_HOME=$HOME/Android/Sdk    # your own SDK location; otherwise mise's is used
mise run setup-android          # licenses, platform-tools and the platform, build-tools and NDK in gradle/libs.versions.toml
mise run setup-flutter          # Flutter's Android SDK config and ui/android/local.properties
# Run the tools through mise: `mise exec -- scripts/test.sh`, or `eval "$(mise activate bash)"` in your shell.
```

`setup-android` can be re-run; it installs only what is missing. The SDK versions live in
`gradle/libs.versions.toml`, which the build, `setup-android` and the release scripts all read. Without mise, install Google's command-line tools,
point `ANDROID_HOME` at the SDK and run
`sdkmanager --licenses` and `sdkmanager "platform-tools" "platforms;android-37.2" "build-tools;37.0.0" "ndk;30.0.16248370"`.

The Google `android` CLI (`android sdk install ndk/30.0.16248370 platforms/android-37.2`) installs the same packages, but
it unpacks the NDK zip without its symlinks: `toolchains/llvm/prebuilt/linux-x86_64/bin/clang` is then an 8-byte text file
and the first C compile fails with "Exec format error". Use `sdkmanager` as above, or turn each such file back into a
symlink to the name it holds.

### The Anytype bridge client

The app depends on `io.anytype.apibridge:api-bridge-client:0.50.7`, the client library of the Anytype bridge
(`garyp/anytype-kotlin`; license: Any Source Available License 1.0, approved by the owner on 2026-12-08), from GitHub
Packages (`maven.pkg.github.com/garyp/anytype-kotlin`, `ui/android/settings.gradle.kts`). GitHub Packages needs a token
with `read:packages` even to download: put `gpr.user` and `gpr.key` in `~/.gradle/gradle.properties`, or set
`GITHUB_TOKEN` (CI does). In a cloud session the proxy injects the credential. Nothing from Anytype is committed here.

The AAR holds no license file, so the About page's notices take the text from `scripts/notices/`.

## Build

```sh
# ANDROID_HOME: your SDK (see Toolchain). ANDROID_NDK_HOME is optional: Gradle passes its NDK.
(cd ui && flutter pub get)        # first: the Flutter plugin loader reads its output
(cd ui && flutter build apk --release --config-only)  # release only: see below
cd ui/android
./gradlew :app:assembleDebug :app:assembleRelease             # debug: arm64-v8a and x86_64; release: arm64-v8a
./gradlew -Ppidroid.abis=x86_64 -Ptarget-platform=android-x64 :app:assembleRelease  # the emulator's ABI
```

- APKs: `app/build/outputs/apk/debug/app-debug.apk`, and `app/build/outputs/apk/release/`
  `app-release.apk` when the release key is configured, else `app-release-unsigned.apk`.
- **Release signing (W2).** `signingConfigs.release` reads `PIDROID_KEYSTORE`,
  `PIDROID_KEYSTORE_PASSWORD`, `PIDROID_KEY_ALIAS` and `PIDROID_KEY_PASSWORD` from the
  environment, else `storeFile`, `storePassword`, `keyAlias` and `keyPassword` from
  `ui/android/keystore.properties` (ignored by git, like `*.jks` and `*.keystore` under
  `ui/android`). Neither: the release APK is unsigned, never signed with the debug key. A partial
  set fails the build. Signature schemes v2 and v3 only (minSdk 36). The release key is the
  owner's, kept on the owner's machine (with an offline backup) and in the GitHub Actions environment
  `release` (`.github/workflows/release.yml` builds every release); cloud sessions build unsigned APKs or
  re-sign them with throwaway keys (`scripts/emulator-release.sh`).
- **Versions.** `versionName` (2.0.0) is drafted as the release `v<versionName>` when a change to it reaches `main`
  (publishing the draft creates the tag);
  `versionCode` is derived from it, major * 10000 + minor * 100 + patch (2.0.0 is 20000), unless
  `-Ppidroid.versionCode` sets it.
- **Release checks.** `scripts/release-check.sh [--abi <abi>] <release.apk>`
  checks the merged manifest (package, debuggable, debug components, the two exported
  components, the Anytype `<queries>` entry), the libraries (ABI, test hooks, sign-in identity,
  stripped) and the certificate, and prints the APK's SHA-256. `scripts/test.sh` runs it on its x86_64 build; the release
  workflow runs it on the exact arm64 file it publishes (`docs/release/checklist.md`).
- `flutter pub get` writes `GeneratedPluginRegistrant` with the dev-dependency plugin
  `integration_test`, which release builds leave off the classpath, so a release build after it
  fails to compile. `flutter build apk --release --config-only` rewrites it without (and builds
  nothing); `pub get` puts it back for the `ui` test build. `gradle.properties` states AGP 9's
  defaults `android.builtInKotlin=true` and `android.newDsl=true` so that this command's Flutter
  migrators add no opt-outs.
- The Gradle tasks `buildRustDebug`, `buildRustDev` and `buildRustRelease` run
  `scripts/build-android-libs.sh <outDir> <abis> [test-hooks] [trusted-process]` (the debug and
  dev tasks pass `trusted-process`), and the variant picks the output
  up as generated `jniLibs` (AGP places it under `app/build/generated/jniLibs/<task>/`). Nothing
  generated is committed.
- The script builds PiDroid's JS as source (`runtime-js`: `npm ci` only if `node_modules` is
  missing, then `npm run build` and `npm run build:conformance`; the core embeds `dist/base` as
  `base.tar.gz`, not a bundle), prefills the bytecode cache on the host (`pidroid-prefill`, which
  builds that base as the phone does and writes `runtime-js/dist/base-cache`, packed into the same
  archive; the phone seeds it into its cache so a fresh install's first boot is a hit) and then
  runs `cargo ndk ... build --release -p pidroid-core` from `core/`. On the phone, Rolldown runs
  in the isolated converter process (`libpidroid_convert.so`) and bundles the base plus the active
  overlay of edits; the runtime child compiles the result to QuickJS bytecode and the core caches it
  (`runtime-js/src/derived.ts` describes the registry that Rust reads from each build). The prefill
  step runs that same build on the host so the first start is a cache hit. Notes on the cargo step:
  - from `core/`, so `core/.cargo/config.toml` applies (SQLite without `load_extension`);
    cargo-ndk 4.1.2 ignores `--manifest-path`;
  - `LIBCLANG_PATH` and the `BINDGEN_EXTRA_CLANG_ARGS_<triple>` variables are set for rquickjs's
    bindgen: NDK r30's `sys/cdefs.h` refuses the unversioned target triples cargo-ndk passes.
- `scripts/test.sh` builds both APKs for x86_64 when `ANDROID_HOME` and `ANDROID_NDK_HOME` are
  set; arm64 is built by the default-ABI builds above.
- Maven Central sometimes answers 429 (the release build's lint step downloads its tool on
  first use). Run the build again after a minute.

## Run on a run.cloud emulator

No adb on run.cloud. Upload with the `runcloud` CLI (see `AGENTS.md` for its setup) and drive
the emulator with `runcloud android ...`:

```sh
npx runcloud asset push --name pidroid-debug --json app/build/outputs/apk/debug/app-debug.apk
npx runcloud android create --install-asset <assetId> --json      # prints the emulator id
npx runcloud android launch-app <id> app.pidroid.debug
npx runcloud android logs <id> --tail 200
npx runcloud android delete <id>                                   # always: billed while it runs
```

A signed device build runs on an emulator only through `scripts/emulator-release.sh`, the upgrade
test from the last release (re-signed with a throwaway key).

Logcat tags: `Pidroid` (Kotlin), `pidroid` (Rust), `flutter` (Dart; lines start `PidroidUi `).
A fresh install logs `keys/secret.key format=1 kind=1` (the Keystore-wrapped data key) and
`core status=running` (the runtime starts with no provider key); the debug build also logs
`PidroidUi status=running` (the release build's Dart logs no status).

## Process start

`PidroidApp.onCreate`:

1. sets `TMPDIR` to the app's cache directory, before anything loads the library;
2. in the `:restore` process, stops there (Task 10);
3. otherwise calls `Core.init`: `AskNotifier.register` (the foreground/background
   observer for the notifications of what waits), `DebugHooks.beforeInit` (debug: starts the mock), the
   user-Stop check (`UserStop.checkAtStart`, below), then `Native.init` on the main thread. Init opens `filesDir/pidroid/keys/secret.key` with one
   Keystore call (alias `pidroid-secrets-wrap-v1`; the first run creates the Keystore key and a
   fresh data key) and returns while the agent boots in the background.

If the Keystore key is gone but the data stays (credentials cleared), init reports `failed` with
an error naming the key file, and changes nothing. Delete the app's data and start again.

## Lifecycle (spec §7.1)

Rust decides, Kotlin carries out. `App` (`core/pidroid-core/src/app.rs`) computes a wake plan
(`waker.rs`) on every change of the agent's wake state and every 30 s while the service runs, and
calls `HostBridge.applyWake(service, wakelockMs, alarmAtMs)` (-1 = none), which is
`lifecycle/Waker.apply`:

- **Service:** `AgentService`, `foregroundServiceType="specialUse"`, a low-importance
  notification on channel `agent`, `START_NOT_STICKY`. Running while a task is active, or a sleep
  is due within 2 minutes (`GRACE_MS`). A start outside a background-start exemption
  (`ForegroundServiceStartNotAllowedException`) is logged; the alarm stays armed and the next
  alarm starts it.
- **Wakelock:** one `PARTIAL_WAKE_LOCK` `pidroid:agent`, not reference-counted, acquired for at
  most 10 minutes per plan (each plan renews it).
- **Alarm:** one `setExactAndAllowWhileIdle(RTC_WAKEUP)` alarm (one `PendingIntent`), ~60 s ahead
  while work runs (the heartbeat: it fires only if the process died) or at the next due sleep.
  Cancel is `AlarmManager.cancel(pi)` plus `pi.cancel()`. Its time is kept in prefs `waker`.
- **`PlatformReceiver`:** the alarm holds the wakelock for at most 60 s (`Waker.holdForAlarm`;
  Rust applies no plan, so no wakelock, until the boot it starts settles), starts `AgentService`
  (inside the alarm's start window) and calls `Native.alarm()`; the first plan renews or
  releases the wakelock and stops the service if nothing is due. Without a core (`Core.ready`
  false: the key file could not be opened) the alarm turns the service, wakelock and alarm off
  instead and starts nothing; the work waits until the app is opened. `BOOT_COMPLETED` and
  `MY_PACKAGE_REPLACED` only re-arm the stored alarm. No time-zone broadcast: Rust asks bionic's
  `localtime_r` on every call.
- **Boot backstop:** until a boot settles (its first resume has finished), Rust applies no plan
  that would stop anything; it only calls `HostBridge.backstopAlarm(at)` (`Waker.backstop`),
  which keeps an alarm armed ~60 s ahead (or a sooner one already armed), so a crash during the
  boot is still recovered. Boots that never settle back off: prefs `waker` `backstopStreak`
  counts them in a row (reset by the first applied plan), and the delay doubles per earlier one,
  at most hourly.
- **User Stop:** at every process start `UserStop.checkAtStart` reads this process's
  `ApplicationStartInfo` (`getHistoricalProcessStartReasons`, matched by pid) and the newest
  `getHistoricalProcessExitReasons`. Either signal pauses the agent: `wasForceStopped()` (API 35,
  the documented "first launch since a force stop" signal), or a new `REASON_USER_REQUESTED` (Task
  Manager "Stop", force stop), except one with the description `remove task` (a swipe from Recents,
  which is not a Stop). Paused means plan off: nothing runs or is armed until the app is opened
  (`MainActivity.onResume` calls `UserStop.clear`, then `Native.appOpened`).

### Owner's Pixel checklist (needs adb; the emulator cannot show these)

1. **Device build boots (arm64 bytecode):** install the device build, open it and paste a key:
   `adb logcat -s Pidroid pidroid` shows `core status=running` (the arm64 library and its
   embedded bytecode load; the emulator only ever runs x86_64).
2. **Doze:** start a long task, `adb shell dumpsys deviceidle force-idle`, then kill the process:
   `adb shell kill <pid>` as root (`adb root`; the pid from `adb shell pidof app.pidroid`),
   or `adb shell am crash app.pidroid` (`am kill` does not kill a process with a foreground
   service). The heartbeat alarm still fires (allow-while-idle alarms are rate-limited in Doze,
   ~9 min), the alarm receiver holds the wakelock until the boot settles (`adb shell dumpsys
   power | grep pidroid:agent` shows it), and the task finishes. Record the recovery time.
   `adb shell dumpsys deviceidle unforce` after.
3. **Task Manager Stop, then an alarm:** while the agent works (heartbeat alarm armed), stop
   PiDroid from the notification shade's active-apps list. The next process start (another
   alarm, or a reboot) must log `user stop: the agent stays paused` and arm nothing; the agent
   stays paused until the app is opened, which resumes the work. Compare
   `adb shell dumpsys activity exit-info app.pidroid` with run.cloud's stop, which
   `scripts/emulator-selftest.sh --after-terminate <suite>` logged as
   `last exit: reason=10 [FORCE STOP] ...` (`REASON_USER_REQUESTED`, see Self-tests).
   Also record what that Stop sets for `ApplicationStartInfo.wasForceStopped()` on API 36: the
   debug build logs `start after force stop: <true|false>` (tag `PidroidTest`) at each
   self-test run start, so open `pidroid-debug://selftest/<suite>` after the Stop; run.cloud
   has only shown `false` (no Stop there without adb).
4. **Boot:** with a sleep due in more than 2 minutes, note the alarm in
   `adb shell dumpsys alarm | grep -A3 app.pidroid`, run `adb reboot`, unlock, and check
   the same command lists the alarm again at the same time (a real `BOOT_COMPLETED`, which the
   emulator self-test only simulates), and that it fires.
5. **Notification:** `POST_NOTIFICATIONS` is granted (Settings, or
   `adb shell pm grant app.pidroid android.permission.POST_NOTIFICATIONS`); without it the
   service still runs but its notification is hidden. Check the low-importance "agent is working"
   entry appears only while work runs.
6. **Picked folder:** in the device build, "Pick folder" a real folder on device storage (say
   Download/pidroid-test with a file in it). It is listed as `/shared/<name>`; check
   `adb shell dumpsys activity permissions | grep -A3 app.pidroid` shows the persisted
   grant, and that it survives a reboot. "Forget" releases it (gone from that list).
7. **Export and restore:** in the device build, type a backup passphrase, "Export…" to a file in
   Download, change something (say, send a turn), then "Restore…" that file: check the restore
   screen lists the databases and grants, "Replace ticked parts" brings the app back with the old
   data and the provider key still set.
8. **Real-key turn:** on the device build, paste a real provider key in the key field and send a
   turn; it is answered (no real key is used anywhere else, tests included).
9. **StrongBox:** on a fresh install of the device build, `adb logcat -s Pidroid | grep keystore`
   shows `keystore: created pidroid-secrets-wrap-v1 in StrongBox` (a Pixel has it), not
   `without StrongBox (TEE)`, and `keys/secret.key format=1 kind=1`.
10. **Boot medians:** install the debug build, open it once, then
    `adb shell am start -a android.intent.action.VIEW -d pidroid-debug://selftest/perf` and
    `adb logcat -s PidroidTest`: the `INFO boot_source` and `INFO boot_bytecode` lines give 5
    boots each and their median. Add them to `docs/perf/2026-11-26-phase1b-boot.md` (the Pixel
    row).
11. **Recents swipe while idle:** with a sleep due in more than 2 minutes (alarm armed, no
    service), swipe PiDroid away from Recents. `adb shell dumpsys activity exit-info
    app.pidroid` shows `REASON_USER_REQUESTED` with `remove task` (or no new record); when
    the alarm fires, the next process start must not log `user stop`, and the agent resumes.
12. **Init time:** cold-start the device build a few times; `adb logcat -s Pidroid | grep
    'core init:'` gives `Native.init`'s time (the Keystore unwrap included), once per process.
    Record it next to the boot medians.
13. **Rotate during a restore:** on the restore screen (item 7), tap "Replace ticked parts" and
    rotate the device while it runs. The screen stays busy (buttons disabled, Back ignored),
    no second restore starts, and the restore finishes and brings the app back. The summary
    and "Replace ticked parts" sit inside the trusted frame (accent border, lock badge,
    "PiDroid asks").

### Owner's Pixel checklist, Flutter shell (plan 1c)

Items 7 and 8 above now run through the Flutter Settings and composer. No device run was
possible for any of these; the emulator UI test (`scripts/emulator-selftest.sh ui`) covers only
what is listed under Self-tests.

**The `ui` test build on the Pixel (C16).** Nothing in the device build pins a surface in 1c,
so Home with surfaces is set up with the debug `ui` test build, whose `render_ui_inline_and_pin`
pins a surface from the chat (the Home fixture define `PIDROID_HELLO_SURFACE` went with
`home_shows_pinned_surface`, journey audit 2026-12-07). Build it for arm64 from `ui/android`
(after `(cd ui && flutter pub get)`):

```sh
./gradlew -Ppidroid.abis=arm64-v8a -Ptarget=integration_test/app_test.dart :app:assembleDebug
adb install -r app/build/outputs/apk/debug/app-debug.apk
adb logcat -s flutter | grep PidroidTest
```

14. **Home cold start (spec §4: 1 s):** on the device build, cold-start the app five times
    (`adb shell am force-stop app.pidroid`, then `adb shell am start -n
    app.pidroid/app.pidroid.MainActivity`) and read `adb logcat -s flutter | grep
    home_ms=` (the first line after each launch). Do it **empty**, then **with three
    surfaces**: cold-start the `ui` test build (above) three times (`am force-stop
    app.pidroid.debug` between) so Home holds three pins, export from it (Settings → Backup), restore that backup on
    `app.pidroid` (this also exercises the digest-bound restore: the restore screen's
    preview must match the archive it restores), and repeat the five launches. Add both rows
    to `docs/perf/2026-11-26-phase1c-home.md`.
15. **Home renders without the network:** pin `ui/test/fixtures/surfaces/beacon.json` and a
    Markdown surface with a remote image (the beacon fixtures of `catalog_test`/
    `safe_markdown_test`) in the `ui` test build, and watch the network while Home shows them
    (`adb shell dumpsys netstats detail | grep app.pidroid` before and after, or a proxy):
    no request; each image shows its placeholder with the alt text.
16. **A broken surface in a release build:** a surface that throws while it builds shows
    "This surface can't be shown" with **Remove** in its own tile (release `ErrorWidget`
    behaviour differs from debug), and the rest of Home renders.
17. **Look:** Home, Chat, the approval card and the Inbox match the goldens in `ui/test/goldens`
    on a real screen (light and dark); the NavigationBar's Inbox badge counts pending
    approvals; with the keyboard open the composer sits above it (`adjustResize` insets) and
    the NavigationBar does not cover it.
18. **Init failure text:** remove the app's Keystore key but keep its data:
    `adb uninstall -k app.pidroid`, then reinstall the same APK (`adb install`). Chat shows
    `PiDroid: failed` with the init failure reason from Rust (the real frb `UiError`).
19. **Folders:** Settings → Folders → **Add folder** a real folder: it lists as
    `/shared/<name>`; the agent can read in it without asking, a write in it asks, listing
    `/shared` itself asks, and **Forget** removes the tree and its grants (Permissions no longer
    lists them). Cancel the folder picker, the save picker and the restore picker once each:
    nothing happens and no error is shown.
20. **Export:** Settings → Backup → **Export…** to Downloads: the file is non-empty; a passphrase
    mismatch is refused; with the agent not running (no key yet) the message is "PiDroid is
    not running. Open it and try again."; then **Restore…** that file with the digest check
    (the preview is bound to the archive it restores): confirm → picker → the app closes →
    `RestoreActivity` in `:restore` (`adb shell ps -A | grep pidroid`) → the app comes back with
    the restored data.
21. **Process death during a picker** (Developer options → **Don't keep activities**):
    during the save picker, the app reopens on the passphrase prompt for that target and the
    export succeeds (this also checks that the activity-result URI grant still works in the
    new process, which the export relies on; it takes no persistable grant); during the folder
    or the restore picker, the pick is dropped and no restore starts.
22. **Intent routes:** `adb shell am start -n app.pidroid/app.pidroid.MainActivity --es
    app.pidroid.route export:content://x`, cold (after force-stop) and warm, must **not** open
    the passphrase prompt; `--es app.pidroid.route inbox` opens the Inbox.
23. **Screenshots allowed (owner, 2026-12-03):** no screen sets `FLAG_SECURE`. Screenshots and
    Recents thumbnails of every screen, the key page, the passphrase dialog and `RestoreActivity`
    included, show the screen; the key and passphrase fields show only dots (obscured text).
24. **`POST_NOTIFICATIONS`:** on a fresh install the first run shows the permission dialog
    (Android stops asking after two refusals).
25. **Approval notifications:** with the app in the background, start a turn that needs an
    approval (on the debug build: send `pidroid-tool-write please`, then press Home):
    - one notification "PiDroid asks: write" with **Allow once** and **Deny**; tapping it
      opens the Inbox;
    - on a locked device (a PIN or pattern set), **Allow once** and **Deny** show the real
      unlock prompt before they answer; an answer fired while locked without that prompt (for
      example from a notification listener) is refused and the notification stays;
    - the lock screen shows only "PiDroid needs your approval", no tool name or text;
    - the action's real `PendingIntent` reaches `ApprovalReceiver` end to end (the tool runs
      once, the notification goes away), also when the process was dead
      (`adb shell am kill app.pidroid` after the notification is posted; the receiver
      waits up to 8 s for the core);
    - re-posts after going to the background again, or of a swiped notification, are silent
      (no second sound or vibration);
    - with more than five approvals pending, only the oldest five have a notification each and
      one more reads "N more approvals waiting" (no actions); tapping it opens the Inbox.
26. **Real-key turn from the Flutter composer:** on the device build, Settings → Provider key,
    paste a real key, then send a turn from the composer: Chat streams the answer.
27. **Text selection on agent text (accepted residual, 1c):** selecting agent-seeded text (a
    surface's TextField, chat text) offers the system toolbar's Share and process-text
    actions, which hand the text to another app. Note it; it is accepted for 1c.

### Owner's Pixel checklist, built-ins (plan 1d)

The emulator covers what Self-tests lists (`all` and `ui`). Share-in (sharing into PiDroid from
another app) is deferred to after v1 by the owner, so nothing here tests it. On the device
build unless it says otherwise:

28. **`share` from a turn:** ask for a file or text to be shared (a real-key turn, or the debug
    build's device sources, driven by the `ui` journeys). With the app in front, **Allow** on the approval card opens the system
    chooser at once. With the device locked, answer the approval from its lock-screen
    notification: no chooser starts in the background; one notification (channel
    `agent_messages`) is posted instead, and tapping it after unlocking opens the chooser.
29. **Agent notifications:** a turn that calls `notify` posts on `agent_messages` with the
    sub-text `From the agent`; tapping it opens Chat on that conversation (also from a cold start
    and with another conversation open).
30. **Approval summary after a swipe:** with more than five approvals pending, swipe away the
    "N more approvals waiting" notification; when it is posted again it makes no sound or
    vibration (the `notify` suite checks the flag; this checks what the device does).
31. **Composer across Settings:** type text in the composer, open Settings (the composer
    hides), go back to Chat: the text is still there.
32. **RTL:** with the system language Arabic or Hebrew (Settings → System → Languages), check
    the trusted chrome is mirrored and readable: the trusted frame (accent border, lock badge,
    "PiDroid asks"), the Inbox, an approval card (`pidroid-tool-write please` on the debug
    build) and a link card (a surface `openUrl`, or `open_url` from a real-key turn: the exact
    URI shows left to right in full). App text stays English.
33. **Attachments and HEIC:** attach a 12 MP camera photo (JPEG) from the composer; a real-key
    turn describes it. Then attach a HEIC photo (the camera's HEIC setting, or any `.heic`
    file) and, if the phone has one, an AVIF: each converts (the platform's media service
    decodes it, `MediaMetadataRetriever`; owner 2026-11-28) and a real-key turn describes it.
    Record the `PidroidConvert` `platform decode:` line (decode and JPEG times) and the `op`
    line, and that nothing crashes. On the emulator a single-image AVIF above about 2000 px a
    side gets no bitmap from the AV1 decoder (plan Task 11 as-built note): record whether a
    full-size AVIF photo converts on the phone. Also attach a 50 MP HEIC (e.g. Samsung 50 MP
    mode): it converts within the deadline; record its `platform decode:` line.
34. **Measurements (record in `docs/perf/`):**
    - **JS boot:** repeat item 10 on this build (the 1d runtime bundle is about 3.7 MB; the run.cloud
      emulator's numbers are in plan 1d-R9). Also record the `boot_bytecode_preinstalled` line and
      each line's `phases:` split (`resources` is the first-start `/resources` unpack, which an
      ordinary restart skips). **Pass:** record the `boot_bytecode_preinstalled` median (the
      ordinary restart) against the 300 ms guideline (OD-18): at most 300 ms passes; over it,
      the owner decides (a narrow miss is theirs to accept), with the phase split showing where
      the time goes.
    - **Converter, HTML:** on the debug build, `adb shell am start -a
      android.intent.action.VIEW -d pidroid-debug://selftest/html` and `adb logcat -s PidroidTest
      PidroidConvert`: `html_latency_and_size` gives cold and warm times for the 8 KiB page and
      the 1 MiB and 4 MiB articles, and each `op` line the isolated process's peak RSS (`VmHWM`).
      **Pass:** the 4 MiB article converts (no `too complex`, no app crash), with its `VmHWM`
      recorded next to the run.cloud emulator's ~560 MB (Task 18: 559–570 MB) and the device's
      RAM; a conversion the low-memory killer ends, or a `VmHWM` far above ~560 MB, goes to the
      owner (owner option a: no memory cap of our own).
    - **Converter, photos:** the same with `selftest/images`: `image_50mp_latency` gives cold and
      warm times for a 50 MP JPEG. For a real 12 MP photo, attach one on the device build (item
      33) and read its `PidroidConvert` `op` line (time and `VmHWM`), cold (first after a start)
      and warm.
    - **`render_ui` parse:** `selftest/perf` and `adb logcat -s PidroidTest`: the
      `render_ui_32k` line times `render_ui`'s parse of a 32 KiB component-dense input (its
      `MAX_UI_INPUT`, about 1,400 `Text` components) and of 16 KiB. **Pass:** the 32 KiB case
      has no `error` and its `js=` time is under 1,000 ms (half the runtime's 2 s CPU slice;
      the emulator's 32 KiB figure is in plan 1d-R9); over it, the owner decides.
      The `render_history` line times `render_ui` with earlier renders in its conversation (its
      canvas rebuild from 0 to 8 renders of about 64 KiB of dense components, then the 32 KiB
      parse). **Pass:** no `error`, and `rebuild=` about 1,000 ms or less on the 2-render line
      (128 KiB, today's `RENDER_HISTORY_BYTES`); over it, lower that cap to the largest line
      that stays under. The emulator (run.cloud API 36, 2026-12-03): rebuild 447 ms for 1
      render, 943 ms for 2, 1,881 ms for 4 and 3,811 ms for 8; the 32 KiB parse 727 to 801 ms
      (which is why the cap went from 256 KiB to 128 KiB).
35. **Extensions (plan 2a):** draft, propose, install and run an extension, then roll it back.
    Ask the agent to copy `/resources/examples/extensions/ask-before-sharing` to
    `/workspace/ext-drafts/ask-before-sharing` and propose it; the install card appears in Inbox
    with its capabilities; **Install**, then ask it to share a file (the approval card and the
    system chooser); in Settings → Extensions, turn it off and on, and roll back.
36. **Extension tests (plan 2b):** `selftest/core` on the Pixel; read `ext_tests_ms` (**Pass:**
    under 10,000 ms). Then propose the example from the agent (item 35) and check that the card
    says `passed: 2 tests in …`.
37. **Codemode (plan 2c):** `selftest/core` and `selftest/lifecycle` on the Pixel. Read
    `codemode_spawn_ms` (cold spawn of an isolated child to `started`, median of 10; **Pass:**
    under 500 ms) and `codemode_reference_ms` with `codemode_stop_ms` (the 16 MiB parse, filter
    and stringify, and the time from `stop` to the child gone; **Pass:** the reference times 5
    is under `CODEMODE_COMPUTE_MS`, and stop under 500 ms). `codemode_child_isolated`,
    `codemode_spin_responsive` and `codemode_kill_replay` pass. Then ask the agent for a script
    that writes a file and check the card shows under the script's `Run script` row.
38. **Runtime split (Phase 4, M5):** `selftest/splitprobe` on the Pixel (about 12 minutes).
    Record the Pixel's Android version first (`adb shell getprop ro.build.version.release` and
    `ro.build.version.sdk`): the child's extra adj point is Android 16 behaviour (see the perf
    file), so an older Pixel may show the child equal to the main. `runtime_child_importance`
    presses Home through the run's driver, so on the Pixel press Home by hand within 30 s of
    `DRIVE … home` (the test waits 30 s for it), and skip the `memwarn` drive. Once it has logged
    its first `sample` line, run `adb shell dumpsys deviceidle force-idle`, wait 10 minutes while
    it runs, then `adb shell dumpsys deviceidle unforce`. **Pass:** the child lives (no `child
    killed after <m> min`, the same pid at every `sample`) and its adj is at most
    `max(main + 1, 100)` (the ruling in the perf file). Record the Android version, the `adj_series` lines (main,
    child, important, control) and the `strict` line in `docs/perf/2026-12-07-phase4-split.md`.
    Then (Task 11) run `selftest/perf` on the Pixel (about 15 minutes; leave the screen on) and
    `selftest/splitlifecycle`. Copy the `turn_times` lines `M1` to `M7` into the perf file's Pixel
    table. **Pass:** `splitlifecycle` passes, and `M2 T delay p50` and `M2 T delay p95` are each
    at most 16 ms added (a miss counts only when both miss), and `M7 T first token` at most 50 ms
    added (100 after batching). The emulator's go is provisional until this run; a miss goes to
    the owner with the numbers (Decision 9).
39. **Class D on the Pixel (Phase 4b Task 1, Decision 20; after the release, like item 40).** On the
    release APK (item 40's, once the real key exists; until then the debug build, whose extra
    exported test components are expected):
    - **Components:** list them with `adb shell dumpsys package app.pidroid | sed -n '/Activity
      Resolver Table/,/Key Set Manager/p'`, then `adb shell am start -n app.pidroid/<class>` (and
      `am startservice`, `am broadcast -n`, `content query --uri content://app.pidroid.files/...`)
      against every activity, service, receiver and provider in the merged manifest. **Pass:**
      only `.MainActivity` and `.signin.SignInReturnActivity` start; every other one answers
      `Permission Denial` or `not exported`.
    - **Squatted port:** `adb shell toybox nc -l -p 1455` (keep it running), then start Sign in
      with ChatGPT (a build that lists it). **Pass:** the sign-in fails closed with the port
      Copy, and no browser opens on a page that `nc` would answer.
    - **Crafted return:** `adb shell am start -a android.intent.action.VIEW -d
      'pidroid://sign-in-done?code=x&state=y'` with and without a sign-in in progress. **Pass:**
      nothing is signed in, no credential is stored, and only MainActivity comes forward.
    - **Task hijack (G20):** `adb shell dumpsys activity activities | grep -E 'taskAffinity|
      app.pidroid'` while the app and a sign-in browser are open. **Pass:** both exported
      activities sit in PiDroid's own task (affinity `app.pidroid`); `ClassDStaticTest` pins the
      manifest values (no `taskAffinity`, MainActivity `singleTop`).
39a. **Overlay shield (Phase 4, W3 C3):** on the Pixel, install any overlay app that holds
    `SYSTEM_ALERT_WINDOW` (a screen-dimmer or floating-bubble app) and grant it "Display over
    other apps". With an approval card in the Inbox, have the overlay cover the card partly, then
    fully, and tap the card's buttons through it each time; repeat on Settings → MCP servers →
    a server's page, Settings → Budgets and Settings → Permissions. **Pass:** the tap is dropped
    while the card or page shows, and the overlay is hidden meanwhile
    (`filterTouchesWhenObscured`, `setHideOverlayWindows`); after leaving the card or page, the
    overlay shows again.
40. **The owner-signed release (Phase 4b Task 1; after the release, `docs/release/checklist.md`
    section 4; only when something specific needs it).** Download the APK from the GitHub Release (built and checked by
    `.github/workflows/release.yml`; `docs/release/checklist.md`), install it on the Pixel over the
    installed `app.pidroid` with `adb install -r`, which keeps the app's data, and smoke-test: Home
    shows, one real-key turn answers, and one approval card is answered. **Pass:** all three. If the emulator update test could not
    run on either install path (F1 "D"), this item also runs the update test, and it is
    release-blocking (ask the owner on the
    draft, checklist section 3): install a build of the next `versionCode` with `adb install -r` and check
    the conversation, a saved key and a grant are still there.

    Do not uninstall first. Uninstall `app.pidroid` only if `adb` refuses the install with
    `INSTALL_FAILED_UPDATE_INCOMPATIBLE`: the installed app is signed with another key.
    **Uninstalling deletes all the app's data**, so export a backup first (Settings → Backup →
    **Export…**, ticking the box for saved keys to keep them), then restore it in the installed
    release. A dev build (`app.pidroid.dev`) is a separate package and can stay.

## Attachments

The composer's attach button opens the photo picker (`PickMultipleVisualMedia`, up to 8) or the
document picker (`OpenMultipleDocuments`). `Attachments` copies each picked file byte for byte
into `cacheDir/attachments-staging/`, and Rust imports it into `/inbox/attachments/`. Nothing is
decoded by the app's code: images are prepared for the model when the message is sent, in the
isolated converter process (`convert.ConvertService`). HEIF/HEIC and AVIF, which the converter
cannot read and whose platform decoder cannot run in an isolated process, are first decoded by
the platform's media service (`convert.PlatformImages`, `MediaMetadataRetriever`: the parse and
decode run in the media server and codec processes), and their pixels go to the converter as a
JPEG.

**Share-in from other apps (ACTION_SEND) is deferred to after v1 by the owner (2026-11-28).**

## `/shared` (spec §7.4)

"Pick folder" (`ACTION_OPEN_DOCUMENT_TREE`) registers the tree in `shared/SafTrees` (prefs `saf`,
name to tree URI; the name is the display name with characters outside `[A-Za-z0-9._ -]` made
`_`, made unique with `-2`, …), persists the URI permission, and calls `Native.addSharedTree(name)` (Rust decides
freshness: a name without its read grant first loses any `/shared` grant left at or below it),
which mints the `always` read grant on `/shared/<name>` in Rust. "Forget" calls
`Native.forgetSharedTree` (revokes every `/shared` grant at or below the tree) and then unregisters
it. Both need a running agent; otherwise the screen says to open the app with a key first.
Every `/shared` operation is authorized in Rust before `HostBridge.safCall` reaches
`shared/SafFs`, which walks the tree by exact display names (two children with one name are
`invalid: ambiguous name`; a vanished document is `not_found`).

## Export and restore (spec §7.4)

"Export…" takes the passphrase from its field, asks where to save (`ACTION_CREATE_DOCUMENT`),
exports with `Native.exportTo` (`App::export`; the agent must run) to `cacheDir/export.age`,
copies that into the document and deletes it. The `keys/` directory is never exported; the
credentials in it go into the archive only when the user ticks the box.

"Restore…" (`ACTION_OPEN_DOCUMENT`) copies the picked archive to `cacheDir/restore.age` and calls
`restore/Restore.begin`: `Native.shutdown()` (`App::shutdown`, bounded by the 15 s close
timeout; it applies the all-off plan), start `RestoreActivity`, kill the process. Restore runs
only there (O12): `RestoreActivity` is not exported and runs in the `:restore` process, whose
`PidroidApp` never inits the core. It asks for the passphrase, shows `Native.inspectArchive`
(what the backup holds, part by part, each with a tick; never a `fs:/shared` grant: the picked trees and their URI
permissions are this install's, so the user picks them again; the 1c trusted card's data), and on "Replace ticked
parts" calls `Native.restore` with the ticked parts, deletes the copy, relaunches `MainActivity` and exits. The keys
on the device are never replaced; the backup's are added when the Keys part is ticked. Both are free functions (no `App`). `inspect_archive` stages in a private 0700
directory under `TMPDIR`, which `PidroidApp` sets to `cacheDir` in both processes. The data dir
lock is the only guard: an alarm that starts the main process meanwhile makes the restore fail
`Locked`, and the main process reports `Failed` until the next `app_opened`.

## Self-tests (debug build)

The debug APK carries in-app self-tests (`src/debug/java/app/pidroid/debug/SelfTest.kt`), started
by the deep link `pidroid-debug://selftest/<suite>` (`all` or a suite name) and reported to
logcat under the tag `PidroidTest`: `PASS <name> (<ms> ms)`, `FAIL <name>: <reason>`,
`SKIP <name>: <reason>`, `INFO <name>: <detail>`, and last
`SELFTEST DONE passed=<n> failed=<m> expected=<k>` (`<k>`: the suite's test count). They reach the core through
`DebugNative.debugCall(op, json)` (`core/pidroid-core/src/jni/debug.rs`, `test-hooks` only), use
the dummy key `test-key` against the in-app mock, and wrap with their own Keystore alias
`pidroid-selftest-wrap`, never the app's.

```sh
scripts/emulator-selftest.sh core
```

builds the debug APK for x86_64, pushes it, creates a run.cloud emulator, launches the app, opens
the deep link, prints the `PidroidTest` lines until `SELFTEST DONE` and deletes the emulator. It
exits non-zero on any `FAIL`, on a `DONE` line whose passed + failed is not its expected count
(a test lost across a resume), on a crash of the app, or 25 minutes after the launch. The
self-test activity keeps the `BROWSABLE` category: `runcloud android open-url` finds no app
without it. Every run starts by logging the app's newest exit record,
`last exit: reason=<n> <description>`; `scripts/emulator-selftest.sh --after-terminate <suite>`
runs `terminate-app` and `launch-app` first, to record what a terminate leaves. Recorded on
the emulator (API 36, 2026-11-26): `last exit: reason=10 [FORCE STOP] stop app.pidroid.debug due
to from pid <n>`. That is `REASON_USER_REQUESTED`, so the user-Stop check pauses the agent after a
`terminate-app` too (a force stop also drops the app's alarms) until the app is opened; the
script's `launch-app` opens `MainActivity`, which unpauses. A self-kill
(`Process.killProcess`) records `reason=2` (`REASON_SIGNALED`) and does not pause.

A test that ends its process (`kill_resume_via_alarm`, `export_inspect_restore`) writes
`filesDir/selftest/pending.json` with the run's suite; the next process start runs its
continuation and then the rest of the run, so `all` (core, saf, restore, lifecycle) passes
through both.

Suite `core`: `keystore_roundtrip`, `keystore_alias_missing`, `sqlite_no_load_extension`,
`storage_conformance` (33 passed), `env_conformance` (Durable's `ExecutionEnv` suite, the exec
cases the only expected failures), `turn_against_mock` and `resources_unpack` (a first-start unpack of the
bundled `/resources` archive into a scratch directory; logs `resources_unpack_ms=<n>`) and
`ext_tests_in_sandbox` (the shipped `ask-before-sharing` example's own suite in the
zero-capability sandbox, in a fresh isolated `RuntimeService` process (Phase 4); logs
`ext_tests_ms=<n> passed=<p> failed=<f> pid=<child>`; passes with 2 passed, 0 failed, under
10,000 ms and a child pid that is set and not the app's). Then `codemode_child_isolated` (a debug-only extra on the bind
intent makes the real `CodemodeService` child report, over its `open` pipe, its uid, pid,
`Process.isIsolated()`, a socket connect to the mock and an open of a file in the app's data
dir: isolated, its own uid and pid, both refused) and `codemode_spin_responsive` (the debug op
`codemodeProbe` logs `codemode_spawn_ms` (median of 10 cold spawns to `started`),
`codemode_roundtrip_ms` (50 echo calls), `codemode_reference_ms` (16 MiB of JSON parsed,
filtered and stringified, compute time as the host counts it) and `codemode_stop_ms` (from
`stop` to the child gone, under 500 ms); then the mock's `CODEMODE_SPIN_MARKER` runs an endless
script: 20 `Native.status()` calls each answer under 250 ms, and the script ends at
`CODEMODE_COMPUTE_MS` plus at most 2 s with its compute error). Last, `runtime_child_isolated`
(a debug-only extra on the bind intent makes the real `RuntimeService` child report, over its
`serve` output pipe, its uid, pid, `Process.isIsolated()` and the errno of an open of the app's
data dir: isolated, its own uid and pid, and the open refused, `EACCES` or `ENOENT`; API 36 gives `ENOENT`,
since the app's data dir is not visible to an isolated process).

Suite `lifecycle`: `active_turn_arms_heartbeat` (during a stalled mock turn: service running,
wakelock held, alarm 59–61 s ahead), `idle_stops_service` (within 5 s of an answer: no service,
no wakelock, no alarm), `clock_matches_platform` (Rust's `localtime_r` offset equals
`TimeZone.getDefault()`, now and half a year on) and `kill_resume_via_alarm`: it starts a stalled turn, goes to the home
screen (a process killed under a visible activity is relaunched at once, start reason
`LAUNCHER`), kills its own process and writes `filesDir/selftest/pending.json`; the heartbeat
alarm starts the next process (start reason `ALARM`, asserted), which resumes the turn. The mock
stalls the resumed turn too, so the continuation checks the service, the wakelock and a future
alarm while it runs (the start cancelled or stopped nothing), then that the transcript gained
exactly the stalled message and `Hello there.` within 90 s of the kill. Last,
`user_stop_pauses` (the user Stop journey): during a stalled turn it asks the run's driver
(`DRIVE`, below) to force-stop the app (`terminate-app`, recorded as `REASON_USER_REQUESTED`) and
then to open `pidroid-debug://resume`, which starts the process without opening the app; the
continuation checks that start is paused (status `paused`, no model request, no service, no
alarm) for 8 s, then opens `MainActivity`, and the stopped turn is answered.
Before `kill_resume_via_alarm`, `codemode_kill_replay` (J25): the mock's
`CODEMODE_KILL_MARKER` runs a script that counts once (`debug_count`) and then writes
`/files/r.md` (a card); with the UI detached (Home, nothing else keeping the process awake, as
on a phone) it checks that within 60 s the service has stopped, the wakelock is released and the
agent is suspended (the core closes it at once, before it stops the service, so Android's
cached-apps freezer cannot land mid-close), then kills its process and asks the
driver to open `pidroid-debug://resume`. The continuation answers Allow once
(`Native.answerApproval`, the notification action's path) and checks the replayed script
completes (`Script completed`), the count rose by exactly one, within 90 s of the restart.

Suite `saf` runs against the debug-only `TestDocumentsProvider` (authority
`app.pidroid.debug.testdocs`, over `filesDir/testdocs`; the app reaches its own tree without a
persisted grant, Q12). Each test adds its tree as `testdocs` through `SafTrees.add` and
`Native.addSharedTree`. `saf_roundtrip` (under an `Always` write grant: mkdir, write, read back,
list, recursive remove), `saf_read_grant_from_pick` (the pick's grant alone reads; after
`forgetSharedTree` the same read is `CapabilityRequired` and the provider is not called),
`saf_duplicate_names` (a provider hook lists one child twice: `invalid` `ambiguous`) and
`saf_missing_document` (a file deleted behind the provider's back is `not_found`).

Suite `restore`: `export_inspect_restore`. Under an `Always` write grant it writes
`/files/marker.txt` = `before`, exports to `cacheDir/x.age` (`pw-selftest`), overwrites the
marker with `after`, checks that the debug op `tmpdir` is `cacheDir`, that `inspectArchive` lists
`db/harness.db` and `policy/policy.db` and brings back the marker's grant, that a wrong passphrase
is `wrong passphrase` and that no `pidroid-inspect-*` directory is left. It copies the archive to
`cacheDir/restore.age`, writes `pending.json` and calls `Restore.begin` with the debug-only
`debugPassphrase` extra (`RestoreActivity` inspects and replaces at once and logs
`INFO restore: …`). After the relaunch the continuation checks status `running`, the marker reads
`before`, the copy is gone and `keys/` is byte-identical.

The `device` suite and `notify`'s notification-shape tests moved off the device (`ui/android/TESTING.md`):
`DeviceProvider`'s share chooser, agent notifications, `PendingIntent`s and link intents are in the Robolectric
`DeviceProviderTest`, `AskNotifier`'s actions, foreground suppression and silent re-posts in
`AskNotifierTest`, `Waker`'s boot re-arm and `PlatformReceiver`'s alarm without a core in `WakerReceiverTest`,
the sign-in service in `SignInServiceTest`, and the handler/declaration match in the plain
`DeviceSourcesDeclarationTest`. Suite `notify` keeps `notification_answer_reaches_core` and `keep_going_resumes`
(they run the Rust core).

Suite `ui` (plan 1c, not part of `all`) is the Flutter UI test, `ui/integration_test/app_test.dart`:
`scripts/emulator-selftest.sh ui` builds the debug APK with that file as its Dart entry point,
launches the app with no deep link and reads the lines the
tests log under the tag `flutter` (`flutter : PidroidTest <line>`, same grammar). It needs no
test driver: `IntegrationTestWidgetsFlutterBinding` runs the tests at launch. In order, on one fresh data directory, against the real core and the in-app mock:
`set_key_boots` (Settings → Provider key `test-key`; Diagnostics shows `running` within 20 s),
`approval_inline_allow_once` (`pidroid-tool-write please` from the composer; Chat shows an
`ApprovalCard` for `/files/notes.md`; **Allow**; the `write` row (its view, `Write file`) turns done and `Hello there.`
appears), then (plan 1d) `render_ui_inline_and_pin` (`pidroid-render-ui please`; Chat
shows the surface of `anthropic_render_ui.sse`, upstream's `login_form_action`, within 20 s;
**Pin to Home**; Home shows it), `home_action_starts_turn` (its **Sign In** button on Home; Chat
shows `Action: sign_in` within 10 s), `new_conversation_isolated` (from the list, **New
conversation**, `pidroid-grep please`: the `grep` row shows `needle in /files` and turns done;
the list has two rows; the first conversation still shows its own entries and no `grep` row) and
`instructions_saved` (Settings → Instructions `Be brief.` survives reopening). The mock scripts a
turn whose last message is a user message holding `pidroid-tool-write`, `pidroid-render-ui` or
`pidroid-grep` (and no `tool_result`) with that tool call (the mock, `core/test-support/src/mock_provider.rs`). Text is set through
each field's controller: the binding registers no test text input.

After those, the user journeys (`docs/testing/user-journeys.md`, which maps each journey to its
test; 36 in all since the journey audit of 2026-12-07): `approval_always_and_revoke` (with
Settings → Activity), `skill_invoke_from_composer` (J28), `web_fetch_html`, `failed_run_retry`,
`conversations_manage`, `approval_from_notification`, `notify_opens_conversation`, `share_text`,
`surface_link`, `shared_folder`, `attachments_pick_and_send`, … , `budget_limit_and_count` and
`export_restore`. The
mock adds the journey markers (`pidroid-call:<tool> <json>`, whose answer echoes the tool's
result; `pidroid-probe:`, `pidroid-probe-user:`, `pidroid-attach-echo`, `pidroid-fail-runs:`) and serves the test web
pages under `/page/`, which the debug core reaches as `http://page.test`. What only the device's
own UI can do (the system photo, document, folder and save pickers, the notification shade,
Home, Back, the keyboard, the restore screen) a test asks of the run's driver: it logs
`DRIVE <n> <commands>` and `scripts/emulator-selftest.sh` carries them out with the runcloud CLI
(`press-button`, `swipe`, `tap` on an accessibility node found by its label, `type-text`,
`upload-media`, `launch-app`, `terminate-app`, `open-url`), logging `DRIVE-OK <n>` or
`DRIVE-FAIL <n>` (which fails the run). `export_restore` ends its process (the restore relaunches
the app): it writes `filesDir/selftest/ui-pending.json`, and the next start runs only its
continuation. The debug channel `app.pidroid.debug/test` (`DebugHooks.configureEngine`) saves the
attachment journey's HEIC photo and text file in the shared Downloads (MediaStore): the document
picker's files from PiDroid's own providers are refused (F2).

Suite `perf` (a measurement, not part of `all`): `boot_cold` and `boot_cached` call the debug
op `bootTimes {n: 5, cached}`, which boots 5 fresh agents, each in its own
`cacheDir/boot-<i>` with `test-key` under a plain key and the mock origin, timing
`Agent::start` and closing the agent before the next boot (cold: each builds PiDroid's JS on the
phone first; cached: each starts from a copy of a dir whose bytecode cache is full); each logs
`INFO boot_<mode>: ms=[...] median=... max=...`. Results: `docs/perf/2026-11-26-phase1b-boot.md`.
`turn_times` (Phase 4 Task 11) runs the agent runtime in process (A) and in the isolated
`RuntimeService` (B), blocks A B A B, with the debug ops `selectRuntime {remote}`, `bootTimes`
(preinstalled, M3) and `turnTimes {turns, chunks, longChunks}`: per block 10 turns T (200 chunks,
a `/workspace` write, `render_ui` and `tool_search`, 100 chunks) and 10 long-reply turns (2,000
chunks), the chunks 5 ms apart from the mock (`pidroid-perf:`). It logs each turn and block, then
`M1`..`M7` lines (each mode the mean of its two blocks, and B minus A). Results:
`docs/perf/2026-12-07-phase4-split.md`.

Suite `splitlifecycle` (Phase 4 Task 11, M5; not part of `all`): selects the isolated runtime itself
(and the in-process one after), then `runtime_child_kill_mid_turn` and `runtime_child_kill_idle`
kill a scratch agent's runtime child (debug op `killRuntimeChild {midTurn}`) during a stalled turn
with the child busy in JS, and idle after a turn. Each passes when a fresh child takes over, the
restart count rises by one mid-turn and not at all when idle, and the killed child's binder stops
answering within 5 s (its process is gone). On go, Task 12 moves both into `lifecycle`.
