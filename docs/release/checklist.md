# PiDroid release checklist

The steps for each PiDroid release, in order. The owner runs them; a step that names a script runs it as written.
Items marked **release-blocking** stop the tag until they pass. Written for 2.0.0 (Phase 4b Task 1); keep it current
when a step changes.

## 1. Before the build

- [ ] **Dependencies (W8).** Bump `webpki-roots` (`core/Cargo.toml`) and the bundled packages (`runtime-js`: pi-ai,
  Pi Durable, pi-mcp, A2UI) to their latest versions within the exact-pin policy. Re-run Durable's conformance
  (`scripts/test.sh` runs it; on the device, `selftest/core`'s `storage_conformance` and `env_conformance`). Record the
  versions for the release notes.
- [ ] **Supply chain.** `PIDROID_REQUIRE_AUDIT=1 scripts/test.sh` passes (`cargo deny`, `npm audit`).
- [ ] **Third-party notices (G21, release-blocking).** The distribution carries the notices its licenses require: the
  AndroidX and kotlinx libraries (Apache-2.0 asks for the notice and the license text), the other Apache-2.0
  dependencies, the Rust crates and the bundled npm packages, and the Anytype client `api-bridge-client` (Any Source
  Available License 1.0). Settings → About → Third-party notices lists them (Decision 27; `gen-notices --check` in
  `scripts/test.sh`). A missing Apache-2.0 notice is not a follow-up: it blocks the tag.
- [ ] **Sign-in identity (Decision 17).** Decide whether this release lists Sign in with ChatGPT. If yes, set
  `PIDROID_OPENAI_SIWC_CLIENT_ID` for the build and record the acceptance here: the client id, the OpenAI terms link
  read, and the date. Unset or empty, the method is compiled out (`scripts/release-check.sh` checks the `.so`).
  - Accepted: _(client id, terms link, date: owner)_
- [ ] `PIDROID_MCP_CIMD_URL` unset unless the owner hosts a document (D1, owner item 1)
- [ ] **Pixel items 38, 39, 39a and 40** (`ui/android/README.md`) are run and pass (F30, release-blocking). Item 40
  needs the build below.

## 2. The build (the owner's machine)

The release key never enters the repository or a cloud session; cloud sessions build unsigned APKs and rehearse with
throwaway keys only.

```sh
export PATH=<flutter>/bin:$PATH ANDROID_HOME=<sdk> ANDROID_NDK_HOME=<sdk>/ndk/30.0.16248370
scripts/anytype-client.sh --if-missing           # the Anytype bridge client (built locally until it is published)
(cd ui && flutter pub get && flutter build apk --release --config-only)
export PIDROID_KEYSTORE=<path to the release keystore> PIDROID_KEY_ALIAS=<alias>
read -rs PIDROID_KEYSTORE_PASSWORD; read -rs PIDROID_KEY_PASSWORD; export PIDROID_KEYSTORE_PASSWORD PIDROID_KEY_PASSWORD
# PIDROID_OPENAI_SIWC_CLIENT_ID=<id>             # only with the acceptance recorded above
cd ui/android
rm -rf app/build/outputs/apk
./gradlew -Ppidroid.versionCode=<20000 + n> :app:assembleRelease :app:assembleDebug
```

- [ ] `versionCode` is 20000 + n, higher than every earlier release; `versionName` matches the tag.
- [ ] The release APK is `app/build/outputs/apk/release/app-release.apk` (arm64-v8a only). An
  `app-release-unsigned.apk` means the key was not picked up.
- [ ] **Release checks (R1, release-blocking).** On the exact file to publish, with the same environment as the build:

  ```sh
  scripts/release-check.sh --control app/build/outputs/apk/debug/app-debug.apk app/build/outputs/apk/release/app-release.apk
  ```

  It checks the manifest, the libraries, the ABI and the certificate (the committed fingerprint, once there is one)
  and prints the APK's SHA-256. Set `PIDROID_RELEASE_CERT_SHA256=<the release fingerprint>` for this run: then an
  unsigned file fails too (without it, an unsigned APK passes with a note, so that `scripts/test.sh`'s unsigned
  build keeps passing once the fingerprint is committed). Record it:
  - APK SHA-256: _(from release-check)_
- [ ] **Symbols.** Archive the unstripped release `.so` files of this build privately (from
  `app/build/intermediates/merged_native_libs/release/mergeReleaseNativeLibs/out/lib/arm64-v8a/`, AGP 9), to symbolicate the owner's crash reports.

## 3. On the Pixel (before the tag)

- [ ] **Uninstall `app.pidroid.dev`** if a build from before Phase 4b is installed: it is a different package. A
  throwaway-signed `app.pidroid` must never have been installed on a phone (G15); if one was, uninstall it (this wipes
  its data).
- [ ] **Pixel item 40:** install the release APK (`adb install`), smoke-test Home, one real-key turn and one approval
  card.
- [ ] **The update path.** `scripts/emulator-release.sh --update` passed for this commit (the throwaway-key rehearsal:
  the debug pair reads back a conversation, a sealed secret and a grant across an update; the release n+1 installs
  over n; a different key is refused). If it could not run on either install path (F1), item 40 runs the update test
  and it is release-blocking.

## 4. Tag day (the format freeze; G20)

From this release on, a user's data must survive every later release. Before the tag:

- [ ] Change `AGENTS.md`'s "Pre-release data policy" to the post-release policy: migrations for every stored format,
  never a refusal of a user's data.
- [ ] Re-capture the data-dir fixture at the tag (`bash scripts/capture-datadir-fixture.sh <version>`, into
  `core/pidroid-core/tests/fixtures/datadir-<version>/`, never overwriting an older one) and commit it.
- [ ] Pin the format versions: the format inventory (Task 5) matches the fixture; every version constant is recorded.
- [ ] Replace every remaining "Clear storage" refusal text (Phase 4b Task 5 replaced "delete the data directory"
  with it) with a migration or a restore path; `grep -rn "Clear storage\|delete the data dir" core/pidroid-core/src
  ui/lib` finds nothing a user can see.

## 5. Publish

- [ ] **Certificate fingerprint.** The release certificate's SHA-256 (from `release-check.sh`, or `keytool -list -v`)
  is in `README.md`, in every release note, and committed as `RELEASE_CERT_SHA256` in `scripts/release-check.sh`
  (after that, every signed APK is compared with it; an unsigned one fails only when `PIDROID_RELEASE_CERT_SHA256` is
  set). Obtainium and AppVerifier users pin it.
- [ ] **Release notes** (the GitHub release Obtainium shows): the version, what changed, the bundled versions
  (pi-ai, Pi Durable, webpki-roots), the certificate's SHA-256 and the APK's SHA-256, and known limits
  (`docs/release/known-limits.md`).
- [ ] Tag `v<versionName>` (Obtainium reads it) and attach the exact APK checked above.

## Vulnerability response

- **Who rebuilds:** the owner, on the owner's machine, with the release key (section 2).
- **Target time:** a fixed release within 7 days of a confirmed high or critical issue in PiDroid, a bundled package
  or a crate in the release core; sooner when it is exploited.
- **How users hear of it:** the GitHub release notes (Obtainium shows them) and a pinned issue.
- **Private reporting channel:** _(owner item: GitHub private vulnerability reporting or a `SECURITY.md` address)_
