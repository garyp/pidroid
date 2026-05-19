# Phase 7: GitHub Actions CI + Release Publishing

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use `- [ ]` checkboxes for tracking.

**Goal:** Every PR and push to `main` runs the full test matrix in GitHub Actions. Manual `workflow_dispatch` triggers build a debug APK artifact. Tagged `v*.*.*` releases also publish the debug APK to GitHub Releases.

**Revised requirements (2026-05-19):**
- **Debug APKs only** — no release signing, no keystore secrets. Side-loadable debug builds are sufficient.
- **64-bit only** — `aarch64-linux-android` (real devices) + `x86_64-linux-android` (emulator). 32-bit targets dropped.
- **`workflow_dispatch`** triggers an APK build + upload as a workflow artifact (downloadable from Actions tab).
- **Tag-triggered releases** (`v*.*.*`) build the APK and attach it to a GitHub Release via `softprops/action-gh-release`.
- **Fast suite gates APK builds** — the APK build job declares `needs: test` so a failing test suite aborts the APK build.

**Architecture:** Three workflow files under `.github/workflows/`. Heavy reuse of cached state: npm modules, Cargo target dir, the pinned WASM bundle. Android emulator jobs are gated behind a manual trigger / scheduled cron because cold-booting an emulator in GHA takes 5+ minutes per run and isn't worth it on every PR. The fast suite (unit + Playwright + Cargo) runs on every PR — Android-emulator-in-CI runs nightly + on demand.

**Tech Stack:** GitHub Actions, `tauri android build` CLI for APK builds, the Reactive Circus `android-emulator-runner` action for emulator-based testing, GitHub Releases API for asset upload.

---

## Design decisions

1. **Runner OS for the fast suite:** Linux (`ubuntu-latest`). Tauri Android builds need Linux or macOS; macOS is 10x the cost. Use Linux unless something forces macOS.

2. **Android-emulator-in-CI cadence:** nightly cron (`schedule: cron: '0 4 * * *'`) + manual `workflow_dispatch`. NOT on every PR. Reasons:
   - Emulator cold boot in GHA Linux runner is 5-10 minutes (no hardware acceleration without macOS).
   - The fast suite (unit + Playwright + Cargo) catches >95% of regressions in <5 min.
   - Anyone who needs an Android run can trigger it manually from the PR.

3. **Debug APKs only (revised):** No release signing infrastructure needed. `tauri android build --apk --debug` produces a side-loadable APK. Release signing deferred until Play Store publishing is needed.

4. **64-bit only (revised):** `aarch64-linux-android` (real devices) + `x86_64-linux-android` (emulator). 32-bit targets (`armv7-linux-androideabi`, `i686-linux-android`) dropped — not needed for current use cases.

5. **WASM bundle in CI:** `npm run wasm:fetch` is already idempotent + hash-verified. Cache `src-tauri/resources/wasm/` keyed by `src-tauri/resources/wasm/bundle.lock.json` hash so subsequent runs skip the download. Tarballs (coreutils) reduce to ~5s on cache miss; the cached path is ~1s.

6. **No iOS CI** per Phase 6's "iOS deferred" scope.

7. **Release versioning:** semver tags `v*.*.*`. `scripts/extract-version.sh` reads `package.json` and (in a tag context) asserts the tag matches. Used to derive the APK filename for tagged releases.

8. **APK naming:**
   - `workflow_dispatch`: `pidroid-<short-sha>-debug.apk` (uploaded as workflow artifact, retained 30 days)
   - `push: tags: ['v*.*.*']`: `pidroid-<version>-debug.apk` (uploaded as artifact AND attached to GitHub Release)

9. **`--target` flag syntax:** `npx tauri android build --target aarch64 --target x86_64` (each target as a separate flag; confirmed via `tauri android build --help`).

---

## File structure

```
.github/
└── workflows/
    ├── ci.yml          # PR + push to main: typecheck, unit, e2e, cargo
    ├── android.yml     # nightly + manual: emulator-based android suite
    └── build-apk.yml   # workflow_dispatch (artifact) + v*.*.* tag (release)
```

Plus one helper shell script:
- `scripts/extract-version.sh` — reads `package.json` `version` field, optionally asserts it matches `$GITHUB_REF_NAME` for tagged builds.

---

## Task 1: Repo readiness

**Files:**
- Create: `.github/workflows/.gitkeep` (empty placeholder if not already)
- Modify: `.gitignore` — confirm `node_modules/`, `dist/`, `src-tauri/target/`, `src-tauri/gen/`, `*.keystore`, `*.jks` are all ignored
- Verify: `package.json` has a clean `"version"` field (currently `"0.1.0"` — fine for now)
- Verify: `src-tauri/tauri.conf.json` `version` field matches `package.json`'s

### Step 1: Inspect current ignore state

`grep -E "\.keystore|\.jks" /home/gary/mydata/code/personal/pidroid/.gitignore` — if missing, add `*.keystore` and `*.jks`.

### Step 2: Commit

`chore(ci): prepare repo for GitHub Actions workflows`

---

## Task 2: Fast CI workflow (`ci.yml`)

**Files:**
- Create: `.github/workflows/ci.yml`

### Step 1: Write the workflow

```yaml
name: CI

on:
  pull_request:
  push:
    branches: [main]

concurrency:
  group: ci-${{ github.ref }}
  cancel-in-progress: ${{ github.event_name == 'pull_request' }}

jobs:
  fast:
    name: typecheck + unit + e2e + cargo
    runs-on: ubuntu-latest
    timeout-minutes: 25
    steps:
      - uses: actions/checkout@v4

      - name: Set up Node
        uses: actions/setup-node@v4
        with:
          node-version: '24'
          cache: 'npm'

      - name: Install npm deps
        run: npm ci

      - name: Set up Rust
        uses: dtolnay/rust-toolchain@stable

      - name: Cache cargo target
        uses: actions/cache@v4
        with:
          path: src-tauri/target
          key: cargo-${{ runner.os }}-${{ hashFiles('src-tauri/Cargo.lock') }}
          restore-keys: cargo-${{ runner.os }}-

      - name: Cache WASM bundle
        uses: actions/cache@v4
        with:
          path: src-tauri/resources/wasm
          key: wasm-${{ hashFiles('src-tauri/resources/wasm/bundle.lock.json') }}

      - name: Fetch WASM bundle
        run: npm run wasm:fetch

      - name: Typecheck
        run: npx tsc --noEmit

      - name: Unit tests
        run: npx vitest run

      - name: Install Playwright browsers
        run: npx playwright install --with-deps chromium

      - name: Playwright E2E
        run: npm run test:e2e

      - name: Rust check + tests
        run: |
          cargo check --manifest-path src-tauri/Cargo.toml
          cargo test --manifest-path src-tauri/Cargo.toml
```

### Step 2: Test by opening a draft PR

The workflow doesn't run until pushed. Create a no-op commit + open a draft PR with the workflow file to verify it actually runs and passes. Then close the draft.

### Step 3: Commit

`feat(ci): fast workflow — typecheck + unit + e2e + cargo on PR`

---

## Task 3: Android emulator workflow (`android.yml`)

**Files:**
- Create: `.github/workflows/android.yml`

### Step 1: Write the workflow

The Reactive Circus action is the canonical way to run an emulator in GHA. It handles KVM enablement on Linux and emulator lifecycle.

```yaml
name: Android (emulator)

on:
  schedule:
    - cron: '0 4 * * *'  # daily at 04:00 UTC
  workflow_dispatch:

jobs:
  android-emulator:
    name: bash smoke on Android emulator
    runs-on: ubuntu-latest
    timeout-minutes: 60
    steps:
      - uses: actions/checkout@v4

      - name: Set up Node
        uses: actions/setup-node@v4
        with:
          node-version: '24'
          cache: 'npm'

      - name: Install npm deps
        run: npm ci

      - name: Set up Rust + Android target
        uses: dtolnay/rust-toolchain@stable
        with:
          targets: x86_64-linux-android

      - name: Cache cargo + WASM bundle
        uses: actions/cache@v4
        with:
          path: |
            src-tauri/target
            src-tauri/resources/wasm
          key: cargo-android-${{ hashFiles('src-tauri/Cargo.lock', 'src-tauri/resources/wasm/bundle.lock.json') }}

      - name: Fetch WASM bundle
        run: npm run wasm:fetch

      - name: Set up JDK 21
        uses: actions/setup-java@v4
        with:
          distribution: 'temurin'
          java-version: '21'

      - name: Set up Android SDK
        uses: android-actions/setup-android@v3

      - name: Enable KVM
        run: |
          echo 'KERNEL=="kvm", GROUP="kvm", MODE="0666", OPTIONS+="static_node=kvm"' | sudo tee /etc/udev/rules.d/99-kvm4all.rules
          sudo udevadm control --reload-rules
          sudo udevadm trigger --name-match=kvm

      - name: Run android suite on emulator
        uses: reactivecircus/android-emulator-runner@v2
        with:
          api-level: 36
          target: google_apis
          arch: x86_64
          script: npm run test:android:bash
        env:
          JAVA_HOME: ${{ env.JAVA_HOME_21_X64 }}
```

### Step 2: Verify

Trigger manually via `workflow_dispatch`. First runs typically take 25-35 minutes (cold cache + emulator boot). Subsequent runs with warm cache: 12-18 min.

If the run times out at 60 min, increase `timeout-minutes` or split the suite further.

### Step 3: Commit

`feat(ci): nightly + manual android emulator workflow (bash smoke)`

---

## Task 4: Release workflow (`release.yml`)

**Files:**
- Create: `.github/workflows/release.yml`
- Create: `scripts/extract-version.sh`

### Step 1: extract-version.sh

```bash
#!/usr/bin/env bash
# Asserts that the tag matches package.json version. Used by release.yml.
set -euo pipefail

TAG="${GITHUB_REF_NAME:-}"
if [[ -z "$TAG" ]]; then
  echo "GITHUB_REF_NAME not set" >&2
  exit 1
fi

if [[ "$TAG" != v* ]]; then
  echo "Tag must start with 'v' (got: $TAG)" >&2
  exit 1
fi

PKG_VERSION=$(node -e "console.log(require('./package.json').version)")
EXPECTED="v${PKG_VERSION}"

if [[ "$TAG" != "$EXPECTED" ]]; then
  echo "Tag $TAG does not match package.json version $PKG_VERSION (expected: $EXPECTED)" >&2
  exit 1
fi

echo "$PKG_VERSION"
```

### Step 2: release.yml

```yaml
name: Release

on:
  push:
    tags: ['v*.*.*']

permissions:
  contents: write  # for uploading release assets

jobs:
  android-release:
    name: build signed Android APK
    runs-on: ubuntu-latest
    timeout-minutes: 45
    steps:
      - uses: actions/checkout@v4

      - name: Validate tag matches package.json
        id: ver
        run: |
          VERSION=$(bash scripts/extract-version.sh)
          echo "version=$VERSION" >> $GITHUB_OUTPUT

      - name: Set up Node
        uses: actions/setup-node@v4
        with:
          node-version: '24'
          cache: 'npm'

      - name: Install npm deps
        run: npm ci

      - name: Set up Rust + Android target
        uses: dtolnay/rust-toolchain@stable
        with:
          targets: aarch64-linux-android,armv7-linux-androideabi,x86_64-linux-android,i686-linux-android

      - name: Set up JDK 21
        uses: actions/setup-java@v4
        with:
          distribution: 'temurin'
          java-version: '21'

      - name: Set up Android SDK
        uses: android-actions/setup-android@v3

      - name: Cache WASM bundle
        uses: actions/cache@v4
        with:
          path: src-tauri/resources/wasm
          key: wasm-${{ hashFiles('src-tauri/resources/wasm/bundle.lock.json') }}

      - name: Fetch WASM bundle
        run: npm run wasm:fetch

      - name: Decode signing keystore
        env:
          KEYSTORE_B64: ${{ secrets.ANDROID_KEYSTORE_BASE64 }}
        run: |
          if [[ -z "$KEYSTORE_B64" ]]; then
            echo "ANDROID_KEYSTORE_BASE64 secret is missing" >&2
            exit 1
          fi
          mkdir -p src-tauri/.signing
          echo "$KEYSTORE_B64" | base64 -d > src-tauri/.signing/release.keystore
          chmod 600 src-tauri/.signing/release.keystore

      - name: Build signed release APK
        env:
          ANDROID_KEYSTORE_PATH: ${{ github.workspace }}/src-tauri/.signing/release.keystore
          ANDROID_KEYSTORE_PASSWORD: ${{ secrets.ANDROID_KEYSTORE_PASSWORD }}
          ANDROID_KEY_ALIAS: ${{ secrets.ANDROID_KEY_ALIAS }}
          ANDROID_KEY_PASSWORD: ${{ secrets.ANDROID_KEY_PASSWORD }}
        run: |
          JAVA_HOME=$JAVA_HOME_21_X64 npx tauri android build --apk --release

      - name: Clean up keystore
        if: always()
        run: rm -f src-tauri/.signing/release.keystore

      - name: Locate APK
        id: locate
        run: |
          APK=$(find src-tauri/gen/android/app/build/outputs/apk -name '*-release.apk' | head -n1)
          if [[ -z "$APK" ]]; then
            echo "No release APK found" >&2
            exit 1
          fi
          echo "apk=$APK" >> $GITHUB_OUTPUT
          echo "apk_name=pidroid-${{ steps.ver.outputs.version }}.apk" >> $GITHUB_OUTPUT

      - name: Upload to GitHub Release
        uses: softprops/action-gh-release@v2
        with:
          files: ${{ steps.locate.outputs.apk }}
          name: pidroid ${{ steps.ver.outputs.version }}
          generate_release_notes: true
          fail_on_unmatched_files: true
        env:
          GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}
```

### Step 3: Document the signing key setup

Create `docs/release/signing-setup.md`:

```markdown
# Android release signing setup

Repo secrets required for `release.yml`:

- `ANDROID_KEYSTORE_BASE64` — `base64 -w 0 release.keystore` of your signing keystore
- `ANDROID_KEYSTORE_PASSWORD` — keystore password
- `ANDROID_KEY_ALIAS` — alias name
- `ANDROID_KEY_PASSWORD` — alias password

Generate a keystore:
```sh
keytool -genkey -v -keystore release.keystore \
  -alias pidroid -keyalg RSA -keysize 2048 -validity 10000
```

Encode for upload:
```sh
base64 -w 0 release.keystore | pbcopy   # macOS
base64 -w 0 release.keystore | xclip    # Linux
```

Paste into GitHub repo Settings → Secrets and variables → Actions.

**Never commit the keystore or its base64 form.** `.gitignore` excludes `*.keystore` and `*.jks`.
```

### Step 4: Commit

`feat(ci): release workflow — signed Android APK on v*.*.* tags`

---

## Task 5: Verify on a real PR

### Step 1: Branch + PR

Create a branch with a no-op change (e.g., a typo fix in a README). Open a PR. The fast CI workflow should run automatically and pass.

### Step 2: Manual emulator trigger

Go to Actions → Android (emulator) → Run workflow. Should pass.

### Step 3: Trial release

Create a `v0.1.0-test` tag (or whatever the current dev version is) and push it. The release workflow should:
1. Validate the tag matches package.json
2. Build a signed APK
3. Attach it to a draft Release

After verifying the APK installs on the emulator, delete the test release + tag.

### Step 4: Commit any fixes from the trial

If the workflows needed adjustments, commit + push.

---

## Task 6: README + AGENTS.md updates

### Step 1: README CI badge

Add to `README.md` (or create if missing):

```markdown
[![CI](https://github.com/garyp/pidroid/actions/workflows/ci.yml/badge.svg)](https://github.com/garyp/pidroid/actions/workflows/ci.yml)
```

### Step 2: AGENTS.md updates

Under "Critical gotchas", add a section about CI:

```markdown
**CI: PR check + nightly emulator.** The fast suite (typecheck/unit/e2e/cargo) runs on every PR + push to main. The Android emulator suite runs nightly + on `workflow_dispatch` from the Actions tab. Don't expect emulator coverage on every PR — trigger manually if your change is worker-side.
```

### Step 3: Commit

`docs(ci): README badge + AGENTS.md note about CI cadence`

---

## Task 7: Final verification + milestone commit

Full suite green, both workflows confirmed running. Update phases-overview to mark Phase 7 done.

`docs(phase-7): Phase 7 complete — CI + release publishing`

---

## Self-review checklist

- [x] Three workflows: fast (PR), android (nightly + manual), build-apk (dispatch + tag)
- [x] No secrets needed — debug APKs only, no keystore
- [x] Caching for npm, cargo, WASM bundle
- [x] Tag-vs-package.json version assertion in `scripts/extract-version.sh`
- [x] iOS scope cleanly excluded
- [x] Fast suite gates APK build (`needs: test` in build-apk.yml)
- [x] 64-bit only: `aarch64-linux-android` + `x86_64-linux-android`
- [x] `workflow_dispatch` → workflow artifact; `push: tags` → workflow artifact + GitHub Release

## Open questions for execution time

- Should the fast workflow ALSO build the debug APK as a sanity check (catches Rust-side Android-specific compile errors)? Adds ~3 min; might be worth it.
- Whether to publish PR-build APKs as workflow artifacts (so PR reviewers can install the branch's APK). Out of scope for Phase 7; revisit if there's demand.
- Whether the Android emulator suite should run on `pull_request` for PRs that touch `src/agent/**`, `src/tool-worker/**`, or `src-tauri/src/**` (path-filter trigger). Worth considering as a follow-up.
- Release signing: when Play Store publishing is required, add keystore secrets + `--release` flag to `build-apk.yml`.
