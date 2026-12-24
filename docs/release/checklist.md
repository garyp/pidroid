# PiDroid release checklist

The steps for each PiDroid release, in order. Items marked **release-blocking** stop the release until they pass. PiDroid
is single-user (the owner) for now; the steps assume that (owner, 2026-12-21). Keep this current when a step changes.

## The release key (once)

Made on the owner's machine and kept only there (with an offline backup: a lost key means no later APK can update an
installed one) and in the GitHub environment `release`:

```sh
keytool -genkeypair -v -storetype PKCS12 -keystore pidroid-release.jks -alias pidroid -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=PiDroid"
base64 -w0 pidroid-release.jks   # the value of PIDROID_KEYSTORE_BASE64
```

The environment's secrets: `PIDROID_KEYSTORE_BASE64`, `PIDROID_KEYSTORE_PASSWORD` and `PIDROID_KEY_PASSWORD` (the
same password for PKCS12). Its variable `PIDROID_KEY_ALIAS` names the alias (default `pidroid`).

## 1. Before the version bump

- [ ] **Dependencies (W8).** Bump `webpki-roots` (`core/Cargo.toml`) and the bundled packages (`runtime-js`: pi-ai,
  Pi Durable, pi-mcp, A2UI) to their latest versions within the exact-pin policy. Record the versions for the release
  notes.
- [ ] **Full suite (release-blocking).** Run the "Full test suite" workflow (`.github/workflows/full.yml`) on the
  commit to release, with the Android section. It sets `PIDROID_REQUIRE_AUDIT=1` (`cargo deny`, `npm audit`) and checks,
  in the built APK,
  the known limits and third-party notices (G21; Settings → About → Third-party notices, Decision 27).
- [ ] **Data compatibility (release-blocking from the second release).** Data written by the last release opens:
  its data-dir fixture (`core/pidroid-core/tests/fixtures/datadir-<version>/`) passes, and every format changed since
  has a migration (`AGENTS.md`, "Data compatibility").
- [ ] **Changelog (release-blocking).** The agent summarizes everything since the last `v*` tag (`git log
  <tag>..origin/main` and the merged PRs) as `## <version>` in `docs/CHANGELOG.md`, in the version PR, where the owner
  reviews it:
  - `### For you`: changes the user can see or notice.
  - `### For the agent`: changes PiDroid's own agent can see or use (tools, extension APIs, prompts) that are not
    already under "For you".
  - `### Internal`: everything else worth recording, with the bundled versions (pi-ai, Pi Durable, webpki-roots).

  Omit an empty section. Summarize: no list of commits or PRs. End each entry with the tickets and PRs it comes
  from, as `(pid-ab12, #123)`: those that apply, one or both.

  `scripts/changelog-section.sh <version>` prints the release notes' text. A `versionName` already on `main` but never
  released gets its entry the same way, followed by a manual "Release" run with `publish`.
- [ ] **Version.** A PR sets `versionName` in `ui/android/app/build.gradle.kts` to the new version, with no GitHub
  Release yet. `versionCode` follows from it (major * 10000 + minor * 100 + patch), higher than every earlier release.

Not in the build (owner, 2026-12-21): Sign in with ChatGPT (`PIDROID_OPENAI_SIWC_CLIENT_ID` unset, so compiled out;
Decision 17) and `PIDROID_MCP_CIMD_URL` (D1). `scripts/release-check.sh` checks the first.

## 2. The build (GitHub Actions)

Merge the version PR into `main` (the GitHub app on a phone is enough). When a push to `main` changes `versionName`
to one with no `v<versionName>` tag, the "Release" workflow (`.github/workflows/release.yml`):

- builds the arm64-v8a release APK signed with the release key (the secrets of the GitHub environment `release`; the
  key never enters the repository or a cloud session);
- fails if the APK is unsigned;
- runs `scripts/release-check.sh` (R1, release-blocking): manifest, libraries, ABI and certificate, against the
  committed `RELEASE_CERT_SHA256` (`scripts/release-check.sh`, also in `README.md`);
- creates the GitHub Release and its tag `v<versionName>` on the merged commit (Obtainium reads it), with
  `pidroid-<version>.apk`, the unstripped native libraries (`pidroid-<version>-symbols.zip`, to symbolicate crash
  reports) and notes holding the version's `docs/CHANGELOG.md` entry, then the APK's and the certificate's SHA-256.
  A version to be published with no entry fails the run before the build.

A manual run ("Run workflow", from any branch) builds and checks the same APK as a workflow artifact (kept 7 days),
with no release. With `publish` set, on `main`, it releases the current `versionName` if it has no release yet: for the
first release (2.0.0, already the version on `main`) or to retry a failed release run.

- [ ] The run passed; edit the release notes to add the known limits (`docs/release/known-limits.md`).

## 3. After the release

- [ ] **First release only:** capture the data-dir fixture
  (`bash scripts/capture-datadir-fixture.sh <version>` into `core/pidroid-core/tests/fixtures/datadir-<version>/`,
  never overwriting an older one) and record the format versions.
- [ ] **On the Pixel:** install the APK from the release (an update over the last release keeps its data). Run
  `ui/android/README.md` items 38, 39, 39a and 40 (owner, 2026-12-21: after the release, not blocking it). Never
  install a throwaway-signed `app.pidroid` on a phone (G15).
- [ ] The update path: `scripts/emulator-release.sh --update` (the throwaway-key rehearsal: data survives an update; a
  different key is refused).

## Before a wider release

PiDroid has no security policy, vulnerability channel or license yet (owner, 2026-12-21). Before other people use it,
add them: a `SECURITY.md` or GitHub private vulnerability reporting, a target time for fixed releases, and a license.
The app must then carry the Anytype bridge client's license (Any Source Available License 1.0) in its third-party
notices: `scripts/gen-notices.mjs` lists it once the client's AAR holds its `LICENSE.md`.
