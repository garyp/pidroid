# WASM Build Pipeline Integration — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Integrate `findutils.wasm` and `diffutils.wasm` build-from-source into the Android build pipeline so it runs automatically locally and in CI, with smart skip-if-present logic and proper CI caching.

**Architecture:** Add stamp file version checks to `build-wasm-utils.sh` (skip if `.wasm` + matching `.stamp` present). Introduce a `wasm:prepare` npm script that sequences `wasm:fetch` and `wasm:build-utils`. Wire `wasm:prepare` into the android pre-hooks. In `build-apk.yml` and `android.yml`, add the `wasm32-wasip1` Rust target and a dedicated cache step for the built artifacts and their tooling directories.

**Tech Stack:** bash, npm scripts, GitHub Actions (`actions/cache@v5`, `dtolnay/rust-toolchain@stable`), Rust `wasm32-wasip1` target.

---

## File Map

| File | Change |
|---|---|
| `scripts/build-wasm-utils.sh` | Add `stamp_ok` helper; wrap each `build_wasm` call with stamp check; write stamp after build |
| `.gitignore` | Add `src-tauri/resources/wasm/*.stamp` |
| `package.json` | Add `wasm:prepare` script; update three pre-hooks |
| `.github/workflows/build-apk.yml` | Add `wasm32-wasip1` to Rust targets; add `wasm-built` cache step; change fetch step to `wasm:prepare` |
| `.github/workflows/android.yml` | Add `wasm32-wasip1` to Rust targets; add `wasm-built` cache step; change fetch step to `wasm:prepare` |

---

### Task 1: Add stamp file skip logic to `build-wasm-utils.sh`

**Files:**
- Modify: `scripts/build-wasm-utils.sh`

- [ ] **Step 1: Add `stamp_ok` helper function**

  Open `scripts/build-wasm-utils.sh`. Add the following function after the `info()` helper (around line 41), before the prerequisite checks section:

  ```bash
  # stamp_ok <wasm_dest> <expected_version>
  # Returns 0 (true) if wasm_dest exists and its .stamp file matches expected_version.
  stamp_ok() {
    local wasm="$1" expected="$2"
    [[ -f "$wasm" ]] && [[ -f "${wasm}.stamp" ]] && [[ "$(cat "${wasm}.stamp")" == "$expected" ]]
  }
  ```

- [ ] **Step 2: Wrap the findutils build call with stamp check and write**

  Replace the entire findutils section (currently lines 138–144):

  ```bash
  # ---------------------------------------------------------------------------
  # findutils
  # ---------------------------------------------------------------------------

  info "=== Building findutils ==="
  build_wasm \
    "https://github.com/uutils/findutils.git" \
    "v0.8.0" \
    "findutils" \
    "findutils" \
    "$DEST_DIR/findutils.wasm"
  ```

  with:

  ```bash
  # ---------------------------------------------------------------------------
  # findutils
  # ---------------------------------------------------------------------------

  info "=== Building findutils ==="
  if stamp_ok "$DEST_DIR/findutils.wasm" "v0.8.0"; then
    info "findutils: up-to-date (v0.8.0), skipping"
  else
    build_wasm \
      "https://github.com/uutils/findutils.git" \
      "v0.8.0" \
      "findutils" \
      "findutils" \
      "$DEST_DIR/findutils.wasm"
    printf 'v0.8.0' > "$DEST_DIR/findutils.wasm.stamp"
  fi
  ```

- [ ] **Step 3: Wrap the diffutils build call with stamp check and write**

  Replace the entire diffutils section (currently lines 150–156):

  ```bash
  # ---------------------------------------------------------------------------
  # diffutils
  # ---------------------------------------------------------------------------

  info "=== Building diffutils ==="
  build_wasm \
    "https://github.com/uutils/diffutils.git" \
    "v0.5.0" \
    "diffutils" \
    "diffutils" \
    "$DEST_DIR/diffutils.wasm"
  ```

  with:

  ```bash
  # ---------------------------------------------------------------------------
  # diffutils
  # ---------------------------------------------------------------------------

  info "=== Building diffutils ==="
  if stamp_ok "$DEST_DIR/diffutils.wasm" "v0.5.0"; then
    info "diffutils: up-to-date (v0.5.0), skipping"
  else
    build_wasm \
      "https://github.com/uutils/diffutils.git" \
      "v0.5.0" \
      "diffutils" \
      "diffutils" \
      "$DEST_DIR/diffutils.wasm"
    printf 'v0.5.0' > "$DEST_DIR/diffutils.wasm.stamp"
  fi
  ```

- [ ] **Step 4: Verify skip logic works**

  If `findutils.wasm` already exists from a previous build, run:

  ```bash
  bash scripts/build-wasm-utils.sh 2>&1 | grep -E "skipping|Building"
  ```

  Expected output (if binaries already present with correct stamps):
  ```
  [wasm-build] findutils: up-to-date (v0.8.0), skipping
  [wasm-build] diffutils: up-to-date (v0.5.0), skipping
  ```

  If no binaries exist yet, the full build runs and stamps are written. Verify afterwards:
  ```bash
  cat src-tauri/resources/wasm/findutils.wasm.stamp  # should print: v0.8.0
  cat src-tauri/resources/wasm/diffutils.wasm.stamp  # should print: v0.5.0
  ```

  Then run again to confirm skip fires:
  ```bash
  bash scripts/build-wasm-utils.sh 2>&1 | grep -E "skipping|Building"
  # Expected: both "skipping" lines
  ```

- [ ] **Step 5: Commit**

  ```bash
  git add scripts/build-wasm-utils.sh
  git commit -m "feat(wasm): add stamp-file skip logic to build-wasm-utils.sh"
  ```

---

### Task 2: Gitignore stamp files

**Files:**
- Modify: `.gitignore` (lines 44–45 currently contain the wasm exclusions)

- [ ] **Step 1: Add `*.stamp` exclusion alongside the existing wasm rules**

  Open `.gitignore`. Find the block that reads:
  ```
  src-tauri/resources/wasm/*.wasm
  !src-tauri/resources/wasm/tiny-exit.wasm
  ```

  Change it to:
  ```
  src-tauri/resources/wasm/*.wasm
  !src-tauri/resources/wasm/tiny-exit.wasm
  src-tauri/resources/wasm/*.stamp
  ```

- [ ] **Step 2: Verify stamp files are ignored**

  ```bash
  git status src-tauri/resources/wasm/
  ```

  If stamp files exist, they must not appear as untracked. If no stamp files exist yet, create a temporary one and check:

  ```bash
  touch src-tauri/resources/wasm/test.stamp
  git status src-tauri/resources/wasm/test.stamp
  # Expected: nothing (ignored)
  rm src-tauri/resources/wasm/test.stamp
  ```

- [ ] **Step 3: Commit**

  ```bash
  git add .gitignore
  git commit -m "chore: gitignore wasm stamp files"
  ```

---

### Task 3: Add `wasm:prepare` and update pre-hooks in `package.json`

**Files:**
- Modify: `package.json`

- [ ] **Step 1: Add `wasm:prepare` script and update pre-hooks**

  In `package.json`, make the following changes to the `"scripts"` block:

  1. Add `"wasm:prepare"` after `"wasm:build-utils"`:
     ```json
     "wasm:prepare": "npm run wasm:fetch && npm run wasm:build-utils",
     ```

  2. Change `"preandroid:dev"` from:
     ```json
     "preandroid:dev": "npm run wasm:fetch && npm run android:sync-sources",
     ```
     to:
     ```json
     "preandroid:dev": "npm run wasm:prepare && npm run android:sync-sources",
     ```

  3. Change `"preandroid:build"` from:
     ```json
     "preandroid:build": "npm run wasm:fetch && npm run android:sync-sources",
     ```
     to:
     ```json
     "preandroid:build": "npm run wasm:prepare && npm run android:sync-sources",
     ```

  4. Change `"pretest:android:build"` from:
     ```json
     "pretest:android:build": "npm run wasm:fetch && npm run android:sync-sources",
     ```
     to:
     ```json
     "pretest:android:build": "npm run wasm:prepare && npm run android:sync-sources",
     ```

  Leave `"prebuild"` unchanged — desktop builds do not need findutils or diffutils.

  The final `"scripts"` block should look like:

  ```json
  "scripts": {
    "dev": "vite",
    "wasm:fetch": "node scripts/fetch-wasm-bundle.mjs",
    "wasm:build-utils": "bash scripts/build-wasm-utils.sh",
    "wasm:prepare": "npm run wasm:fetch && npm run wasm:build-utils",
    "prebuild": "npm run wasm:fetch",
    "build": "tsc --noEmit && vite build",
    "preview": "vite preview",
    "tauri": "tauri",
    "android:sync-sources": "bash scripts/sync-android-sources.sh",
    "preandroid:dev": "npm run wasm:prepare && npm run android:sync-sources",
    "android:dev": "JAVA_HOME=${JAVA_HOME:-/usr/lib64/jvm/java-21-openjdk-21} tauri android dev",
    "preandroid:build": "npm run wasm:prepare && npm run android:sync-sources",
    "android:build": "JAVA_HOME=${JAVA_HOME:-/usr/lib64/jvm/java-21-openjdk-21} tauri android build",
    "test": "vitest run",
    "test:watch": "vitest",
    "test:e2e": "playwright test",
    "test:e2e:ui": "playwright test --ui",
    "pretest:android:build": "npm run wasm:prepare && npm run android:sync-sources",
    "test:android:build": "JAVA_HOME=${JAVA_HOME:-/usr/lib64/jvm/java-21-openjdk-21} PIDROID_MOCK_LLM=1 PIDROID_TEST_SEAM=1 VITE_GOOGLE_OAUTH_CLIENT_ID=test-google-client-id tauri android build --debug --apk --target x86_64",
    "test:android:install": "${ANDROID_HOME:-$HOME/Android/Sdk}/platform-tools/adb install -r -d src-tauri/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk",
    "test:android": "npm run test:android:build && npm run test:android:install && vitest run --config vitest.android.config.ts",
    "test:android:bash": "npm run test:android:build && npm run test:android:install && vitest run --config vitest.android.config.ts tests/android/bash.spec.ts",
    "test:android:deep-link": "npm run test:android:build && npm run test:android:install && vitest run --config vitest.android.config.ts tests/android/deep-link.spec.ts"
  },
  ```

- [ ] **Step 2: Run the unit test suite to confirm nothing broke**

  ```bash
  npm test
  ```

  Expected: all tests pass, zero failures.

- [ ] **Step 3: Commit**

  ```bash
  git add package.json
  git commit -m "feat(wasm): add wasm:prepare script; wire into android pre-hooks"
  ```

---

### Task 4: Update `build-apk.yml`

**Files:**
- Modify: `.github/workflows/build-apk.yml`

- [ ] **Step 1: Add `wasm32-wasip1` to the Rust targets**

  Find the step (around line 33):
  ```yaml
      - name: Set up Rust + Android 64-bit targets only
        uses: dtolnay/rust-toolchain@stable
        with:
          targets: aarch64-linux-android,x86_64-linux-android
  ```

  Change `targets` to:
  ```yaml
      - name: Set up Rust + Android 64-bit targets only
        uses: dtolnay/rust-toolchain@stable
        with:
          targets: aarch64-linux-android,x86_64-linux-android,wasm32-wasip1
  ```

- [ ] **Step 2: Add the `wasm-built` cache step**

  After the existing `Cache WASM bundle` step (which ends around line 52), insert a new step:

  ```yaml
      - name: Cache built WASM utilities
        uses: actions/cache@v5
        with:
          path: |
            src-tauri/resources/wasm/findutils.wasm
            src-tauri/resources/wasm/findutils.wasm.stamp
            src-tauri/resources/wasm/diffutils.wasm
            src-tauri/resources/wasm/diffutils.wasm.stamp
            ~/.cache/pidroid-wasm-build
            ~/.cargo/registry
            ~/.cargo/git
          key: wasm-built-${{ runner.os }}-${{ hashFiles('scripts/build-wasm-utils.sh') }}
  ```

- [ ] **Step 3: Change the fetch step to `wasm:prepare`**

  Find:
  ```yaml
      - name: Fetch WASM bundle
        run: npm run wasm:fetch
  ```

  Change to:
  ```yaml
      - name: Prepare WASM bundle
        run: npm run wasm:prepare
  ```

- [ ] **Step 4: Verify the final step order in `build-apk.yml`**

  The steps in the `build-apk` job should now follow this sequence:

  1. `actions/checkout@v6`
  2. Set up Node
  3. Install npm deps
  4. Set up Rust + Android 64-bit targets only (now includes `wasm32-wasip1`)
  5. Set up JDK 21
  6. Set up Android SDK
  7. Cache WASM bundle (existing, keyed on `bundle.lock.json`)
  8. **Cache built WASM utilities** (new, keyed on `build-wasm-utils.sh` hash)
  9. **Prepare WASM bundle** (was: Fetch WASM bundle)
  10. Determine version (for tagged releases)
  11. Initialize Tauri Android project
  12. Build debug APK
  13. Locate APK / Upload / Release steps

- [ ] **Step 5: Commit**

  ```bash
  git add .github/workflows/build-apk.yml
  git commit -m "ci(build-apk): add wasm32-wasip1 target and built-utils cache"
  ```

---

### Task 5: Update `android.yml`

**Files:**
- Modify: `.github/workflows/android.yml`

- [ ] **Step 1: Add `wasm32-wasip1` to the Rust targets**

  Find (around line 40):
  ```yaml
      - name: Set up Rust + Android 64-bit target (emulator)
        uses: dtolnay/rust-toolchain@stable
        with:
          targets: x86_64-linux-android
  ```

  Change to:
  ```yaml
      - name: Set up Rust + Android 64-bit target (emulator)
        uses: dtolnay/rust-toolchain@stable
        with:
          targets: x86_64-linux-android,wasm32-wasip1
  ```

- [ ] **Step 2: Add the `wasm-built` cache step**

  After the existing `Cache cargo + WASM bundle` step (which ends around line 53), insert:

  ```yaml
      - name: Cache built WASM utilities
        uses: actions/cache@v5
        with:
          path: |
            src-tauri/resources/wasm/findutils.wasm
            src-tauri/resources/wasm/findutils.wasm.stamp
            src-tauri/resources/wasm/diffutils.wasm
            src-tauri/resources/wasm/diffutils.wasm.stamp
            ~/.cache/pidroid-wasm-build
            ~/.cargo/registry
            ~/.cargo/git
          key: wasm-built-${{ runner.os }}-${{ hashFiles('scripts/build-wasm-utils.sh') }}
  ```

- [ ] **Step 3: Change the fetch step to `wasm:prepare`**

  Find:
  ```yaml
      - name: Fetch WASM bundle
        run: npm run wasm:fetch
  ```

  Change to:
  ```yaml
      - name: Prepare WASM bundle
        run: npm run wasm:prepare
  ```

- [ ] **Step 4: Verify the final step order in `android.yml`**

  Steps should now follow:

  1. `actions/checkout@v6` (with lfs: true)
  2. Free disk space
  3. Set up Node
  4. Install npm deps
  5. Set up Rust + Android 64-bit target (now includes `wasm32-wasip1`)
  6. Cache cargo + WASM bundle (existing)
  7. **Cache built WASM utilities** (new)
  8. **Prepare WASM bundle** (was: Fetch WASM bundle)
  9. Set up JDK 21
  10. Set up Android SDK
  11. Enable KVM
  12. Stage WebView APK / Write emulator script / Run android suite

- [ ] **Step 5: Commit**

  ```bash
  git add .github/workflows/android.yml
  git commit -m "ci(android): add wasm32-wasip1 target and built-utils cache"
  ```

---

### Task 6: Run the unit test suite and verify the full change

**Files:** none (verification only)

- [ ] **Step 1: Run the unit test suite**

  ```bash
  npm test
  ```

  Expected: all tests pass, zero failures.

- [ ] **Step 2: Verify `wasm:prepare` dry-run with skipping**

  Ensure stamp files exist from Task 1, then run:

  ```bash
  npm run wasm:prepare 2>&1
  ```

  Expected output contains:
  - `fetch-wasm-bundle`: skipping wash.wasm and coreutils.wasm (hash match)
  - `build-wasm-utils`: `findutils: up-to-date (v0.8.0), skipping`
  - `build-wasm-utils`: `diffutils: up-to-date (v0.5.0), skipping`

  The whole command should complete in a few seconds.

- [ ] **Step 3: Verify stamp version mismatch triggers a rebuild**

  Corrupt one stamp to simulate a version bump:

  ```bash
  echo "v0.7.0" > src-tauri/resources/wasm/findutils.wasm.stamp
  bash scripts/build-wasm-utils.sh 2>&1 | grep -E "skipping|Building|written"
  ```

  Expected: `diffutils` skips, `findutils` rebuilds and prints `written to ...`.
  After the run, verify the stamp is corrected:

  ```bash
  cat src-tauri/resources/wasm/findutils.wasm.stamp
  # Expected: v0.8.0
  ```

- [ ] **Step 4: Verify `prebuild` still only runs `wasm:fetch` (not `wasm:build-utils`)**

  ```bash
  npm run prebuild 2>&1 | grep "build-wasm-utils\|wasm:build"
  ```

  Expected: no output (the build-utils script does not run for the desktop build).
