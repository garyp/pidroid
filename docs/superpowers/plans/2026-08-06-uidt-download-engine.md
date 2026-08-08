# UIDT Download Engine Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace `tauri-plugin-file-downloader`'s Android transfer engine (currently `DownloadManager`) with a custom UIDT-based engine (hand-rolled OkHttp with real Range/`If-Range` resume), running in an isolated `:downloader` process, communicating with the main process over a Messenger-based bound-service IPC.

**Architecture:** A new `:downloader` Android process hosts `DownloadEngine` (a process-local singleton owning the OkHttp transfer loop, `DownloadRequestStore`, and classification), fronted by two Android components in that same process: `DownloadUidtJobService` (the UIDT `JobService` entry point JobScheduler calls) and `DownloadEngineBindService` (a plain bound `Service` exposing a `Messenger` for the main process to talk to). `DownloaderPlugin.kt` in the main process shrinks to a thin IPC client that binds to `DownloadEngineBindService`, forwards commands, and relays events back across the existing (unchanged) Rust `Channel<DownloadEvent>` boundary.

**Tech Stack:** Kotlin (Android, coroutines, OkHttp, `android.app.job.JobScheduler`, `Messenger`/`Handler` IPC), Rust (Tauri plugin commands), TypeScript (guest-js bindings, React UI), Vitest, Playwright, Android emulator (`tests/android/*.spec.ts`), new: Kotlin JUnit unit tests.

## Global Constraints

- `minSdk` = 34 everywhere it's declared (UIDT floor). Target device (Pixel 10 Pro) ships API 36 — no compatibility fallback needed.
- This work lands on the currently open PR #104 branch (`claude/model-download-mobile-data-2wh7fn`), on top of the existing classification/persistence/`forceResume` redesign already on that branch. Do not re-implement that prior work — extend/replace it in place per each task below.
- The plugin remains "standalone-extractable": no PiDroid-specific imports in `src-tauri/plugins/tauri-plugin-file-downloader/`. New manifest entries (the `:downloader` process, the two new services, UIDT permissions) belong in the plugin's own `AndroidManifest.xml`, not the app's shadow manifest — mirrors how this plugin has always declared its own needs independently of the consuming app.
- Status enum is `"running" | "queued" | "retrying" | "blocked_metered" | "blocked_no_network" | "complete" | "failed"` — `"blocked_size_cap"` is REMOVED (no equivalent once the engine controls metered-eligibility itself before every attempt; see spec §Wire contract changes).
- `forceResume` now means true, non-destructive Range-based resume. A new `forceRestart` command is added for the explicit discard-and-restart-from-zero case (data-loss warning stays, now scoped to `forceRestart` only).
- `DownloadEvent.bytesDownloaded`/`totalBytes` must be populated throughout an active transfer, not just at completion.
- Per `AGENTS.md`, any task touching `src-tauri/src/**`, `src-tauri/plugins/**` Kotlin, or the worker-adjacent plugin surface requires Android verification before being marked done. In this sandbox (no `/dev/kvm`), the real ceiling is `cargo check --target aarch64-linux-android` + `npm run test:android:build` (Kotlin/Gradle compile) + the new Kotlin JUnit unit tests (these DO run without an emulator — plain JVM). The full `npm run test:android` emulator suite is expected to report BLOCKED in this sandbox, same as it did for the prior PR #104 work — do not treat that as a task failure, but do not skip attempting it either.
- Follow existing code conventions in this plugin: extensive rationale comments explaining *why* (not what), `applicationContext` only (never hold an `Activity`), fail-closed error handling, no dynamic imports without justification (TS side).

---

## File Structure

New files:
- `src-tauri/plugins/tauri-plugin-file-downloader/android/src/main/java/app/pidroid/plugins/downloader/DownloadIpcProtocol.kt` — shared `Message.what`/Bundle-key constants (Task 2).
- `.../downloader/RangeResume.kt` — pure Range/`If-Range` decision functions (Task 2).
- `.../downloader/Classification.kt` — pure status-classification decision function (Task 2).
- `.../downloader/DownloadRequestStore.kt` — persistence, moved out of `DownloaderPlugin.kt` and extended (Task 3).
- `.../downloader/DownloadEngine.kt` — the transfer loop + orchestration singleton (Task 4).
- `.../downloader/DownloadUidtJobService.kt` — UIDT `JobService` entry point (Task 5).
- `.../downloader/DownloadEngineBindService.kt` — Messenger-bound `Service` (Task 5).
- `src-tauri/plugins/tauri-plugin-file-downloader/android/src/test/java/app/pidroid/plugins/downloader/RangeResumeTest.kt`, `ClassificationTest.kt` — new JUnit unit tests (Task 2).

Modified files:
- `.../downloader/DownloaderPlugin.kt` — rewritten as a thin IPC client (Task 6).
- `.../android/build.gradle.kts`, `src-tauri/android/app/build.gradle.kts`, `scripts/android-versions.env` — minSdk bump (Task 1); build.gradle.kts also gains OkHttp + JUnit deps (Tasks 2, 4).
- `.../android/src/main/AndroidManifest.xml` — new process/services/permissions (Task 5).
- `src-tauri/plugins/tauri-plugin-file-downloader/src/models.rs`, `lib.rs`, `mobile.rs`, `desktop.rs` — `forceRestart` command, drop `blocked_size_cap` from doc comments (Task 7).
- `src-tauri/plugins/tauri-plugin-file-downloader/guest-js/index.ts` — `forceRestart` export, status union update (Task 7).
- `src/ui/LocalModelSection.tsx` — drop `blocked_size_cap`, add `forceRestart` handler + UI (Task 8).
- `tests/local-model-force-cellular.test.tsx` — updated for new behavior (Task 8).
- `tests/e2e/fixtures/tauri-mock.ts`, `tests/e2e/local-model-settings.spec.ts` — updated (Task 9).
- `tests/android/file-downloader.spec.ts`, `tests/android/helpers/emulator.ts` — updated/extended (Task 10).

---

### Task 1: Bump minSdk to 34

**Files:**
- Modify: `src-tauri/plugins/tauri-plugin-file-downloader/android/build.gradle.kts:16`
- Modify: `src-tauri/android/app/build.gradle.kts:59`
- Modify: `scripts/android-versions.env`
- Test: `tests/android-versions-consistency.test.ts` (existing — verifies these stay in sync, no changes needed to the test itself)

**Interfaces:**
- Produces: `ANDROID_MIN_SDK=34` as the value every later task's manifest/Gradle work assumes is already in place.

- [ ] **Step 1: Update the plugin's build.gradle.kts**

In `src-tauri/plugins/tauri-plugin-file-downloader/android/build.gradle.kts`, change:
```kotlin
        minSdk = 28
```
to:
```kotlin
        // UIDT (JobInfo.setUserInitiated) requires API 34+. Bumped from 28 —
        // PiDroid targets Pixel 10 Pro (API 36) only, well above this floor.
        // Must equal minSdk in the app module and ANDROID_MIN_SDK in
        // scripts/android-versions.env (enforced by
        // tests/android-versions-consistency.test.ts).
        minSdk = 34
```

- [ ] **Step 2: Update the app module's build.gradle.kts**

In `src-tauri/android/app/build.gradle.kts`, find `minSdk = 28` (around line 59) and change it to `minSdk = 34`.

- [ ] **Step 3: Update scripts/android-versions.env**

Find `ANDROID_MIN_SDK=28` and change it to `ANDROID_MIN_SDK=34`. Leave the surrounding comment block as-is (it already documents why this must match).

- [ ] **Step 4: Run the consistency test**

Run: `npx vitest run tests/android-versions-consistency.test.ts`
Expected: PASS (all three values now agree at 34).

- [ ] **Step 5: Run a host-side cargo check to confirm nothing else hardcodes the old minSdk**

Run: `cd src-tauri && cargo check --target aarch64-linux-android 2>&1 | tail -30` (requires the Android toolchain — if `source scripts/android-env.sh` hasn't been run yet this session, run `bash scripts/setup-android-env.sh` first per AGENTS.md's "Toolchain missing?" section, then `source scripts/android-env.sh`).
Expected: compiles clean, no minSdk-related errors.

- [ ] **Step 6: Commit**

```bash
git add src-tauri/plugins/tauri-plugin-file-downloader/android/build.gradle.kts src-tauri/android/app/build.gradle.kts scripts/android-versions.env
git commit -m "Bump minSdk to 34 for UIDT (User-Initiated Data Transfer)"
```

---

### Task 2: IPC protocol constants + pure Range-resume/classification decision logic + JUnit test infra

This is the plugin's first Kotlin JUnit unit-test infrastructure — see the design spec's Testing Strategy. These functions take only plain Kotlin types (no `android.*` framework types), so they run on a plain JVM via `./gradlew testDebugUnitTest`, no emulator needed.

**Files:**
- Create: `src-tauri/plugins/tauri-plugin-file-downloader/android/src/main/java/app/pidroid/plugins/downloader/DownloadIpcProtocol.kt`
- Create: `src-tauri/plugins/tauri-plugin-file-downloader/android/src/main/java/app/pidroid/plugins/downloader/RangeResume.kt`
- Create: `src-tauri/plugins/tauri-plugin-file-downloader/android/src/main/java/app/pidroid/plugins/downloader/Classification.kt`
- Create: `src-tauri/plugins/tauri-plugin-file-downloader/android/src/test/java/app/pidroid/plugins/downloader/RangeResumeTest.kt`
- Create: `src-tauri/plugins/tauri-plugin-file-downloader/android/src/test/java/app/pidroid/plugins/downloader/ClassificationTest.kt`
- Modify: `src-tauri/plugins/tauri-plugin-file-downloader/android/build.gradle.kts` (add `testImplementation("junit:junit:4.13.2")`)

**Interfaces:**
- Produces (consumed by Task 4's `DownloadEngine`): `data class ResumeState(val bytesDownloaded: Long, val validator: String?)`, `fun buildResumeHeaders(state: ResumeState?): Map<String, String>`, `enum class ResumeOutcome { FRESH_DOWNLOAD, RESUMED }`, `fun interpretResumeResponse(responseCode: Int, requestedResume: Boolean): ResumeOutcome`, `enum class MeteredAvailability { UNMETERED_AVAILABLE, METERED_ONLY, NO_NETWORK }`, `enum class TransferPhase { RUNNING, NOT_ATTEMPTED, FAILED_ATTEMPT, COMPLETE, PERMANENT_FAILURE }`, `fun classify(phase: TransferPhase, allowMetered: Boolean, metered: MeteredAvailability): String`.
- Produces (consumed by Tasks 5 and 6, both processes): `object DownloadIpcProtocol` with the `Message.what` command/event constants and Bundle key constants listed in Step 1 below.

- [ ] **Step 1: Write the IPC protocol constants**

Create `DownloadIpcProtocol.kt`:
```kotlin
package app.pidroid.plugins.downloader

/**
 * The Messenger IPC contract between the main process's `DownloaderPlugin`
 * (client) and the `:downloader` process's `DownloadEngineBindService`
 * (server). Both processes load this SAME object from the SAME classes.dex
 * (one APK, two process instances) so the integer `what` constants below
 * are guaranteed to agree without any cross-process schema negotiation —
 * this is why a plain Kotlin object works here instead of AIDL.
 *
 * Every message carries its payload in `Message.data` (a `Bundle`) rather
 * than `Message.obj`, because `obj` is not guaranteed to survive a
 * cross-process `Messenger` send (only `Parcelable`/primitive extras in a
 * `Bundle` reliably do).
 */
object DownloadIpcProtocol {
    // ---- Commands: main process -> :downloader process ----
    const val CMD_START_DOWNLOAD = 1
    const val CMD_FORCE_RESUME = 2
    const val CMD_FORCE_RESTART = 3
    const val CMD_CANCEL_DOWNLOAD = 4
    const val CMD_REMOVE_DOWNLOAD = 5
    /** Requests an immediate EVT_SNAPSHOT reply — sent once right after a
     * successful bind, covering app-relaunch reattachment (this replaces
     * PR #104's listDownloads()-based boot-reattach path). */
    const val CMD_REQUEST_SNAPSHOT = 6

    // ---- Events: :downloader process -> main process ----
    /** One DownloadEvent (a single download's current state). */
    const val EVT_DOWNLOAD_EVENT = 101
    /** Full DownloadEntry[] snapshot, sent in reply to CMD_REQUEST_SNAPSHOT. */
    const val EVT_SNAPSHOT = 102
    /** Reply to CMD_START_DOWNLOAD/CMD_FORCE_RESUME/CMD_FORCE_RESTART carrying
     * the new downloadId on success. */
    const val EVT_COMMAND_RESULT = 103
    /** Reply to any command that failed synchronously (e.g. no persisted
     * metadata for a forceResume/forceRestart target). */
    const val EVT_COMMAND_ERROR = 104

    // ---- Bundle keys ----
    const val KEY_DOWNLOAD_ID = "downloadId"
    const val KEY_URL = "url"
    const val KEY_RELATIVE_PATH = "relativePath"
    /** A Bundle of String->String, set via Bundle.putBundle. */
    const val KEY_HEADERS = "headers"
    const val KEY_ALLOW_METERED = "allowMetered"
    const val KEY_TITLE = "title"
    const val KEY_DESCRIPTION = "description"
    const val KEY_STATUS = "status"
    const val KEY_BYTES_DOWNLOADED = "bytesDownloaded"
    const val KEY_TOTAL_BYTES = "totalBytes"
    const val KEY_REASON = "reason"
    const val KEY_ABSOLUTE_PATH = "absolutePath"
    const val KEY_ERROR_MESSAGE = "errorMessage"
    /** An ArrayList<Bundle> (each a DownloadEntry-shaped Bundle using the
     * keys above minus KEY_REASON), set via Bundle.putParcelableArrayList. */
    const val KEY_ENTRIES = "entries"
}
```

- [ ] **Step 2: Write the failing RangeResume tests**

Create `android/src/test/java/app/pidroid/plugins/downloader/RangeResumeTest.kt`:
```kotlin
package app.pidroid.plugins.downloader

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class RangeResumeTest {
    @Test
    fun `no resume state produces no headers`() {
        assertEquals(emptyMap<String, String>(), buildResumeHeaders(null))
    }

    @Test
    fun `zero bytes downloaded produces no headers`() {
        assertEquals(emptyMap<String, String>(), buildResumeHeaders(ResumeState(0, "etag-1")))
    }

    @Test
    fun `partial bytes with a validator sends both Range and If-Range`() {
        val headers = buildResumeHeaders(ResumeState(12345, "etag-1"))
        assertEquals("bytes=12345-", headers["Range"])
        assertEquals("etag-1", headers["If-Range"])
    }

    @Test
    fun `partial bytes with no validator sends Range only`() {
        val headers = buildResumeHeaders(ResumeState(500, null))
        assertEquals("bytes=500-", headers["Range"])
        assertTrue(!headers.containsKey("If-Range"))
    }

    @Test
    fun `206 while requesting resume is interpreted as RESUMED`() {
        assertEquals(ResumeOutcome.RESUMED, interpretResumeResponse(206, requestedResume = true))
    }

    @Test
    fun `200 while requesting resume is interpreted as FRESH_DOWNLOAD (validator mismatch or no range support)`() {
        assertEquals(ResumeOutcome.FRESH_DOWNLOAD, interpretResumeResponse(200, requestedResume = true))
    }

    @Test
    fun `200 for an ordinary (non-resuming) request is FRESH_DOWNLOAD`() {
        assertEquals(ResumeOutcome.FRESH_DOWNLOAD, interpretResumeResponse(200, requestedResume = false))
    }

    @Test
    fun `206 without having requested resume is still treated as FRESH_DOWNLOAD (defensive — should not happen)`() {
        assertEquals(ResumeOutcome.FRESH_DOWNLOAD, interpretResumeResponse(206, requestedResume = false))
    }
}
```

- [ ] **Step 3: Run it to verify it fails to compile (RangeResume.kt doesn't exist yet)**

Run: `cd src-tauri/plugins/tauri-plugin-file-downloader/android && ./gradlew testDebugUnitTest --tests "app.pidroid.plugins.downloader.RangeResumeTest"` (if this plugin has no standalone Gradle wrapper, run from the app module instead: `cd src-tauri/gen/android && ./gradlew :tauri-plugin-file-downloader:testDebugUnitTest --tests "app.pidroid.plugins.downloader.RangeResumeTest"` — `npm run android:init` must have been run first per AGENTS.md so `gen/android` exists).
Expected: FAIL — unresolved references `ResumeState`/`buildResumeHeaders`/etc.

- [ ] **Step 4: Add the JUnit test dependency**

In `src-tauri/plugins/tauri-plugin-file-downloader/android/build.gradle.kts`, add to the `dependencies` block:
```kotlin
    testImplementation("junit:junit:4.13.2")
```

- [ ] **Step 5: Implement RangeResume.kt**

Create `RangeResume.kt`:
```kotlin
package app.pidroid.plugins.downloader

/**
 * Persisted resume state for one download's next transfer attempt.
 * `bytesDownloaded <= 0` or a wholly absent `ResumeState` both mean "no
 * partial file — download from scratch."
 */
data class ResumeState(val bytesDownloaded: Long, val validator: String?)

/**
 * Builds the request headers for one transfer attempt. Empty map for a
 * fresh (non-resuming) download.
 *
 * Always sends `If-Range` alongside `Range` when a validator (`ETag` or
 * `Last-Modified`, whichever the previous response provided) is known —
 * this lets the SERVER resolve "did the file change since we paused" in
 * the SAME round trip: it honors the partial range (206) only if the
 * validator still matches, and falls back to the whole file (200)
 * otherwise. No separate validator-mismatch-detection step is needed on
 * our side; see `interpretResumeResponse`.
 */
fun buildResumeHeaders(state: ResumeState?): Map<String, String> {
    if (state == null || state.bytesDownloaded <= 0) return emptyMap()
    val headers = mutableMapOf("Range" to "bytes=${state.bytesDownloaded}-")
    if (state.validator != null) headers["If-Range"] = state.validator
    return headers
}

/** What a completed HTTP response means for the partial file already on
 * disk (if any). */
enum class ResumeOutcome {
    /** This response body IS the complete file from byte 0 — either this
     * was never a resume attempt, or the server rejected the resume
     * (validator mismatch / no range support). Discard any existing
     * partial file before writing. */
    FRESH_DOWNLOAD,
    /** The server honored the Range/If-Range request — append this
     * response body to the existing partial file. */
    RESUMED,
}

/**
 * Decides which of the two cases above applies, purely from the HTTP
 * response code and whether this attempt asked for a resume.
 *
 * `requestedResume` is true iff `buildResumeHeaders` returned a non-empty
 * map for this attempt. A response code other than 200/206 is a transfer
 * failure the caller handles before ever reaching this function — it is
 * not this function's concern.
 */
fun interpretResumeResponse(responseCode: Int, requestedResume: Boolean): ResumeOutcome =
    if (responseCode == 206 && requestedResume) ResumeOutcome.RESUMED else ResumeOutcome.FRESH_DOWNLOAD
```

- [ ] **Step 6: Run RangeResumeTest again to verify it passes**

Run: `./gradlew :tauri-plugin-file-downloader:testDebugUnitTest --tests "app.pidroid.plugins.downloader.RangeResumeTest"` (from `src-tauri/gen/android`, as in Step 3).
Expected: PASS, all 8 tests green.

- [ ] **Step 7: Write the failing Classification tests**

Create `android/src/test/java/app/pidroid/plugins/downloader/ClassificationTest.kt`:
```kotlin
package app.pidroid.plugins.downloader

import org.junit.Assert.assertEquals
import org.junit.Test

class ClassificationTest {
    @Test
    fun `COMPLETE is always complete regardless of network`() {
        for (metered in MeteredAvailability.entries) {
            for (allow in listOf(true, false)) {
                assertEquals("complete", classify(TransferPhase.COMPLETE, allow, metered))
            }
        }
    }

    @Test
    fun `PERMANENT_FAILURE is always failed regardless of network`() {
        for (metered in MeteredAvailability.entries) {
            for (allow in listOf(true, false)) {
                assertEquals("failed", classify(TransferPhase.PERMANENT_FAILURE, allow, metered))
            }
        }
    }

    @Test
    fun `RUNNING is always running regardless of network`() {
        for (metered in MeteredAvailability.entries) {
            for (allow in listOf(true, false)) {
                assertEquals("running", classify(TransferPhase.RUNNING, allow, metered))
            }
        }
    }

    @Test
    fun `NOT_ATTEMPTED with no network is blocked_no_network regardless of allowMetered`() {
        assertEquals("blocked_no_network", classify(TransferPhase.NOT_ATTEMPTED, true, MeteredAvailability.NO_NETWORK))
        assertEquals("blocked_no_network", classify(TransferPhase.NOT_ATTEMPTED, false, MeteredAvailability.NO_NETWORK))
    }

    @Test
    fun `FAILED_ATTEMPT with no network is blocked_no_network regardless of allowMetered`() {
        assertEquals("blocked_no_network", classify(TransferPhase.FAILED_ATTEMPT, true, MeteredAvailability.NO_NETWORK))
        assertEquals("blocked_no_network", classify(TransferPhase.FAILED_ATTEMPT, false, MeteredAvailability.NO_NETWORK))
    }

    @Test
    fun `metered-only network blocks a request that disallows metered`() {
        assertEquals("blocked_metered", classify(TransferPhase.NOT_ATTEMPTED, false, MeteredAvailability.METERED_ONLY))
        assertEquals("blocked_metered", classify(TransferPhase.FAILED_ATTEMPT, false, MeteredAvailability.METERED_ONLY))
    }

    @Test
    fun `metered-only network with allowMetered=true is queued when not yet attempted`() {
        assertEquals("queued", classify(TransferPhase.NOT_ATTEMPTED, true, MeteredAvailability.METERED_ONLY))
    }

    @Test
    fun `metered-only network with allowMetered=true is retrying after a failed attempt`() {
        assertEquals("retrying", classify(TransferPhase.FAILED_ATTEMPT, true, MeteredAvailability.METERED_ONLY))
    }

    @Test
    fun `unmetered available is queued when not yet attempted, regardless of allowMetered`() {
        assertEquals("queued", classify(TransferPhase.NOT_ATTEMPTED, true, MeteredAvailability.UNMETERED_AVAILABLE))
        assertEquals("queued", classify(TransferPhase.NOT_ATTEMPTED, false, MeteredAvailability.UNMETERED_AVAILABLE))
    }

    @Test
    fun `unmetered available is retrying after a failed attempt, regardless of allowMetered`() {
        assertEquals("retrying", classify(TransferPhase.FAILED_ATTEMPT, true, MeteredAvailability.UNMETERED_AVAILABLE))
        assertEquals("retrying", classify(TransferPhase.FAILED_ATTEMPT, false, MeteredAvailability.UNMETERED_AVAILABLE))
    }
}
```

- [ ] **Step 8: Run it to verify it fails to compile**

Run: `./gradlew :tauri-plugin-file-downloader:testDebugUnitTest --tests "app.pidroid.plugins.downloader.ClassificationTest"`
Expected: FAIL — unresolved references.

- [ ] **Step 9: Implement Classification.kt**

Create `Classification.kt`:
```kotlin
package app.pidroid.plugins.downloader

/** Live network state relevant to a metered-sensitive download, as read
 * from `ConnectivityManager` — decoupled into a plain enum here so
 * `classify` stays framework-free and unit-testable. */
enum class MeteredAvailability { UNMETERED_AVAILABLE, METERED_ONLY, NO_NETWORK }

/** One download's transfer state as tracked by `DownloadEngine`, decoupled
 * from any Android framework type for the same reason. */
enum class TransferPhase {
    /** Never attempted yet (freshly started, or engine restarted and
     * hasn't re-attempted this download this session). */
    NOT_ATTEMPTED,
    /** An OkHttp call is currently streaming. */
    RUNNING,
    /** The most recent attempt failed with a retryable error (network
     * I/O exception, 5xx, timeout) — not yet re-attempted. */
    FAILED_ATTEMPT,
    COMPLETE,
    /** The most recent attempt failed with a non-retryable error (e.g. a
     * 4xx client error, or the engine's own max-retry-count exceeded). */
    PERMANENT_FAILURE,
}

/**
 * Decides the app-facing status string for one download. Called before
 * every attempt (the design spec's "pre-attempt check": skip the network
 * call entirely if the current network can't satisfy this request) and
 * again after any failure to decide whether to report a live retry or a
 * network-based block.
 *
 * "blocked_size_cap" (present in PR #104's DownloadManager-based
 * classifyStatus) has NO equivalent here — see the design spec's Wire
 * Contract Changes: that value represented DownloadManager's own internal
 * size-over-mobile auto-cap, a mechanism specific to DownloadManager's own
 * queueing that a self-implemented engine has no analog for.
 */
fun classify(phase: TransferPhase, allowMetered: Boolean, metered: MeteredAvailability): String = when (phase) {
    TransferPhase.COMPLETE -> "complete"
    TransferPhase.PERMANENT_FAILURE -> "failed"
    TransferPhase.RUNNING -> "running"
    TransferPhase.NOT_ATTEMPTED, TransferPhase.FAILED_ATTEMPT -> when (metered) {
        MeteredAvailability.NO_NETWORK -> "blocked_no_network"
        MeteredAvailability.METERED_ONLY -> if (allowMetered) retryOrQueued(phase) else "blocked_metered"
        MeteredAvailability.UNMETERED_AVAILABLE -> retryOrQueued(phase)
    }
}

private fun retryOrQueued(phase: TransferPhase): String =
    if (phase == TransferPhase.FAILED_ATTEMPT) "retrying" else "queued"
```

- [ ] **Step 10: Run both test files to verify everything passes**

Run: `./gradlew :tauri-plugin-file-downloader:testDebugUnitTest --tests "app.pidroid.plugins.downloader.RangeResumeTest" --tests "app.pidroid.plugins.downloader.ClassificationTest"`
Expected: PASS, all 19 tests green (8 + 11).

- [ ] **Step 11: Commit**

```bash
git add src-tauri/plugins/tauri-plugin-file-downloader/android/
git commit -m "Add IPC protocol constants and pure Range-resume/classification decision logic with JUnit tests"
```

---

### Task 3: Relocate and extend DownloadRequestStore

**Files:**
- Create: `src-tauri/plugins/tauri-plugin-file-downloader/android/src/main/java/app/pidroid/plugins/downloader/DownloadRequestStore.kt` (moved out of `DownloaderPlugin.kt`, extended)
- Modify: `src-tauri/plugins/tauri-plugin-file-downloader/android/src/main/java/app/pidroid/plugins/downloader/DownloaderPlugin.kt` (remove the `DownloadRequestStore`/`DownloadRequestMetadata` classes — they move to the new file; the rest of this file is rewritten wholesale in Task 6, so it is fine for it to be temporarily non-compiling as a standalone plugin between Task 3 and Task 6 as long as the whole plugin module still builds — see Step 4's scope note)

**Interfaces:**
- Consumes: nothing new.
- Produces (consumed by Task 4's `DownloadEngine`): `data class DownloadRequestMetadata(val url: String, val relativePath: String, val headers: Map<String, String>?, val allowMetered: Boolean, val title: String?, val description: String?, val bytesDownloaded: Long, val validator: String?)`, `class DownloadRequestStore(ctx: Context) { fun put(downloadId: Long, metadata: DownloadRequestMetadata); fun get(downloadId: Long): DownloadRequestMetadata?; fun remove(downloadId: Long); fun sweepOrphans(liveDownloadIds: Set<Long>); fun updateProgress(downloadId: Long, bytesDownloaded: Long, validator: String?) }`.

- [ ] **Step 1: Create DownloadRequestStore.kt with the extended metadata shape**

Move `DownloadRequestMetadata` and `DownloadRequestStore` out of `DownloaderPlugin.kt` verbatim, into a new `DownloadRequestStore.kt`, with these changes: add `bytesDownloaded: Long = 0` and `validator: String? = null` fields to `DownloadRequestMetadata`; add an `updateProgress` method; update `toJson`/`fromJson` for the two new fields.

```kotlin
package app.pidroid.plugins.downloader

import android.content.Context
import android.content.SharedPreferences
import java.util.concurrent.ConcurrentHashMap
import org.json.JSONObject

/**
 * Everything the engine needs to remember about one download in order to
 * (a) classify it correctly (`allowMetered`), (b) recreate the request for
 * `forceRestart` (everything else), and (c) resume it for `forceResume`
 * (`bytesDownloaded` + `validator`, added for the UIDT engine — see the
 * design spec's Transfer Engine section). Persisted via
 * `DownloadRequestStore` so all of this keeps working across an app
 * restart, device reboot, or the `:downloader` process being force-stopped
 * independently of the main process.
 */
data class DownloadRequestMetadata(
    val url: String,
    val relativePath: String,
    val headers: Map<String, String>?,
    val allowMetered: Boolean,
    val title: String?,
    val description: String?,
    /** Bytes of the temp file already on disk for this download, as of
     * the last throttled persist (see DownloadEngine's progress-persist
     * throttle) — NOT necessarily exactly what's on disk right this
     * instant. A process kill loses at most a few seconds/MB of resume
     * precision, never correctness: `forceResume` just re-requests from a
     * slightly earlier offset than the true one, and the server's
     * response (206 vs 200) is still the authority on whether that offset
     * is valid at all. */
    val bytesDownloaded: Long = 0,
    /** The `ETag` or `Last-Modified` value from the response that produced
     * the bytes already on disk, used as `If-Range` on the next resume
     * attempt. Null if the server sent neither (resume is still attempted
     * without a validator — see RangeResume.kt's `buildResumeHeaders`). */
    val validator: String? = null,
)

/**
 * Persists per-download request metadata to a private SharedPreferences
 * file, with an in-memory cache. One JSON blob under a single key.
 *
 * Owned by the `:downloader` process (relocated from the main process in
 * this task) — see the design spec's rationale: cross-process
 * SharedPreferences access has real hazards on modern Android
 * (MODE_MULTI_PROCESS has been unreliable/deprecated since N), so a
 * single-owner-process model is safer than shared access. The main
 * process never touches this file directly; it only ever sees this data
 * via the Messenger IPC (DownloadIpcProtocol).
 *
 * Plain Android app-private storage — survives process death AND device
 * reboot. Lost only if the app is uninstalled or its data is cleared.
 */
class DownloadRequestStore(ctx: Context) {
    private val prefs: SharedPreferences =
        ctx.getSharedPreferences("pidroid_downloader_state", Context.MODE_PRIVATE)
    private val cache = ConcurrentHashMap<Long, DownloadRequestMetadata>()

    init {
        val raw = prefs.getString(KEY, null)
        if (raw != null) {
            try {
                val obj = JSONObject(raw)
                for (key in obj.keys()) {
                    cache[key.toLong()] = fromJson(obj.getJSONObject(key))
                }
            } catch (e: Exception) {
                // Corrupt/unreadable persisted state — start empty rather
                // than crash the engine.
            }
        }
    }

    fun put(downloadId: Long, metadata: DownloadRequestMetadata) {
        cache[downloadId] = metadata
        persist()
    }

    fun get(downloadId: Long): DownloadRequestMetadata? = cache[downloadId]

    fun remove(downloadId: Long) {
        if (cache.remove(downloadId) != null) persist()
    }

    /** Updates only the resume-state fields for an in-progress download,
     * called on DownloadEngine's throttled persist cadence (not on every
     * chunk — see the design spec's progress-persistence rationale). */
    fun updateProgress(downloadId: Long, bytesDownloaded: Long, validator: String?) {
        val current = cache[downloadId] ?: return
        cache[downloadId] = current.copy(bytesDownloaded = bytesDownloaded, validator = validator)
        persist()
    }

    /** Drops any persisted entry whose downloadId isn't in `liveDownloadIds`
     * — defensive cleanup for an entry that somehow survived past its
     * download's own removal (e.g. a crash between the two). Called once
     * at DownloadEngine construction. */
    fun sweepOrphans(liveDownloadIds: Set<Long>) {
        val stale = cache.keys.filter { it !in liveDownloadIds }
        if (stale.isEmpty()) return
        stale.forEach { cache.remove(it) }
        persist()
    }

    private fun persist() {
        val obj = JSONObject()
        for ((id, metadata) in cache) {
            obj.put(id.toString(), toJson(metadata))
        }
        prefs.edit().putString(KEY, obj.toString()).apply()
    }

    private fun toJson(m: DownloadRequestMetadata): JSONObject = JSONObject().apply {
        put("url", m.url)
        put("relativePath", m.relativePath)
        put("headers", m.headers?.let { headers -> JSONObject().apply { headers.forEach { (k, v) -> put(k, v) } } } ?: JSONObject.NULL)
        put("allowMetered", m.allowMetered)
        put("title", m.title ?: JSONObject.NULL)
        put("description", m.description ?: JSONObject.NULL)
        put("bytesDownloaded", m.bytesDownloaded)
        put("validator", m.validator ?: JSONObject.NULL)
    }

    private fun fromJson(obj: JSONObject): DownloadRequestMetadata {
        val headersObj = obj.optJSONObject("headers")
        val headers = headersObj?.let { h -> h.keys().asSequence().associateWith { h.getString(it) } }
        return DownloadRequestMetadata(
            url = obj.getString("url"),
            relativePath = obj.getString("relativePath"),
            headers = headers,
            allowMetered = obj.getBoolean("allowMetered"),
            title = if (obj.isNull("title")) null else obj.getString("title"),
            description = if (obj.isNull("description")) null else obj.getString("description"),
            bytesDownloaded = obj.optLong("bytesDownloaded", 0),
            validator = if (obj.isNull("validator") || !obj.has("validator")) null else obj.getString("validator"),
        )
    }

    companion object {
        private const val KEY = "requests"
    }
}
```

- [ ] **Step 2: Remove the old DownloadRequestStore/DownloadRequestMetadata classes from DownloaderPlugin.kt**

Delete the `DownloadRequestMetadata` data class (old lines 134-141) and the `DownloadRequestStore` class (old lines 166-247) from `DownloaderPlugin.kt`. Leave everything else in that file as-is for now — Task 6 rewrites the rest of it.

- [ ] **Step 3: Verify the new file compiles standalone**

Run: `./gradlew :tauri-plugin-file-downloader:compileDebugKotlin 2>&1 | head -60` (from `src-tauri/gen/android`). This is EXPECTED to still show errors from `DownloaderPlugin.kt` referencing the now-removed classes (it isn't rewritten until Task 6) — confirm the errors are ONLY in `DownloaderPlugin.kt` and reference the moved types, not new syntax errors in `DownloadRequestStore.kt` itself.

- [ ] **Step 4: Scope note — do not attempt a green build after this task**

This task deliberately leaves the plugin module non-compiling (`DownloaderPlugin.kt` still references the old DownloadManager-based body that Task 6 replaces). Do not spend time patching `DownloaderPlugin.kt` to compile here — Task 4, 5, and 6 build the rest of the engine this file will call into. Record in the SDD ledger that this task's Step 3 compile check is expected-red, scoped to `DownloaderPlugin.kt` only, and move on.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/plugins/tauri-plugin-file-downloader/android/
git commit -m "Relocate DownloadRequestStore to its own file, extend with resume-state fields"
```

---

### Task 4: DownloadEngine — the OkHttp transfer loop

**Files:**
- Create: `src-tauri/plugins/tauri-plugin-file-downloader/android/src/main/java/app/pidroid/plugins/downloader/DownloadEngine.kt`
- Modify: `src-tauri/plugins/tauri-plugin-file-downloader/android/build.gradle.kts` (add OkHttp dependency)

**Interfaces:**
- Consumes: Task 2's `buildResumeHeaders`/`interpretResumeResponse`/`ResumeState`/`ResumeOutcome`/`classify`/`TransferPhase`/`MeteredAvailability`; Task 3's `DownloadRequestStore`/`DownloadRequestMetadata`.
- Produces (consumed by Task 5's `DownloadUidtJobService`/`DownloadEngineBindService` and Task 6's `DownloaderPlugin.kt`):
```kotlin
object DownloadEngine {
    fun init(context: Context)  // idempotent, call before any other method
    fun startDownload(url: String, relativePath: String, headers: Map<String, String>?, allowMetered: Boolean, title: String?, description: String?): Long  // returns new downloadId, schedules the UIDT job
    fun forceResume(downloadId: Long): Long?  // null if no persisted metadata; returns the SAME downloadId (true resume, no cancel/recreate)
    fun forceRestart(downloadId: Long): Long?  // null if no persisted metadata; discards resume state, returns the SAME downloadId
    fun cancelDownload(downloadId: Long)
    fun removeDownload(downloadId: Long)
    fun listDownloads(): List<DownloadEntrySnapshot>
    fun getDownloadsRoot(): File
    fun addListener(listener: (DownloadEventSnapshot) -> Unit)  // DownloadEngineBindService registers here to relay events over Messenger
    fun removeListener(listener: (DownloadEventSnapshot) -> Unit)
}
data class DownloadEventSnapshot(val downloadId: Long, val status: String, val bytesDownloaded: Long, val totalBytes: Long, val reason: String?, val absolutePath: String?)
data class DownloadEntrySnapshot(val downloadId: Long, val status: String, val bytesDownloaded: Long, val totalBytes: Long, val absolutePath: String?)
```

- [ ] **Step 1: Add the OkHttp dependency**

In `src-tauri/plugins/tauri-plugin-file-downloader/android/build.gradle.kts`, add to `dependencies`:
```kotlin
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
```

- [ ] **Step 2: Implement DownloadEngine.kt**

```kotlin
package app.pidroid.plugins.downloader

import android.content.Context
import java.io.File
import java.io.IOException
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import okhttp3.Call
import okhttp3.Callback
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okio.buffer
import okio.sink

data class DownloadEventSnapshot(
    val downloadId: Long,
    val status: String,
    val bytesDownloaded: Long,
    val totalBytes: Long,
    val reason: String?,
    val absolutePath: String?,
)

data class DownloadEntrySnapshot(
    val downloadId: Long,
    val status: String,
    val bytesDownloaded: Long,
    val totalBytes: Long,
    val absolutePath: String?,
)

/**
 * Process-local singleton (lives in the `:downloader` process — see the
 * design spec's Architecture section) owning the OkHttp transfer loop,
 * `DownloadRequestStore`, and classification. `DownloadUidtJobService`
 * (Task 5) calls into this on `onStartJob`; `DownloadEngineBindService`
 * (Task 5) relays this object's events over Messenger to the main
 * process.
 *
 * A plain Kotlin `object` rather than an injected instance: this mirrors
 * `AgentService`'s own use of process-local shared state (see
 * `docs/architecture/foreground-service.md`) — there is exactly one
 * `:downloader` process, so a singleton correctly models "the one engine
 * this process runs," and both `DownloadUidtJobService` and
 * `DownloadEngineBindService` need to reach the SAME in-memory state
 * (in-flight OkHttp `Call`s, listeners) without their own IPC layer
 * between them (they're in the same process — no IPC needed there at
 * all).
 */
object DownloadEngine {
    private lateinit var appContext: Context
    private lateinit var requestStore: DownloadRequestStore
    private val client = OkHttpClient()
    private val scope = CoroutineScope(Dispatchers.IO + SupervisorJob())
    private val listeners = ConcurrentHashMap.newKeySet<(DownloadEventSnapshot) -> Unit>()
    private val activeCalls = ConcurrentHashMap<Long, Call>()
    private val phases = ConcurrentHashMap<Long, TransferPhase>()
    private val totalBytesById = ConcurrentHashMap<Long, Long>()
    private val nextId = AtomicLong(1)
    @Volatile private var initialized = false

    private const val TEMP_SUFFIX = ".pidroid-download-tmp"
    /** Throttle for persisting progress to DownloadRequestStore — see the
     * design spec: a process kill between persists loses at most this
     * much resume precision, never correctness. */
    private const val PROGRESS_PERSIST_INTERVAL_BYTES = 1_000_000L

    fun init(context: Context) {
        if (initialized) return
        synchronized(this) {
            if (initialized) return
            appContext = context.applicationContext
            requestStore = DownloadRequestStore(appContext)
            initialized = true
        }
    }

    fun addListener(listener: (DownloadEventSnapshot) -> Unit) = listeners.add(listener)
    fun removeListener(listener: (DownloadEventSnapshot) -> Unit) { listeners.remove(listener) }

    fun getDownloadsRoot(): File = File(appContext.getExternalFilesDir(null), "downloads")

    fun startDownload(
        url: String,
        relativePath: String,
        headers: Map<String, String>?,
        allowMetered: Boolean,
        title: String?,
        description: String?,
    ): Long {
        val id = nextId.getAndIncrement()
        val metadata = DownloadRequestMetadata(url, relativePath, headers, allowMetered, title, description)
        requestStore.put(id, metadata)
        phases[id] = TransferPhase.NOT_ATTEMPTED
        UidtScheduler.scheduleJob(appContext, id)
        emitCurrentState(id)
        return id
    }

    /** True resume: does NOT touch persisted bytesDownloaded/validator —
     * the next attempt (via UidtScheduler -> attempt()) reads them as-is
     * from requestStore and sends Range/If-Range per RangeResume.kt. */
    fun forceResume(downloadId: Long): Long? {
        if (requestStore.get(downloadId) == null) return null
        phases[downloadId] = TransferPhase.NOT_ATTEMPTED
        UidtScheduler.scheduleJob(appContext, downloadId)
        emitCurrentState(downloadId)
        return downloadId
    }

    /** Discards resume state and the partial temp file, then re-attempts
     * from byte 0 — the data-loss-warning path (see LocalModelSection.tsx
     * Task 8 for the UI-side warning). */
    fun forceRestart(downloadId: Long): Long? {
        val original = requestStore.get(downloadId) ?: return null
        tempFile(original.relativePath).delete()
        requestStore.put(downloadId, original.copy(bytesDownloaded = 0, validator = null))
        phases[downloadId] = TransferPhase.NOT_ATTEMPTED
        UidtScheduler.scheduleJob(appContext, downloadId)
        emitCurrentState(downloadId)
        return downloadId
    }

    fun cancelDownload(downloadId: Long) {
        activeCalls.remove(downloadId)?.cancel()
        requestStore.get(downloadId)?.let { tempFile(it.relativePath).delete() }
        requestStore.remove(downloadId)
        phases.remove(downloadId)
        totalBytesById.remove(downloadId)
        UidtScheduler.cancelJob(appContext, downloadId)
    }

    fun removeDownload(downloadId: Long) = cancelDownload(downloadId)

    fun listDownloads(): List<DownloadEntrySnapshot> =
        (requestStore.allIds() + phases.keys).distinct().mapNotNull { id ->
            val metadata = requestStore.get(id) ?: return@mapNotNull null
            val phase = phases[id] ?: TransferPhase.NOT_ATTEMPTED
            DownloadEntrySnapshot(
                downloadId = id,
                status = classify(phase, metadata.allowMetered, currentMeteredAvailability()),
                bytesDownloaded = metadata.bytesDownloaded,
                totalBytes = totalBytesById[id] ?: 0,
                absolutePath = if (phase == TransferPhase.COMPLETE) finalFile(metadata.relativePath).absolutePath else null,
            )
        }

    /** Called by `DownloadUidtJobService.onStartJob` — runs one attempt
     * (which may itself be a resume) and reports completion back via
     * `onDone` so the caller can call `jobFinished`. */
    fun runJob(downloadId: Long, onDone: () -> Unit) {
        val metadata = requestStore.get(downloadId)
        if (metadata == null) {
            onDone()
            return
        }
        val availability = currentMeteredAvailability()
        if (availability == MeteredAvailability.NO_NETWORK ||
            (availability == MeteredAvailability.METERED_ONLY && !metadata.allowMetered)
        ) {
            // Pre-attempt check (design spec): don't waste a request:
            phases[downloadId] = TransferPhase.NOT_ATTEMPTED
            emitCurrentState(downloadId)
            onDone()
            return
        }
        phases[downloadId] = TransferPhase.RUNNING
        emitCurrentState(downloadId)
        attempt(downloadId, metadata, onDone)
    }

    private fun attempt(downloadId: Long, metadata: DownloadRequestMetadata, onDone: () -> Unit) {
        val dest = finalFile(metadata.relativePath)
        val temp = tempFile(metadata.relativePath)
        dest.parentFile?.mkdirs()
        val resumeState = if (temp.exists() && metadata.bytesDownloaded > 0) {
            ResumeState(metadata.bytesDownloaded, metadata.validator)
        } else {
            null
        }
        val resumeHeaders = buildResumeHeaders(resumeState)
        val requestedResume = resumeHeaders.isNotEmpty()
        val builder = Request.Builder().url(metadata.url)
        metadata.headers?.forEach { (k, v) -> builder.addHeader(k, v) }
        resumeHeaders.forEach { (k, v) -> builder.addHeader(k, v) }
        val call = client.newCall(builder.build())
        activeCalls[downloadId] = call
        call.enqueue(object : Callback {
            override fun onFailure(call: Call, e: IOException) {
                activeCalls.remove(downloadId)
                phases[downloadId] = TransferPhase.FAILED_ATTEMPT
                emitCurrentState(downloadId)
                onDone()
            }

            override fun onResponse(call: Call, response: Response) {
                activeCalls.remove(downloadId)
                try {
                    handleResponse(downloadId, metadata, response, requestedResume, temp, dest)
                } finally {
                    onDone()
                }
            }
        })
    }

    private fun handleResponse(
        downloadId: Long,
        metadata: DownloadRequestMetadata,
        response: Response,
        requestedResume: Boolean,
        temp: File,
        dest: File,
    ) {
        if (!response.isSuccessful) {
            response.close()
            val terminal = response.code in 400..499
            phases[downloadId] = if (terminal) TransferPhase.PERMANENT_FAILURE else TransferPhase.FAILED_ATTEMPT
            emitCurrentState(downloadId, reason = if (terminal) "HTTP_${response.code}" else null)
            return
        }
        val outcome = interpretResumeResponse(response.code, requestedResume)
        if (outcome == ResumeOutcome.FRESH_DOWNLOAD && temp.exists()) temp.delete()
        val body = response.body ?: run {
            phases[downloadId] = TransferPhase.FAILED_ATTEMPT
            emitCurrentState(downloadId)
            return
        }
        val validator = response.header("ETag") ?: response.header("Last-Modified")
        val totalBytes = (if (outcome == ResumeOutcome.RESUMED) temp.length() else 0) + body.contentLength()
        totalBytesById[downloadId] = totalBytes
        var written = if (outcome == ResumeOutcome.RESUMED) temp.length() else 0
        var lastPersistedAt = written
        val append = outcome == ResumeOutcome.RESUMED
        try {
            temp.sink(append = append).buffer().use { sink ->
                body.source().use { source ->
                    val buffer = okio.Buffer()
                    var read: Long
                    while (source.read(buffer, 65536).also { read = it } != -1L) {
                        sink.write(buffer, read)
                        written += read
                        if (written - lastPersistedAt >= PROGRESS_PERSIST_INTERVAL_BYTES) {
                            requestStore.updateProgress(downloadId, written, validator)
                            lastPersistedAt = written
                            emitCurrentState(downloadId, bytesOverride = written, totalOverride = totalBytes)
                        }
                    }
                }
            }
        } catch (e: IOException) {
            requestStore.updateProgress(downloadId, written, validator)
            phases[downloadId] = TransferPhase.FAILED_ATTEMPT
            emitCurrentState(downloadId, bytesOverride = written, totalOverride = totalBytes)
            return
        }
        requestStore.updateProgress(downloadId, written, validator)
        if (!temp.renameTo(dest)) {
            dest.delete()
            if (!temp.renameTo(dest)) {
                phases[downloadId] = TransferPhase.FAILED_ATTEMPT
                emitCurrentState(downloadId)
                return
            }
        }
        phases[downloadId] = TransferPhase.COMPLETE
        totalBytesById[downloadId] = written
        emitCurrentState(downloadId, bytesOverride = written, totalOverride = written, absolutePathOverride = dest.absolutePath)
        requestStore.remove(downloadId)
    }

    private fun emitCurrentState(
        downloadId: Long,
        reason: String? = null,
        bytesOverride: Long? = null,
        totalOverride: Long? = null,
        absolutePathOverride: String? = null,
    ) {
        val metadata = requestStore.get(downloadId)
        val phase = phases[downloadId] ?: return
        val status = classify(phase, metadata?.allowMetered ?: false, currentMeteredAvailability())
        val snapshot = DownloadEventSnapshot(
            downloadId = downloadId,
            status = status,
            bytesDownloaded = bytesOverride ?: metadata?.bytesDownloaded ?: 0,
            totalBytes = totalOverride ?: totalBytesById[downloadId] ?: 0,
            reason = if (status == "failed") reason else null,
            absolutePath = absolutePathOverride,
        )
        listeners.forEach { it(snapshot) }
    }

    private fun currentMeteredAvailability(): MeteredAvailability {
        val cm = appContext.getSystemService(Context.CONNECTIVITY_SERVICE) as android.net.ConnectivityManager
        val network = cm.activeNetwork ?: return MeteredAvailability.NO_NETWORK
        val caps = cm.getNetworkCapabilities(network) ?: return MeteredAvailability.NO_NETWORK
        if (!caps.hasCapability(android.net.NetworkCapabilities.NET_CAPABILITY_INTERNET)) {
            return MeteredAvailability.NO_NETWORK
        }
        return if (caps.hasCapability(android.net.NetworkCapabilities.NET_CAPABILITY_NOT_METERED)) {
            MeteredAvailability.UNMETERED_AVAILABLE
        } else {
            MeteredAvailability.METERED_ONLY
        }
    }

    private fun finalFile(relativePath: String) = File(getDownloadsRoot(), relativePath)
    private fun tempFile(relativePath: String) = File(finalFile(relativePath).path + TEMP_SUFFIX)
}
```

Note: `DownloadRequestStore.allIds()` is a new small accessor needed here — add it to `DownloadRequestStore.kt` (Task 3's file): `fun allIds(): Set<Long> = cache.keys.toSet()`.

`UidtScheduler` (`scheduleJob`/`cancelJob`) is defined in Task 5, which this file forward-references — that's expected; this task's compile check (Step 3 below) is scoped to `DownloadEngine.kt` and `DownloadRequestStore.kt` only, same pattern as Task 3's Step 4 scope note.

- [ ] **Step 3: Add the allIds() accessor to DownloadRequestStore**

In `DownloadRequestStore.kt`, add:
```kotlin
    fun allIds(): Set<Long> = cache.keys.toSet()
```

- [ ] **Step 4: Confirm the expected-red compile scope**

Run: `./gradlew :tauri-plugin-file-downloader:compileDebugKotlin 2>&1 | head -80`
Expected: errors ONLY about `UidtScheduler` being unresolved (defined in Task 5) and the pre-existing `DownloaderPlugin.kt` errors from Task 3. No other new errors — if there are, fix them now.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/plugins/tauri-plugin-file-downloader/android/
git commit -m "Add DownloadEngine: OkHttp transfer loop with Range/If-Range resume"
```

---

### Task 5: UIDT JobService + Messenger bind service + notification + manifest

**Files:**
- Create: `src-tauri/plugins/tauri-plugin-file-downloader/android/src/main/java/app/pidroid/plugins/downloader/DownloadUidtJobService.kt`
- Create: `src-tauri/plugins/tauri-plugin-file-downloader/android/src/main/java/app/pidroid/plugins/downloader/DownloadEngineBindService.kt`
- Modify: `src-tauri/plugins/tauri-plugin-file-downloader/android/src/main/AndroidManifest.xml`

**Interfaces:**
- Consumes: Task 4's `DownloadEngine` (all methods), Task 2's `DownloadIpcProtocol`.
- Produces (consumed by Task 6's `DownloaderPlugin.kt`): the two services as bindable/schedulable Android components, reachable via `Intent` action `"app.pidroid.plugins.downloader.BIND_ENGINE"` for `DownloadEngineBindService`; `object UidtScheduler { fun scheduleJob(context: Context, downloadId: Long); fun cancelJob(context: Context, downloadId: Long) }`.

- [ ] **Step 1: Implement UidtScheduler + DownloadUidtJobService**

```kotlin
package app.pidroid.plugins.downloader

import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import android.net.NetworkRequest

/**
 * Schedules/cancels the UIDT job for one download. `setUserInitiated(true)`
 * requires `setRequiredNetwork` to be set — an unconstrained
 * `NetworkRequest.Builder().build()` (any network at all) is deliberate:
 * DownloadEngine's own pre-attempt check (see `runJob`) decides
 * metered-eligibility itself, so the JobScheduler-level constraint only
 * needs to guarantee SOME connectivity exists before the job starts at
 * all, not which kind.
 *
 * `schedule()` must be called promptly in direct response to a user
 * action (the button click that reaches `DownloaderPlugin.startDownload`/
 * `forceResume`/`forceRestart` in the main process, relayed here over
 * Messenger) — UIDT eligibility is tied to the app's recent-user-interaction
 * state at schedule time, not to which process makes the call.
 */
object UidtScheduler {
    fun scheduleJob(context: Context, downloadId: Long) {
        val scheduler = context.getSystemService(Context.JOB_SCHEDULER_SERVICE) as JobScheduler
        val component = ComponentName(context, DownloadUidtJobService::class.java)
        val jobInfo = JobInfo.Builder(downloadId.toInt(), component)
            .setUserInitiated(true)
            .setRequiredNetwork(NetworkRequest.Builder().build())
            .build()
        scheduler.schedule(jobInfo)
    }

    fun cancelJob(context: Context, downloadId: Long) {
        val scheduler = context.getSystemService(Context.JOB_SCHEDULER_SERVICE) as JobScheduler
        scheduler.cancel(downloadId.toInt())
    }
}

/**
 * The UIDT entry point JobScheduler calls into. Deliberately thin: all
 * real work happens in `DownloadEngine` (a process-local singleton this
 * class shares with `DownloadEngineBindService`) — `JobService.onBind()`
 * is reserved by the framework for JobScheduler's own callback contract,
 * so this class CANNOT also serve as the Messenger bind target for the
 * main process; that's `DownloadEngineBindService`'s job (see the design
 * spec's Architecture section for why these are two separate components).
 */
class DownloadUidtJobService : JobService() {
    override fun onStartJob(params: JobParameters): Boolean {
        DownloadEngine.init(applicationContext)
        val downloadId = params.jobId.toLong()
        DownloadEngine.runJob(downloadId) {
            jobFinished(params, /* wantsReschedule = */ false)
        }
        return true // work continues asynchronously
    }

    override fun onStopJob(params: JobParameters): Boolean {
        // No cross-attempt state to clean up here beyond what DownloadEngine
        // itself already tracks (activeCalls) — a reschedule (returning
        // true) lets JobScheduler retry this download's job on its own
        // backoff/constraint-retry policy, which is the correct behavior
        // for "the system decided to stop this job" (e.g. constraints no
        // longer met) as opposed to a user-initiated cancel (which goes
        // through DownloadEngine.cancelDownload directly, not onStopJob).
        return true
    }
}
```

- [ ] **Step 2: Implement DownloadEngineBindService**

```kotlin
package app.pidroid.plugins.downloader

import android.app.Service
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger
import android.os.RemoteException
import java.util.concurrent.ConcurrentHashMap.newKeySet

/**
 * The Messenger bind target the main process's `DownloaderPlugin` binds
 * to. Translates `DownloadIpcProtocol` command messages into
 * `DownloadEngine` calls, and relays `DownloadEngine` events back to
 * every currently-registered `replyTo` Messenger.
 *
 * Runs in the `:downloader` process (declared in AndroidManifest.xml,
 * Step 4). Separate from `DownloadUidtJobService` because
 * `JobService.onBind()` is reserved by the framework — see that class's
 * doc comment.
 */
class DownloadEngineBindService : Service() {
    private val replyTargets = newKeySet<Messenger>()
    private val engineListener: (DownloadEventSnapshot) -> Unit = { snapshot -> broadcastEvent(snapshot) }

    private val incomingHandler = Handler(Looper.getMainLooper()) { msg ->
        handleCommand(msg)
        true
    }
    private val messenger = Messenger(incomingHandler)

    override fun onCreate() {
        super.onCreate()
        DownloadEngine.init(applicationContext)
        DownloadEngine.addListener(engineListener)
    }

    override fun onDestroy() {
        DownloadEngine.removeListener(engineListener)
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder = messenger.binder

    private fun handleCommand(msg: Message) {
        val data = msg.data
        val replyTo = msg.replyTo
        if (replyTo != null) replyTargets.add(replyTo)
        when (msg.what) {
            DownloadIpcProtocol.CMD_START_DOWNLOAD -> {
                val id = DownloadEngine.startDownload(
                    url = data.getString(DownloadIpcProtocol.KEY_URL)!!,
                    relativePath = data.getString(DownloadIpcProtocol.KEY_RELATIVE_PATH)!!,
                    headers = data.getBundle(DownloadIpcProtocol.KEY_HEADERS)?.let { b -> b.keySet().associateWith { b.getString(it)!! } },
                    allowMetered = data.getBoolean(DownloadIpcProtocol.KEY_ALLOW_METERED, false),
                    title = data.getString(DownloadIpcProtocol.KEY_TITLE),
                    description = data.getString(DownloadIpcProtocol.KEY_DESCRIPTION),
                )
                replyResult(replyTo, id)
            }
            DownloadIpcProtocol.CMD_FORCE_RESUME -> {
                val id = data.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID)
                val result = DownloadEngine.forceResume(id)
                if (result != null) replyResult(replyTo, result) else replyError(replyTo, "no persisted request metadata for downloadId $id — cannot force-resume")
            }
            DownloadIpcProtocol.CMD_FORCE_RESTART -> {
                val id = data.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID)
                val result = DownloadEngine.forceRestart(id)
                if (result != null) replyResult(replyTo, result) else replyError(replyTo, "no persisted request metadata for downloadId $id — cannot force-restart")
            }
            DownloadIpcProtocol.CMD_CANCEL_DOWNLOAD -> DownloadEngine.cancelDownload(data.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID))
            DownloadIpcProtocol.CMD_REMOVE_DOWNLOAD -> DownloadEngine.removeDownload(data.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID))
            DownloadIpcProtocol.CMD_REQUEST_SNAPSHOT -> replyTo?.let { sendSnapshot(it) }
        }
    }

    private fun replyResult(replyTo: Messenger?, downloadId: Long) {
        val reply = Message.obtain(null, DownloadIpcProtocol.EVT_COMMAND_RESULT)
        reply.data = Bundle().apply { putLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID, downloadId) }
        trySend(replyTo, reply)
    }

    private fun replyError(replyTo: Messenger?, message: String) {
        val reply = Message.obtain(null, DownloadIpcProtocol.EVT_COMMAND_ERROR)
        reply.data = Bundle().apply { putString(DownloadIpcProtocol.KEY_ERROR_MESSAGE, message) }
        trySend(replyTo, reply)
    }

    private fun sendSnapshot(replyTo: Messenger) {
        val entries = ArrayList(DownloadEngine.listDownloads().map { entry ->
            Bundle().apply {
                putLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID, entry.downloadId)
                putString(DownloadIpcProtocol.KEY_STATUS, entry.status)
                putLong(DownloadIpcProtocol.KEY_BYTES_DOWNLOADED, entry.bytesDownloaded)
                putLong(DownloadIpcProtocol.KEY_TOTAL_BYTES, entry.totalBytes)
                entry.absolutePath?.let { putString(DownloadIpcProtocol.KEY_ABSOLUTE_PATH, it) }
            }
        })
        val reply = Message.obtain(null, DownloadIpcProtocol.EVT_SNAPSHOT)
        reply.data = Bundle().apply { putParcelableArrayList(DownloadIpcProtocol.KEY_ENTRIES, entries) }
        trySend(replyTo, reply)
    }

    private fun broadcastEvent(snapshot: DownloadEventSnapshot) {
        val data = Bundle().apply {
            putLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID, snapshot.downloadId)
            putString(DownloadIpcProtocol.KEY_STATUS, snapshot.status)
            putLong(DownloadIpcProtocol.KEY_BYTES_DOWNLOADED, snapshot.bytesDownloaded)
            putLong(DownloadIpcProtocol.KEY_TOTAL_BYTES, snapshot.totalBytes)
            snapshot.reason?.let { putString(DownloadIpcProtocol.KEY_REASON, it) }
            snapshot.absolutePath?.let { putString(DownloadIpcProtocol.KEY_ABSOLUTE_PATH, it) }
        }
        val stale = mutableListOf<Messenger>()
        for (target in replyTargets) {
            val msg = Message.obtain(null, DownloadIpcProtocol.EVT_DOWNLOAD_EVENT)
            msg.data = data
            try {
                target.send(msg)
            } catch (e: RemoteException) {
                stale.add(target) // main process died/unbound — drop it
            }
        }
        stale.forEach { replyTargets.remove(it) }
    }

    private fun trySend(replyTo: Messenger?, msg: Message) {
        if (replyTo == null) return
        try {
            replyTo.send(msg)
        } catch (e: RemoteException) {
            replyTargets.remove(replyTo)
        }
    }
}
```

- [ ] **Step 3: Add a plain notification posted on job start**

In `DownloadUidtJobService.onStartJob`, before calling `DownloadEngine.runJob`, post the UIDT-required notification. Add to `DownloadEngine.kt` (append to the `object DownloadEngine` body):

```kotlin
    private const val NOTIFICATION_CHANNEL_ID = "pidroid_downloads"
    private var channelCreated = false

    fun ensureNotificationChannel() {
        if (channelCreated) return
        val manager = appContext.getSystemService(Context.NOTIFICATION_SERVICE) as android.app.NotificationManager
        val channel = android.app.NotificationChannel(
            NOTIFICATION_CHANNEL_ID,
            "Downloads",
            android.app.NotificationManager.IMPORTANCE_LOW,
        )
        manager.createNotificationChannel(channel)
        channelCreated = true
    }

    /** Plain notification (default tap-to-open-app behavior) — deep-linking
     * into a specific screen is explicitly deferred, see the design
     * spec's Non-Goals. */
    fun postNotification(downloadId: Long, title: String?) {
        ensureNotificationChannel()
        val manager = appContext.getSystemService(Context.NOTIFICATION_SERVICE) as android.app.NotificationManager
        val notification = android.app.Notification.Builder(appContext, NOTIFICATION_CHANNEL_ID)
            .setContentTitle(title ?: "Downloading")
            .setSmallIcon(android.R.drawable.stat_sys_download)
            .setOngoing(true)
            .build()
        manager.notify(downloadId.toInt(), notification)
    }

    fun cancelNotification(downloadId: Long) {
        val manager = appContext.getSystemService(Context.NOTIFICATION_SERVICE) as android.app.NotificationManager
        manager.cancel(downloadId.toInt())
    }
```

Then in `DownloadUidtJobService.onStartJob`, call `DownloadEngine.postNotification(downloadId, DownloadEngine.titleFor(downloadId))` before `runJob` — add a small `titleFor(downloadId: Long): String? = requestStore.get(downloadId)?.title` accessor to `DownloadEngine`. In `DownloadEngine`'s `handleResponse`, when phase becomes `COMPLETE` or `PERMANENT_FAILURE`, call `cancelNotification(downloadId)`.

- [ ] **Step 4: Update the plugin's AndroidManifest.xml**

Replace the plugin's manifest content (currently empty) with:
```xml
<?xml version="1.0" encoding="utf-8"?>
<!--
    Declares the plugin's own `:downloader` process and its two Android
    components — see docs/superpowers/specs/2026-08-06-uidt-download-engine-design.md's
    Architecture section for why this is TWO services (JobService entry
    point + Messenger bind target) in the SAME isolated process, and why
    that isolation exists (a Task-Manager force-stop only kills the
    download process, not the whole app — see AgentService's same-process
    precedent this deliberately does NOT repeat).

    RUN_USER_INITIATED_JOBS / BIND_JOB_SERVICE are UIDT's own manifest
    requirements (developer.android.com/develop/background-work/background-tasks/uidt)
    — no foreground-service declaration needed for either.

    INTERNET / cleartext: unchanged from before this migration — see the
    original (now-empty) version of this file for that rationale; still
    true here since networking now happens via OkHttp instead of
    DownloadManager, under the same app-level manifest policy either way.
-->
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
    <uses-permission android:name="android.permission.RUN_USER_INITIATED_JOBS" />

    <application>
        <service
            android:name="app.pidroid.plugins.downloader.DownloadUidtJobService"
            android:process=":downloader"
            android:permission="android.permission.BIND_JOB_SERVICE"
            android:exported="false" />

        <service
            android:name="app.pidroid.plugins.downloader.DownloadEngineBindService"
            android:process=":downloader"
            android:exported="false">
            <intent-filter>
                <action android:name="app.pidroid.plugins.downloader.BIND_ENGINE" />
            </intent-filter>
        </service>
    </application>
</manifest>
```

- [ ] **Step 5: Compile check**

Run: `./gradlew :tauri-plugin-file-downloader:compileDebugKotlin 2>&1 | head -80`
Expected: errors ONLY in `DownloaderPlugin.kt` (Task 6's scope) — everything in this task's new files should compile clean now that `UidtScheduler` exists.

- [ ] **Step 6: Commit**

```bash
git add src-tauri/plugins/tauri-plugin-file-downloader/android/
git commit -m "Add UIDT JobService, Messenger bind service, plain notification, and manifest entries"
```

---

### Task 6: Rewrite DownloaderPlugin.kt as a thin IPC client

**Files:**
- Modify: `src-tauri/plugins/tauri-plugin-file-downloader/android/src/main/java/app/pidroid/plugins/downloader/DownloaderPlugin.kt` (full rewrite of the `@TauriPlugin class DownloaderPlugin` body — the file header comment and `@InvokeArg` classes are updated, not the overall file structure)

**Interfaces:**
- Consumes: Task 2's `DownloadIpcProtocol`; Task 4/5's `DownloadEngineBindService` (via bind Intent, not direct class reference — cross-process).
- Produces (consumed by Task 7's Rust `mobile.rs`, unchanged from before): `startDownload`, `watchDownload`, `forceResume`, `forceRestart` (NEW), `listDownloads`, `cancelDownload`, `removeDownload`, `getDownloadsRoot` — same `@Command` names and wire shapes as before, plus the new `forceRestart` command.

- [ ] **Step 1: Rewrite DownloaderPlugin.kt**

Replace the whole file with:
```kotlin
// tauri-plugin-file-downloader — Android implementation.
//
// Deliberately self-contained: no PiDroid-specific imports or references.
//
// This class is now a THIN IPC CLIENT (migrated off android.app.DownloadManager
// — see docs/superpowers/specs/2026-08-06-uidt-download-engine-design.md).
// All real download work happens in the `:downloader` process's
// DownloadEngine, reached via DownloadEngineBindService's Messenger. This
// class binds to that service, forwards every @Command as a
// DownloadIpcProtocol message, and relays events back to the caller's
// Channel<DownloadEvent> — the guest-js/Rust wire surface is unchanged
// apart from the new forceRestart command (see Wire Contract Changes in
// the design spec).
package app.pidroid.plugins.downloader

import android.app.Activity
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger
import android.os.RemoteException
import androidx.appcompat.app.AppCompatActivity
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

@InvokeArg
class StartDownloadArgs {
    lateinit var url: String
    lateinit var relativePath: String
    var headers: Map<String, String>? = null
    var allowMetered: Boolean? = null
    var title: String? = null
    var description: String? = null
    lateinit var onEvent: Channel
}

@InvokeArg
class WatchDownloadArgs {
    var downloadId: Long = 0
    lateinit var onEvent: Channel
}

@InvokeArg
class DownloadIdArgs {
    var downloadId: Long = 0
}

@InvokeArg
class ForceResumeArgs {
    var downloadId: Long = 0
    lateinit var onEvent: Channel
}

@InvokeArg
class ForceRestartArgs {
    var downloadId: Long = 0
    lateinit var onEvent: Channel
}

private data class DownloadEventPayload(
    val downloadId: Long,
    val status: String,
    val bytesDownloaded: Long,
    val totalBytes: Long,
    val reason: String? = null,
    val absolutePath: String? = null,
)

private data class DownloadEntryPayload(
    val downloadId: Long,
    val status: String,
    val bytesDownloaded: Long,
    val totalBytes: Long,
    val absolutePath: String? = null,
)

@TauriPlugin
class DownloaderPlugin(private val activity: Activity) : Plugin(activity) {
    private val ctx: Context
        get() = activity.applicationContext

    // downloadId -> Channel, for relaying DownloadEngine events to the
    // right caller-supplied Channel. watchDownload/forceResume/forceRestart
    // all (re)register here; a single EVT_DOWNLOAD_EVENT fan-out handles
    // every registered id.
    private val channels = ConcurrentHashMap<Long, Channel>()

    private var outgoingMessenger: Messenger? = null
    private val bindLatch = CountDownLatch(1)

    private val incomingHandler = Handler(Looper.getMainLooper()) { msg ->
        handleEvent(msg)
        true
    }
    private val incomingMessenger = Messenger(incomingHandler)

    private val connection = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName?, binder: IBinder?) {
            outgoingMessenger = Messenger(binder)
            bindLatch.countDown()
            requestSnapshot()
        }

        override fun onServiceDisconnected(name: ComponentName?) {
            outgoingMessenger = null
        }
    }

    init {
        val intent = Intent("app.pidroid.plugins.downloader.BIND_ENGINE").apply { setPackage(ctx.packageName) }
        ctx.bindService(intent, connection, Context.BIND_AUTO_CREATE)
    }

    override fun onDestroy(activity: AppCompatActivity) {
        try {
            ctx.unbindService(connection)
        } catch (e: IllegalArgumentException) {
            // Already unbound — fine.
        }
    }

    @Command
    fun startDownload(invoke: Invoke) {
        val args = invoke.parseArgs(StartDownloadArgs::class.java)
        val data = Bundle().apply {
            putString(DownloadIpcProtocol.KEY_URL, args.url)
            putString(DownloadIpcProtocol.KEY_RELATIVE_PATH, args.relativePath)
            args.headers?.let { h -> putBundle(DownloadIpcProtocol.KEY_HEADERS, Bundle().apply { h.forEach { (k, v) -> putString(k, v) } }) }
            putBoolean(DownloadIpcProtocol.KEY_ALLOW_METERED, args.allowMetered ?: false)
            args.title?.let { putString(DownloadIpcProtocol.KEY_TITLE, it) }
            args.description?.let { putString(DownloadIpcProtocol.KEY_DESCRIPTION, it) }
        }
        sendCommandAwaitingResult(DownloadIpcProtocol.CMD_START_DOWNLOAD, data, invoke) { downloadId ->
            channels[downloadId] = args.onEvent
            invoke.resolve(JSObject().put("downloadId", downloadId))
        }
    }

    @Command
    fun watchDownload(invoke: Invoke) {
        val args = invoke.parseArgs(WatchDownloadArgs::class.java)
        channels[args.downloadId] = args.onEvent
        invoke.resolve()
    }

    @Command
    fun forceResume(invoke: Invoke) {
        val args = invoke.parseArgs(ForceResumeArgs::class.java)
        val data = Bundle().apply { putLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID, args.downloadId) }
        sendCommandAwaitingResult(DownloadIpcProtocol.CMD_FORCE_RESUME, data, invoke) { downloadId ->
            channels[downloadId] = args.onEvent
            invoke.resolve(JSObject().put("downloadId", downloadId))
        }
    }

    @Command
    fun forceRestart(invoke: Invoke) {
        val args = invoke.parseArgs(ForceRestartArgs::class.java)
        val data = Bundle().apply { putLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID, args.downloadId) }
        sendCommandAwaitingResult(DownloadIpcProtocol.CMD_FORCE_RESTART, data, invoke) { downloadId ->
            channels[downloadId] = args.onEvent
            invoke.resolve(JSObject().put("downloadId", downloadId))
        }
    }

    @Command
    fun listDownloads(invoke: Invoke) {
        // Uses the same snapshot path init()/onServiceConnected uses —
        // request fresh and wait briefly rather than caching, so a caller
        // always sees current state.
        awaitBind()
        val messenger = outgoingMessenger ?: run { invoke.resolveObject(emptyList<DownloadEntryPayload>()); return }
        val latch = CountDownLatch(1)
        var result: List<DownloadEntryPayload> = emptyList()
        val replyHandler = object : Handler(Looper.getMainLooper()) {
            override fun handleMessage(msg: Message) {
                if (msg.what == DownloadIpcProtocol.EVT_SNAPSHOT) {
                    val entries = msg.data.getParcelableArrayList<Bundle>(DownloadIpcProtocol.KEY_ENTRIES) ?: arrayListOf()
                    result = entries.map { b ->
                        DownloadEntryPayload(
                            downloadId = b.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID),
                            status = b.getString(DownloadIpcProtocol.KEY_STATUS)!!,
                            bytesDownloaded = b.getLong(DownloadIpcProtocol.KEY_BYTES_DOWNLOADED),
                            totalBytes = b.getLong(DownloadIpcProtocol.KEY_TOTAL_BYTES),
                            absolutePath = b.getString(DownloadIpcProtocol.KEY_ABSOLUTE_PATH),
                        )
                    }
                    latch.countDown()
                }
            }
        }
        val replyTo = Messenger(replyHandler)
        val msg = Message.obtain(null, DownloadIpcProtocol.CMD_REQUEST_SNAPSHOT).apply { this.replyTo = replyTo }
        try {
            messenger.send(msg)
        } catch (e: RemoteException) {
            invoke.resolveObject(emptyList<DownloadEntryPayload>())
            return
        }
        latch.await(2, TimeUnit.SECONDS)
        invoke.resolveObject(result)
    }

    @Command
    fun cancelDownload(invoke: Invoke) {
        val args = invoke.parseArgs(DownloadIdArgs::class.java)
        sendFireAndForget(DownloadIpcProtocol.CMD_CANCEL_DOWNLOAD, Bundle().apply { putLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID, args.downloadId) })
        channels.remove(args.downloadId)
        invoke.resolve()
    }

    @Command
    fun removeDownload(invoke: Invoke) {
        val args = invoke.parseArgs(DownloadIdArgs::class.java)
        sendFireAndForget(DownloadIpcProtocol.CMD_REMOVE_DOWNLOAD, Bundle().apply { putLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID, args.downloadId) })
        channels.remove(args.downloadId)
        invoke.resolve()
    }

    @Command
    fun getDownloadsRoot(invoke: Invoke) {
        invoke.resolve(JSObject().put("path", File(ctx.getExternalFilesDir(null), "downloads").absolutePath))
    }

    private fun requestSnapshot() {
        val messenger = outgoingMessenger ?: return
        val msg = Message.obtain(null, DownloadIpcProtocol.CMD_REQUEST_SNAPSHOT).apply { replyTo = incomingMessenger }
        try {
            messenger.send(msg)
        } catch (e: RemoteException) {
            // Service not ready yet — the caller's own listDownloads()/
            // watchDownload() calls are the real reattachment path; this
            // is best-effort only.
        }
    }

    private fun awaitBind() {
        bindLatch.await(2, TimeUnit.SECONDS)
    }

    private fun sendFireAndForget(what: Int, data: Bundle) {
        awaitBind()
        val messenger = outgoingMessenger ?: return
        val msg = Message.obtain(null, what).apply { this.data = data; replyTo = incomingMessenger }
        try {
            messenger.send(msg)
        } catch (e: RemoteException) {
            // Best-effort — a cancel/remove for a download the engine
            // process already lost (e.g. it was force-stopped) has
            // nothing left to cancel anyway.
        }
    }

    private fun sendCommandAwaitingResult(what: Int, data: Bundle, invoke: Invoke, onResult: (Long) -> Unit) {
        awaitBind()
        val messenger = outgoingMessenger
        if (messenger == null) {
            invoke.reject("download engine service is not bound")
            return
        }
        val replyHandler = object : Handler(Looper.getMainLooper()) {
            override fun handleMessage(msg: Message) {
                when (msg.what) {
                    DownloadIpcProtocol.EVT_COMMAND_RESULT -> onResult(msg.data.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID))
                    DownloadIpcProtocol.EVT_COMMAND_ERROR -> invoke.reject(msg.data.getString(DownloadIpcProtocol.KEY_ERROR_MESSAGE) ?: "unknown error")
                }
            }
        }
        val msg = Message.obtain(null, what).apply { this.data = data; replyTo = Messenger(replyHandler) }
        try {
            messenger.send(msg)
        } catch (e: RemoteException) {
            invoke.reject("download engine service is not bound: ${e.message}")
        }
    }

    private fun handleEvent(msg: Message) {
        if (msg.what != DownloadIpcProtocol.EVT_DOWNLOAD_EVENT) return
        val data = msg.data
        val downloadId = data.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID)
        val channel = channels[downloadId] ?: return
        val status = data.getString(DownloadIpcProtocol.KEY_STATUS)!!
        val payload = DownloadEventPayload(
            downloadId = downloadId,
            status = status,
            bytesDownloaded = data.getLong(DownloadIpcProtocol.KEY_BYTES_DOWNLOADED),
            totalBytes = data.getLong(DownloadIpcProtocol.KEY_TOTAL_BYTES),
            reason = data.getString(DownloadIpcProtocol.KEY_REASON),
            absolutePath = data.getString(DownloadIpcProtocol.KEY_ABSOLUTE_PATH),
        )
        channel.sendObject(payload)
        if (status == "complete" || status == "failed") channels.remove(downloadId)
    }
}
```

- [ ] **Step 2: Full plugin compile check**

Run: `./gradlew :tauri-plugin-file-downloader:compileDebugKotlin 2>&1 | tail -60`
Expected: clean compile, no errors.

- [ ] **Step 3: Run the JUnit tests again to confirm they're unaffected**

Run: `./gradlew :tauri-plugin-file-downloader:testDebugUnitTest`
Expected: PASS (Task 2's 19 tests).

- [ ] **Step 4: Full Android Kotlin/Gradle build verification (per AGENTS.md)**

Run: `npm run test:android:build` (from repo root — requires `source scripts/android-env.sh` first if not already sourced this session; see AGENTS.md's "Toolchain missing?" section if the SDK/NDK isn't set up yet).
Expected: builds clean (compiles Kotlin, links resources — catches manifest/`res/` and Kotlin-signature issues a plain `compileDebugKotlin` wouldn't).

- [ ] **Step 5: Commit**

```bash
git add src-tauri/plugins/tauri-plugin-file-downloader/android/
git commit -m "Rewrite DownloaderPlugin.kt as a thin Messenger IPC client to the isolated download engine"
```

---

### Task 7: Rust wire types + guest-js

**Files:**
- Modify: `src-tauri/plugins/tauri-plugin-file-downloader/src/models.rs`
- Modify: `src-tauri/plugins/tauri-plugin-file-downloader/src/lib.rs`
- Modify: `src-tauri/plugins/tauri-plugin-file-downloader/src/mobile.rs`
- Modify: `src-tauri/plugins/tauri-plugin-file-downloader/src/desktop.rs`
- Modify: `src-tauri/plugins/tauri-plugin-file-downloader/guest-js/index.ts`

**Interfaces:**
- Consumes: Task 6's `forceRestart` Kotlin `@Command` (same name, camelCase, on the Android side).
- Produces (consumed by Task 8's `LocalModelSection.tsx`): `forceRestart(downloadId: number, onEvent: (e: DownloadEvent) => void): Promise<{ downloadId: number }>` in guest-js; `DownloadEvent.status` union without `"blocked_size_cap"`.

- [ ] **Step 1: Update models.rs doc comment and status union**

In `src-tauri/plugins/tauri-plugin-file-downloader/src/models.rs`, change the `status` field's comment on `DownloadEvent`:
```rust
    pub status: String, // "running" | "queued" | "retrying" | "blocked_metered" | "blocked_no_network" | "complete" | "failed"
```
(removes `| "blocked_size_cap"`).

- [ ] **Step 2: Add the force_restart command to lib.rs**

In `src-tauri/plugins/tauri-plugin-file-downloader/src/lib.rs`, add after `force_resume`:
```rust
#[tauri::command]
async fn force_restart<R: Runtime>(
    app: AppHandle<R>,
    download_id: i64,
    on_event: Channel<DownloadEvent>,
) -> std::result::Result<StartDownloadResponse, String> {
    app.file_downloader()
        .force_restart(download_id, on_event)
        .map_err(Into::into)
}
```
And add `force_restart` to the `tauri::generate_handler![...]` list.

- [ ] **Step 3: Add force_restart to mobile.rs**

In `src-tauri/plugins/tauri-plugin-file-downloader/src/mobile.rs`, add a `ForceRestartArgs` struct (identical shape to `ForceResumeArgs`) and a `force_restart` method (identical body to `force_resume`, using `"forceRestart"`):
```rust
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ForceRestartArgs {
    download_id: i64,
    on_event: Channel<DownloadEvent>,
}
```
```rust
    pub fn force_restart(&self, download_id: i64, on_event: Channel<DownloadEvent>) -> Result<StartDownloadResponse> {
        self.0
            .run_mobile_plugin("forceRestart", ForceRestartArgs { download_id, on_event })
            .map_err(Into::into)
    }
```

- [ ] **Step 4: Add force_restart to desktop.rs**

In `src-tauri/plugins/tauri-plugin-file-downloader/src/desktop.rs`, add after `force_resume`:
```rust
    pub fn force_restart(&self, _download_id: i64, _on_event: Channel<DownloadEvent>) -> Result<StartDownloadResponse> {
        Err(Error::Message(UNSUPPORTED_PLATFORM.into()))
    }
```

- [ ] **Step 5: Update guest-js/index.ts**

In `src-tauri/plugins/tauri-plugin-file-downloader/guest-js/index.ts`:
- Update `DownloadEvent.status` union: `"running" | "queued" | "retrying" | "blocked_metered" | "blocked_no_network" | "complete" | "failed"` (drop `"blocked_size_cap"`).
- Add after `forceResume`:
```typescript
export async function forceRestart(
  downloadId: number,
  onEvent: (e: DownloadEvent) => void,
): Promise<{ downloadId: number }> {
  const channel = new Channel<DownloadEvent>();
  channel.onmessage = onEvent;
  return invoke("plugin:file-downloader|force_restart", { downloadId, onEvent: channel });
}
```

- [ ] **Step 6: cargo check**

Run: `cd src-tauri && cargo check 2>&1 | tail -40`
Expected: clean compile.

- [ ] **Step 7: TypeScript build check**

Run: `npm run build 2>&1 | tail -40`
Expected: `tsc --noEmit` passes (guest-js changes are structurally valid TS; `LocalModelSection.tsx` doesn't consume `forceRestart` yet, so no new type errors from this file alone — Task 8 wires it up).

- [ ] **Step 8: Commit**

```bash
git add src-tauri/plugins/tauri-plugin-file-downloader/src/ src-tauri/plugins/tauri-plugin-file-downloader/guest-js/
git commit -m "Add forceRestart command end-to-end (Rust + guest-js), drop blocked_size_cap from the wire status union"
```

---

### Task 8: React UI — LocalModelSection.tsx + unit tests

**Files:**
- Modify: `src/ui/LocalModelSection.tsx`
- Modify: `tests/local-model-force-cellular.test.tsx`

**Interfaces:**
- Consumes: Task 7's `forceRestart` guest-js export; `DownloadEvent.status` union without `blocked_size_cap`.
- Produces (consumed by Task 9's Playwright tests): `handleForceRestart(entry, preferred): Promise<void>`, updated `DownloadingSubState` type (drops `"blocked_size_cap"`), new `data-testid="local-model-force-restart-${testIdSuffix}"` button.

- [ ] **Step 1: Update the DownloadingSubState type**

In `src/ui/LocalModelSection.tsx`, change:
```typescript
type DownloadingSubState = "running" | "queued" | "retrying" | "blocked_metered" | "blocked_no_network" | "blocked_size_cap";
```
to:
```typescript
type DownloadingSubState = "running" | "queued" | "retrying" | "blocked_metered" | "blocked_no_network";
```

- [ ] **Step 2: Import forceRestart**

Add `forceRestart` to the existing import from the guest-js module (alongside `forceResume` at line 58).

- [ ] **Step 3: Update handleForceResume's doc comment and remove the data-loss framing**

`forceResume` now means true resume (no data loss) — update the doc comment above `handleForceResume` (around line 1128) to reflect this:
```typescript
  /** Forces a stuck download to resume right now — used for BOTH
   * `blocked_metered` (needs cellular permission) and `retrying` (just
   * skip the engine's own backoff wait); the plugin's `forceResume`
   * command decides internally which one applies, this component doesn't
   * need to know. This is a TRUE resume (Range-based, via the UIDT engine)
   * — no bytes are lost, so there is no data-loss warning here (contrast
   * `handleForceRestart` below, which explicitly discards progress). A
   * failure keeps the row in its current "downloading" state with a
   * notice, same posture as `handleCancel`, rather than silently dropping
   * to idle. */
```
The function body itself (optimistic `PENDING_DOWNLOAD_ID` update, error handling) stays the same — only the comment changes; no behavioral change needed since resume was already "call forceResume, update to the new/same id" shaped.

- [ ] **Step 4: Add handleForceRestart**

Add a new function right after `handleForceResume` (after its closing brace, before `handleDelete`):
```typescript
  /** Discards any bytes already downloaded and restarts from byte 0 — the
   * explicit escape hatch for a resume that's stuck or a partial file
   * that's corrupted (original requirement: allow forcing a retry-skip
   * even at the cost of losing progress, with a warning). Distinct from
   * `handleForceResume`, which never loses data. Same optimistic-update
   * pattern as `handleForceResume` — see that function's comment for why. */
  async function handleForceRestart(entry: PinnedModelEntry, preferred: ResolvedArtifact): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    const current = entryStates[key];
    if (
      !current ||
      current.status !== "downloading" ||
      (current.downloadState !== "blocked_metered" && current.downloadState !== "retrying") ||
      current.downloadId === PENDING_DOWNLOAD_ID
    ) {
      return;
    }
    setEntryStates((prev) => ({
      ...prev,
      [key]: { status: "downloading", downloadId: PENDING_DOWNLOAD_ID, downloadState: "running", bytesDownloaded: 0, totalBytes: current.totalBytes },
    }));
    try {
      const { downloadId } = await forceRestart(current.downloadId, (event) => handleDownloadEvent(entry, preferred, event));
      writeActiveDownloadId(entry.id, preferred.soc, downloadId);
      setEntryStates((prev) => {
        const cur = prev[key];
        if (cur && cur.status === "downloading" && cur.downloadId === PENDING_DOWNLOAD_ID) {
          return { ...prev, [key]: { ...cur, downloadId } };
        }
        return prev;
      });
    } catch (err) {
      setEntryStates((prev) => ({
        ...prev,
        [key]: { ...current, notice: `Couldn't restart the download: ${err instanceof Error ? err.message : String(err)}` },
      }));
    }
  }
```

- [ ] **Step 5: Update the render block**

Replace the `blocked_metered`/`retrying`/`blocked_size_cap` render branches (around lines 1391-1430) with:
```tsx
                      {state.downloadState === "blocked_metered" && (
                        <>
                          <span className="settings-hint" data-testid={`local-model-wifi-wait-${testIdSuffix}`}>
                            Waiting for Wi-Fi
                          </span>
                          <button
                            type="button"
                            data-testid={`local-model-force-cellular-${testIdSuffix}`}
                            onClick={() => void handleForceResume(entry, slot)}
                          >
                            Download over cellular data anyway
                          </button>
                        </>
                      )}
                      {state.downloadState === "retrying" && (
                        <>
                          <span className="settings-hint" data-testid={`local-model-retrying-${testIdSuffix}`}>
                            Having trouble downloading
                          </span>
                          <button
                            type="button"
                            data-testid={`local-model-retry-now-${testIdSuffix}`}
                            onClick={() => void handleForceResume(entry, slot)}
                          >
                            Retry now
                          </button>
                        </>
                      )}
                      {(state.downloadState === "blocked_metered" || state.downloadState === "retrying") && state.bytesDownloaded > 0 && (
                        <button
                          type="button"
                          data-testid={`local-model-force-restart-${testIdSuffix}`}
                          onClick={() => void handleForceRestart(entry, slot)}
                          title="Discards the partial download and starts over from the beginning"
                        >
                          Start over instead
                        </button>
                      )}
                      {state.downloadState === "blocked_no_network" && (
                        <span className="settings-hint" data-testid={`local-model-no-network-${testIdSuffix}`}>
                          No internet connection
                        </span>
                      )}
```
Note: the `blocked_size_cap` branch (old lines 1426-1430) is deleted entirely, and the "restarting begins the download again from the start" caveat text moves out of the hint spans and into the new dedicated "Start over instead" button's `title`, since resume is no longer destructive by default.

- [ ] **Step 6: Update tests/local-model-force-cellular.test.tsx**

Read the current file first (`tests/local-model-force-cellular.test.tsx`), then apply these changes to its 13 existing tests:
- Delete the test `"shows a size-cap message with no button for blocked_size_cap"` (around line 112) entirely — no equivalent state exists anymore.
- In `"warns that progress will be lost when blocked_metered arrives with bytes already downloaded"` (line 187) and `"does not show the data-loss caveat when blocked_metered arrives at 0 bytes"` (line 198): update assertions — the data-loss caveat text no longer appears in the `local-model-wifi-wait-*` hint span; instead assert that `local-model-force-restart-*` is present (rendered) when `bytesDownloaded > 0` and absent when `bytesDownloaded === 0`. Rename these two tests to `"shows a Start-over button when blocked_metered arrives with bytes already downloaded"` and `"does not show a Start-over button when blocked_metered arrives at 0 bytes"`.
- Add a new test mirroring `"clicking the override calls forceResume, not cancelDownload/startDownload again"` (line 142) but for the new button: `"clicking Start-over calls forceRestart, not forceResume/cancelDownload/startDownload"` — seed a `blocked_metered` state with `bytesDownloaded > 0`, click `local-model-force-restart-*`, assert the `forceRestart` mock was called with the current downloadId and none of the other download-mutating mocks were.
- Add a test mirroring `"optimistically clears the override on click and updates to the new downloadId once forceResume resolves"` (line 155) but for `handleForceRestart`, asserting the optimistic `bytesDownloaded` resets to 0 immediately (unlike `handleForceResume`, which preserves `current.bytesDownloaded` optimistically).
- Add a test mirroring `"a forceResume rejection shows a notice and leaves the row in place"` (line 207) but for `forceRestart` rejecting.

All other existing tests in this file (blocked_metered hint/button presence, retrying hint/button presence, blocked_no_network message, plain queued/running showing no override, clearing on resume, forceResume-not-cancel/startDownload) stay as-is structurally — just verify none of them reference `blocked_size_cap` or the old data-loss caveat text.

- [ ] **Step 7: Run the unit tests**

Run: `npx vitest run tests/local-model-force-cellular.test.tsx`
Expected: PASS.

- [ ] **Step 8: Full vitest suite + typecheck**

Run: `npm test && npm run build`
Expected: both pass.

- [ ] **Step 9: Commit**

```bash
git add src/ui/LocalModelSection.tsx tests/local-model-force-cellular.test.tsx
git commit -m "Add forceRestart UI (true resume vs discard-and-restart), drop blocked_size_cap from LocalModelSection"
```

---

### Task 9: Playwright E2E updates

**Files:**
- Modify: `tests/e2e/fixtures/tauri-mock.ts`
- Modify: `tests/e2e/local-model-settings.spec.ts`

**Interfaces:**
- Consumes: Task 6's `plugin:file-downloader|force_restart` command name; Task 8's `data-testid="local-model-force-restart-*"`.

- [ ] **Step 1: Add a force_restart mock case to tauri-mock.ts**

Read `tests/e2e/fixtures/tauri-mock.ts` first to find the existing `"plugin:file-downloader|force_resume"` mock case (added in PR #104's Task 4), then add an equivalent `"plugin:file-downloader|force_restart"` case immediately after it — same shape (records the call, returns a new mock `downloadId`, allows the test to control whether it resolves or rejects), following whatever pattern the existing `force_resume` mock case uses (e.g. a shared mutable mock-state object the spec file configures before triggering the click).

- [ ] **Step 2: Update local-model-settings.spec.ts**

Read the current file first, then:
- Delete the test `"blocked_size_cap path: shows a terminal message with no override"` (around line 390) — no equivalent state.
- In `"blocked_metered path: shows an override that force-resumes via the plugin"` (line 317): keep as-is if it doesn't assert data-loss text; if it does, remove that assertion (resume is non-destructive now).
- In `"retrying path: shows a restart-now button that also force-resumes"` (line 356): rename to reflect "Retry now" label if the button text changed (see Task 8 Step 5 — button text is now "Retry now", not "Restart now"); update the `.click()` target text if the test selects by text rather than `data-testid`.
- Add a new test `"blocked_metered path with bytes downloaded: Start-over button calls forceRestart"`: seed a `blocked_metered` event with `bytesDownloaded > 0`, click `local-model-force-restart-*`, assert the mock recorded a `force_restart` call (not `force_resume`) for that downloadId, and assert the progress bar resets to 0 once the mocked response fires.
- In `"restart re-attach: a persisted blocked_metered download shows the override immediately, with no event"` (line 512): this test seeds state via `listDownloads()` — update the mock's `listDownloads` response shape if Task 6's Rust/guest-js response shape changed (it hasn't — `DownloadEntry` is unchanged apart from dropping `blocked_size_cap` from the status union, which this test doesn't use), so this test likely needs no structural change, just confirm it still passes.

- [ ] **Step 3: Run the Playwright suite**

Run: `npx playwright install chromium` (if not already done this session — see AGENTS.md's `test:e2e` note), then `npm run test:e2e -- local-model-settings.spec.ts`
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add tests/e2e/fixtures/tauri-mock.ts tests/e2e/local-model-settings.spec.ts
git commit -m "Update Playwright E2E coverage for forceRestart and the dropped blocked_size_cap state"
```

---

### Task 10: Android emulator tests

**Files:**
- Modify: `tests/android/file-downloader.spec.ts`
- Modify: `tests/android/helpers/emulator.ts` (if a new helper is needed for process-level force-stop of `:downloader` specifically — see Step 2)

**Interfaces:**
- Consumes: everything from Tasks 1-7 (the real, running Android engine).

- [ ] **Step 1: Read the current file-downloader.spec.ts in full**

Before editing, read `tests/android/file-downloader.spec.ts` completely — it's the acceptance spec for this whole plugin and every existing test in it needs to be re-evaluated against the new engine (DownloadManager-specific assertions, like polling `DownloadManager`'s cursor indirectly via `listDownloads()` timing, may need adjustment for the new engine's own timing characteristics).

- [ ] **Step 2: Add a helper for force-stopping just the :downloader process**

In `tests/android/helpers/emulator.ts`, add:
```typescript
/** Force-stops only the isolated :downloader process (Task-Manager-style
 * kill), leaving the main app process running — used to verify process
 * isolation actually works (a stuck download's process being killed must
 * NOT take down the main app). `am force-stop` kills the whole app/UID by
 * package name with no per-process granularity, so this uses `am kill`
 * (which DOES target a specific process by its full process name, but
 * only if it's killable — i.e. not foreground) is unreliable for a bound
 * service process. The reliable mechanism: find the :downloader process's
 * PID via `ps` filtered on the process name, then `kill` it directly —
 * this is what actually reproduces a Task-Manager "Stop" tap. */
export async function killDownloaderProcess(): Promise<void> {
  const psOutput = await adb("shell", "ps", "-A");
  const line = psOutput.split("\n").find((l) => l.includes(`${PACKAGE}:downloader`));
  if (!line) return; // not running — nothing to kill, treat as already-stopped
  const pid = line.trim().split(/\s+/)[1];
  await adb("shell", "kill", "-9", pid);
}
```
(Check `PACKAGE`'s existing definition and the `adb` helper's exact signature in this file before writing — match the established pattern for `forceStopApp`/`setWifiEnabled` above it.)

- [ ] **Step 3: Update existing tests for the new engine**

Work through each existing `it(...)` block (there are 9, per the file's current structure) and update:
- Any assertion that inspected `DownloadManager`-specific behavior (e.g. relying on `local_uri`/temp-file-suffix internals that were `DownloadManager`'s own artifact) — replace with the new engine's equivalent (still uses `.pidroid-download-tmp` as the temp suffix per `DownloadEngine.kt`, so path-based assertions likely still work; verify against the actual implementation).
- `"a download requiring unmetered data is classified blocked_metered when only metered is available, and forceResume restarts it allowing metered"` — rename/adjust: `forceResume` is no longer destructive, so assert the SAME downloadId is reused and the final file's hash still matches (proving true resume, not a restart). Add an explicit assertion that bytes downloaded before the metered-block are still present in the completed file (proof of real resume, not silent restart-from-zero).
- `"no network at all is classified blocked_no_network"` — should need minimal changes; still exercises `setAirplaneMode`.
- `"persisted request metadata survives an app process kill — forceResume still works after relaunch"` — extend or duplicate this test to also cover `killDownloaderProcess()` (Step 2's new helper) specifically, verifying (a) the main process (and its UI) stays alive/responsive after the kill, and (b) the download resumes correctly once the `:downloader` process is respawned by the next command/job.

- [ ] **Step 4: Add a new test for true Range-resume producing a byte-identical file**

Add a new test: start a download of a fixture served with `Accept-Ranges: bytes` support (Vite's static file serving already supports Range requests for files under `/@fs`, so `FIXTURE_URL` should work as-is — verify this assumption against actual Vite behavior, since the design's correctness depends on it), toggle to metered-only mid-download (`setWifiEnabled(false)`), wait for `blocked_metered`, call `forceResume`, toggle Wi-Fi back on isn't needed since forceResume explicitly allows metered — assert the SAME `downloadId` is returned, the download completes, and the completed file's sha256 matches the fixture's known hash (proving byte-for-byte correctness of the resume, not just "it completed").

- [ ] **Step 5: Add a new test for the bound-service snapshot-on-connect reattach path**

Add a test replacing/extending the old `listDownloads()`-based reattach test: start a download, force-stop the WHOLE app (`forceStopApp()`), relaunch (`startApp()`), and assert the UI (or a direct `listDownloads()` call through the guest-js bridge) reflects the in-progress download's current state without needing a fresh event — this now flows through `DownloaderPlugin`'s bind + `CMD_REQUEST_SNAPSHOT` path (Task 6) instead of `DownloadManager`'s cursor.

- [ ] **Step 6: Add a new test for forceRestart**

Add a test: seed a `blocked_metered` or `retrying` state with partial bytes downloaded, call `forceRestart`, assert (a) a data-loss warning was NOT required by the plugin itself (the plugin has no opinion — matches the existing doc-comment pattern), (b) the resulting download starts from 0 bytes (the old partial temp file is gone), and (c) the final completed file still matches the fixture's hash (proves the restart-from-zero path produces a correct file, not just any file).

- [ ] **Step 7: Remove the blocked_size_cap-specific test if one exists**

Check whether `file-downloader.spec.ts` has any test asserting `blocked_size_cap` classification specifically (search for the string) — if so, delete it; no equivalent state exists in the new engine.

- [ ] **Step 8: Attempt the emulator suite**

Run: `npm run test:android -- file-downloader.spec.ts` (or the targeted equivalent per AGENTS.md's test:android invocation).
Expected in this sandbox: BLOCKED (no `/dev/kvm`) — per AGENTS.md, this is the anticipated outcome here, not a failure to work around. Record this in the SDD ledger exactly as PR #104's own Task 5 did. Do NOT skip attempting it.

- [ ] **Step 9: Fall back to the build-only verification ceiling**

Run: `npm run test:android:build`
Expected: PASS (compiles the whole Android app + this plugin's Kotlin against the real Gradle/Kotlin toolchain, catching manifest/signature issues the emulator run would also catch, short of actually exercising the runtime behavior).

- [ ] **Step 10: Commit**

```bash
git add tests/android/file-downloader.spec.ts tests/android/helpers/emulator.ts
git commit -m "Update Android emulator coverage for the UIDT engine: process isolation, true resume, forceRestart"
```

---

### Task 11 (lowest priority — cuttable): Notification deep-link into LocalModelSection

Explicitly deferred per the design spec's Non-Goals: this task exists so it CAN be picked up, but must not block merging everything else. If time/complexity runs out, stop here and ship without it — Task 5 already ships a plain, functional notification.

**Files:**
- Modify: `src-tauri/plugins/tauri-plugin-file-downloader/android/src/main/java/app/pidroid/plugins/downloader/DownloadEngine.kt` (notification `PendingIntent`)
- Investigate: how PiDroid's existing deep-link mechanism works (`docs/architecture/` — search for deep-link docs; `tests/android/deep-link.spec.ts` exists per the repo's test list, read it for the established pattern) before implementing, since this plugin is standalone-extractable and must not hardcode a PiDroid-specific deep-link URI without checking how the rest of the app already does this.

**Interfaces:**
- Consumes: whatever deep-link mechanism the investigation above finds (likely an `Intent` with a specific action/URI `MainActivity` already knows how to route to the Local Models settings screen).

- [ ] **Step 1: Investigate the existing deep-link pattern**

Read `tests/android/deep-link.spec.ts` and search `docs/architecture/` for how PiDroid currently routes a deep-link `Intent` to a specific in-app screen. Determine the exact `Intent` shape needed to land on the Local Models settings section specifically — this may require a NEW deep-link route if one doesn't already exist for that screen, which would expand this task's scope significantly (out of scope for this plan if so — stop and report back rather than inventing a new app-wide routing mechanism unilaterally).

- [ ] **Step 2: If a suitable existing route is found, wire it into the notification**

In `DownloadEngine.postNotification`, add `.setContentIntent(PendingIntent.getActivity(appContext, downloadId.toInt(), deepLinkIntent, PendingIntent.FLAG_IMMUTABLE))` using whatever `Intent` Step 1 determined.

- [ ] **Step 3: Add Android emulator coverage**

Extend `tests/android/file-downloader.spec.ts` (or a dedicated new spec) with a test that starts a download, taps the notification (via `adb shell` notification-interaction commands or the existing pattern `deep-link.spec.ts` uses), and asserts the app lands on the Local Models settings screen with the relevant entry visible.

- [ ] **Step 4: Attempt verification, commit if completed**

Same BLOCKED-in-this-sandbox caveat as Task 10 applies. If this task is completed, commit with:
```bash
git commit -m "Add notification deep-link into Local Models settings for in-progress downloads"
```
If NOT completed (scope turned out too large, or the investigation in Step 1 found no suitable existing route), explicitly skip it and note in the SDD ledger and the final PR description that this was deferred exactly as the design spec anticipated — this is an accepted, planned outcome, not a failure.

---

## Self-Review Notes

- **Spec coverage:** every section of `docs/superpowers/specs/2026-08-06-uidt-download-engine-design.md` maps to a task — Architecture/Components → Tasks 3-6, Wire contract changes → Task 7-8, Error handling → covered inline across Tasks 4/10 (server-doesn't-support-ranges and validator-mismatch both fall out of `interpretResumeResponse`'s FRESH_DOWNLOAD branch; process-force-stop recovery → Task 10 Step 3/6; device reboot → same persisted-store mechanism as PR #104, already covered by `DownloadRequestStore`'s existing reboot-survival property, no new task needed), Testing strategy → Task 2 (JUnit) + Tasks 8/9/10 (vitest/Playwright/emulator), Non-goals → Task 11 explicitly scoped last/cuttable, iOS/DownloadManager-fallback/multi-connection correctly excluded (no task references them).
- **Type consistency:** `DownloadRequestMetadata` (Task 3) gains `bytesDownloaded`/`validator`, consumed identically in Task 4's `DownloadEngine` and nowhere else redeclared. `DownloadIpcProtocol` (Task 2) constants are used identically in Task 5 (`DownloadEngineBindService`) and Task 6 (`DownloaderPlugin`) — same key names, same `what` values, no drift. `DownloadEventSnapshot`/`DownloadEntrySnapshot` (Task 4) match the Bundle keys Task 5 reads/writes and the payload shapes Task 6 reconstructs. `classify`/`TransferPhase`/`MeteredAvailability` (Task 2) signatures match their Task 4 call sites exactly.
- **Placeholder scan:** no TBD/TODO; Task 11's Step 1 "investigate, may expand scope" is a deliberate, explicit early-exit for a genuinely deferred/optional task, not a placeholder for required work.

## Post-merge fixes: Android emulator-test findings (2026-08-07)

Running the full `tests/android/file-downloader.spec.ts` + `local-llm.spec.ts` suite on a real emulator (`sdk_gphone64_x86_64`, a non-rootable Play-store image — the common case) surfaced five bugs the emulator layer catches but CI does not (CI has no emulator). Three are already fixed and pushed on this branch; two remain and are specified below as Tasks 12–13 for a follow-up agent to implement.

**Already fixed on this branch (context — do NOT redo):**
1. `AndroidManifest.xml` was missing `android.permission.ACCESS_NETWORK_STATE`, which `JobScheduler.schedule()` requires for any job carrying a connectivity constraint (`UidtScheduler` sets `setRequiredNetwork(...)`). Without it every download threw at schedule time. → added the permission.
2. **`DownloaderPlugin`'s inbound IPC was delivered on the main thread, self-deadlocking every blocking `@Command`.** Root cause confirmed by thread-name instrumentation: Tauri `@Command` methods run on the **main (UI) thread** on this wry build (tid==pid), *not* the separate "JS-bridge dispatch thread" the reply-correlation comments assumed. `listDownloads()` blocked that thread on its snapshot-reply latch, but the `Messenger` reply (a main-looper `Handler`) and the `ServiceConnection` callbacks (default `bindService`) were delivered on the *same* main thread — so the blocked `@Command` prevented the callback that would unblock it. The `EVT_SNAPSHOT` reply was observed being processed on `main` exactly 2.0 s after `listDownloads` entry, i.e. only after the latch had already timed out. → introduced a dedicated `HandlerThread` **`ipcThread`** ("pidroid-downloader-ipc") and moved BOTH the `Messenger` `incomingHandler` AND the `ServiceConnection` callbacks (via the API-29 `bindService(intent, flags, Executor, conn)` overload, with `ipcExecutor = Executor { incomingHandler.post(it) }`) onto it. **Tasks 12–13 below build on this `ipcThread` and its established invariants — read `DownloaderPlugin.kt`'s current state first.**
3. `tests/android/helpers/emulator.ts` `killDownloaderProcess()` used a bare `adb shell kill -9 <pid>`, which the `shell` user (uid 2000) cannot use on the app's own `:downloader` process (fails "Operation not permitted" on any non-rooted device). → routed through `run-as PACKAGE kill -9`.

These three moved `file-downloader.spec.ts` from 4/14 → 10/14 passing and made `local-llm.spec.ts` fully green. Tasks 12–13 fix the remaining 4.

### Task 12: Deliver a download's initial classification event even when the client hasn't registered its Channel yet (fixes `blocked_no_network`)

**Files:**
- Modify: `src-tauri/plugins/tauri-plugin-file-downloader/android/src/main/java/app/pidroid/plugins/downloader/DownloaderPlugin.kt`

**Root cause (confirmed):** `DownloadEngine.startDownload` calls `emitCurrentState(id)` (its initial classification) *during* the call, and `DownloadEngineBindService.handleCommand`'s `CMD_START_DOWNLOAD` branch broadcasts that event (`replyTargets` already contains this client's `replyTo`, added at the top of `handleCommand`) **before** it calls `replyResult(replyTo, id)`. Both messages are delivered in that order on `ipcThread`. But `DownloaderPlugin.startDownload` only registers the caller's `Channel` (`channels[downloadId] = args.onEvent`) inside the *reply* closure — so the initial `EVT_DOWNLOAD_EVENT` reaches `handleEvent` while `channels[id]` is still empty and is dropped (`channels[downloadId] ?: return`). A download that goes on to transfer emits later events that arrive post-registration, so this is invisible for the happy path. But a download that starts already network-blocked (`blocked_no_network` in airplane mode; `blocked_metered` with metered-only) emits that single classification and nothing more until connectivity changes, so the drop strands the caller with `events=[]`. This is a real production bug, not just a test artifact: a download started with no network never notifies the UI of its blocked state. `tests/android/file-downloader.spec.ts` "no network at all is classified blocked_no_network" reproduces it deterministically.

**Fix — buffer events for an as-yet-unregistered id and flush on registration:**

- [ ] **Step 1: Add a buffer + a lock next to `channels`.**
  ```kotlin
  // channels is already: private val channels = ConcurrentHashMap<Long, Channel>()
  private val channelLock = Any()
  // Events can arrive before this client registers its Channel for an id
  // (the engine's initial classification is broadcast before the command
  // reply that hands us the id — see this task's root cause). Buffer them
  // per-id and flush the instant a Channel registers. Bounded so a stray
  // broadcast for an id this client never registers can't grow it without
  // limit (e.g. a late duplicate for an already-completed, channel-removed
  // download).
  private val bufferedEvents = LinkedHashMap<Long, ArrayDeque<DownloadEventPayload>>()
  ```
  Add `private const val`s (or companion) `MAX_BUFFERED_IDS = 16` and `MAX_BUFFERED_EVENTS_PER_ID = 8`.

- [ ] **Step 2: Add `registerChannel` and route all four registration sites through it.** Replace every `channels[downloadId] = args.onEvent` (in the `startDownload`, `forceResume`, `forceRestart` reply closures) and `channels[args.downloadId] = args.onEvent` (in `watchDownload`) with `registerChannel(<id>, args.onEvent)`:
  ```kotlin
  /** Registers [onEvent] for [downloadId] and immediately delivers any
   * events that arrived before this call (see [bufferedEvents]). */
  private fun registerChannel(downloadId: Long, onEvent: Channel) {
      val pending: List<DownloadEventPayload>
      synchronized(channelLock) {
          channels[downloadId] = onEvent
          pending = bufferedEvents.remove(downloadId)?.toList() ?: emptyList()
      }
      for (payload in pending) {
          onEvent.sendObject(payload)
          if (payload.status == "complete" || payload.status == "failed") {
              synchronized(channelLock) { channels.remove(downloadId) }
          }
      }
  }
  ```

- [ ] **Step 3: Make `handleEvent` buffer instead of drop when no Channel is registered.** Build the `DownloadEventPayload` first, then under `channelLock` either capture the live channel or buffer:
  ```kotlin
  private fun handleEvent(msg: Message) {
      val data = msg.data
      val downloadId = data.getLong(DownloadIpcProtocol.KEY_DOWNLOAD_ID)
      val status = data.getString(DownloadIpcProtocol.KEY_STATUS)!!
      val payload = DownloadEventPayload(
          downloadId = downloadId,
          status = status,
          bytesDownloaded = data.getLong(DownloadIpcProtocol.KEY_BYTES_DOWNLOADED),
          totalBytes = data.getLong(DownloadIpcProtocol.KEY_TOTAL_BYTES),
          reason = data.getString(DownloadIpcProtocol.KEY_REASON),
          absolutePath = data.getString(DownloadIpcProtocol.KEY_ABSOLUTE_PATH),
      )
      val channel = synchronized(channelLock) {
          val existing = channels[downloadId]
          if (existing == null) {
              val q = bufferedEvents.getOrPut(downloadId) { ArrayDeque() }
              q.addLast(payload)
              while (q.size > MAX_BUFFERED_EVENTS_PER_ID) q.removeFirst()
              while (bufferedEvents.size > MAX_BUFFERED_IDS) {
                  bufferedEvents.remove(bufferedEvents.keys.first())
              }
          }
          existing
      }
      if (channel == null) return
      channel.sendObject(payload)
      if (status == "complete" || status == "failed") {
          synchronized(channelLock) { channels.remove(downloadId) }
      }
  }
  ```

**Correctness notes for the implementer:**
- The lock is required because `handleEvent` runs on `ipcThread` while `watchDownload`'s `registerChannel` runs on the main thread. `startDownload`/`forceResume`/`forceRestart`'s reply closures run on `ipcThread` (they are invoked from `incomingHandler`), so for the actual start-race the buffer-then-flush is same-thread and ordering is exact. For the `watchDownload` (main-thread) path a buffered event could in theory be delivered slightly out of order relative to a concurrent live event; that is benign (re-attach, not the initial-classification case) and not worth extra machinery.
- No event is delivered twice: under the lock, `handleEvent` either sees the channel (direct send, no buffering) or buffers (channel null); `registerChannel` under the lock sets the channel then removes+returns the buffer. Exactly-once holds.

**Verification:** `npm run test:android tests/android/file-downloader.spec.ts` — "no network at all is classified blocked_no_network" now passes (`reachedBlocked === true`), and no regression in the happy-path tests.

### Task 13: Stop blocking the main/UI thread in `@Command` methods — run IPC on a dedicated command thread (fixes the post-kill / post-relaunch "download engine service is not bound" failures)

**Files:**
- Modify: `src-tauri/plugins/tauri-plugin-file-downloader/android/src/main/java/app/pidroid/plugins/downloader/DownloaderPlugin.kt`

**Root cause (confirmed):** `@Command` methods run on the **main (UI) thread** (see Already-fixed #2). `awaitBind()` blocks that thread on `bindLatch` (currently `await(2, SECONDS)`), and `listDownloads()` additionally blocks it on the snapshot-reply latch. After a `:downloader` process kill or a whole-app relaunch, a command issued during the rebind window must wait for a **cold** `:downloader` process start, which on this emulator exceeds 2 s → `awaitBind` gives up, `outgoingMessenger` is still null, and the command fails "download engine service is not bound". The 2 s cannot simply be raised: blocking the main/UI thread > ~5 s triggers an ANR. The three tests this breaks — "…blocked_metered…forceResume…", "persisted request metadata survives an app process kill", "a fresh bind's snapshot reattaches…after a whole-app relaunch" — are the ones that issue a command as the first action after a kill/relaunch. (They are timing-sensitive: on a faster host the cold rebind can beat 2 s and they pass, which is why they were green when the feature was authored.)

**Fix — never block the main thread; run every command's `awaitBind`+send+wait on a dedicated command thread, and resolve the `Invoke` asynchronously.** This completes the threading model whose first half (Already-fixed #2) moved *inbound* IPC off the main thread.

**The three-thread invariant (state it in a class comment; it is the crux):**
- **main (UI) thread** — where Tauri delivers `@Command` calls. Must never block on IPC (ANR). Each `@Command` posts its body to `cmdThread` and returns immediately; the `Invoke` is resolved/rejected later from `cmdThread` or `ipcThread` (Tauri allows async resolution from any thread).
- **`cmdThread`** (new `HandlerThread` "pidroid-downloader-cmd") — runs every command body: `awaitBind()`, `sendAwaitingReply(...)`, and (for `listDownloads`) the snapshot-reply latch wait. Blocking here is safe (not the UI thread) so `awaitBind`'s timeout can be raised to tolerate a cold `:downloader` start (use `10` seconds).
- **`ipcThread`** (existing) — delivers `Messenger` replies/events and `ServiceConnection` callbacks, i.e. it is what counts down `bindLatch` (in `onServiceConnected`) and the snapshot latch (via the reply closure). It MUST stay distinct from `cmdThread`: if a command's `awaitBind`/latch wait ran on the same thread that must deliver the countdown, that is exactly the self-deadlock Already-fixed #2 removed — re-introducing it on a different thread would be the same bug. Do not merge the two threads.

- [ ] **Step 1: Add `cmdThread` and post command bodies to it.** Add `private val cmdThread = HandlerThread("pidroid-downloader-cmd").apply { start() }` and `private val cmdHandler = Handler(cmdThread.looper)`. Wrap the body of each sending `@Command` — `startDownload`, `forceResume`, `forceRestart`, `cancelDownload`, `removeDownload`, `listDownloads` — in `cmdHandler.post { ... }`. `parseArgs(...)` may stay on the calling (main) thread before the post if convenient, but everything from `awaitBind()`/`sendAwaitingReply(...)` onward MUST run inside the post. `watchDownload` sends nothing (it only calls `registerChannel` from Task 12) — it needs no post, but keep its `registerChannel` lock (Task 12) since it now runs on main while replies/flush run on `ipcThread`.
- [ ] **Step 2: Raise `awaitBind`'s timeout.** Change `bindLatch.await(2, TimeUnit.SECONDS)` to `bindLatch.await(10, TimeUnit.SECONDS)`. This is now safe because `awaitBind` only ever runs on `cmdThread` (never the UI thread). Update its doc comment: the old "~hundreds of ms rebind" reasoning was for a *warm* rebind; a cold `:downloader` process start after a kill/relaunch can take several seconds, and the wait no longer risks an ANR.
- [ ] **Step 3: Convert `listDownloads` to resolve asynchronously.** Its existing `CountDownLatch(1)` + `latch.await(2, SECONDS)` + `invoke.resolveObject/reject` pattern is fine to keep AS-IS *inside the `cmdHandler.post { }`* — the latch is now awaited on `cmdThread`, and the `EVT_SNAPSHOT` reply that counts it down still arrives on `ipcThread`, so the two are distinct and it no longer deadlocks. Leave the snapshot latch at 2 s (the reply is fast once bound). Just ensure the whole method body (including `awaitBind()`) is inside the post and that `invoke` is resolved/rejected on `cmdThread`.
- [ ] **Step 4: `onDestroy` — also `cmdThread.quitSafely()`** alongside the existing `ipcThread.quitSafely()`.
- [ ] **Step 5: Reconcile the reply-correlation comments.** The big `pendingReplies` doc comment argues FIFO correctness from "every `@Command` runs on Tauri's single JS-bridge dispatch thread … with `sendLock` serialising across threads". That conclusion still holds — update the specifics: sends now originate on `cmdThread` (command bodies) and `ipcThread` (`requestSnapshot` from `onServiceConnected`), and Tauri still dispatches `@Command`s serially so `cmdHandler`'s FIFO queue preserves inter-command order; `sendLock` still makes each "push closure + `messenger.send`" atomic across both threads. Nothing about the correlation invariant changes; only the identity of the sending threads does.

**Correctness notes for the implementer:**
- Tauri dispatches `@Command`s one at a time on the main thread, and a single `cmdHandler` is a FIFO queue, so posting bodies to it preserves send order between commands — the property `pendingReplies` relies on. Do not use a multi-thread executor for `cmdThread`; it must be single-threaded.
- `invoke.resolve/reject` from a background thread is supported by Tauri's Android plugin layer (the existing async reply closures already reject from `ipcThread`).
- Do not touch `DownloadEngine` or `DownloadEngineBindService`; this is entirely a `DownloaderPlugin` threading change.

**Verification:** `npm run test:android tests/android/file-downloader.spec.ts` — all 14 pass, including the three kill/relaunch tests, run several times to shake out the former timing sensitivity. Then the full `npm run test:android` must be green (mandatory for worker-side changes per AGENTS.md). Also sanity-check no ANR is logged for `app.pidroid` in `adb logcat` across a run (`grep -i "ANR in app.pidroid"`).
