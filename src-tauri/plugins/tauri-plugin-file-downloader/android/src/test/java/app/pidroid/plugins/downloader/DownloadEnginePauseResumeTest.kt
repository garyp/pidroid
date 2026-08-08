package app.pidroid.plugins.downloader

import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * Robolectric-backed coverage for `DownloadEngine.pauseDownload`/
 * `.unpauseDownload` THEMSELVES — not just the `requestStore`/`DownloadState`
 * pokes `NotificationContentTest`'s `seed()` uses to drive `buildNotification`
 * in isolation. Whole-branch review of the notification-actions phase found
 * that no test anywhere in the stack (Kotlin, Rust, Playwright, or the
 * Android-emulator spec, which is disclosed-unverified in this sandbox — see
 * `tests/android/download-notification-actions.spec.ts`) had ever called the
 * real `pauseDownload`/`unpauseDownload` methods and asserted on their
 * persistence side effects. This file closes that gap for what Robolectric
 * CAN exercise (`JobScheduler` is shadowed by Robolectric out of the box, so
 * `UidtScheduler.scheduleJob`/`cancelJob` work here without extra setup).
 *
 * Also regression-tests the TOCTOU fix in `pauseDownload`: a concurrent
 * `handleResponseInner` completion (on OkHttp's own callback thread) can, in
 * production, land its own terminal `state.setPhase(...)` in the narrow
 * window between `pauseDownload`'s two terminal-state checks (the guard
 * before persisting `paused`, and the re-check right after) — see that
 * function's own doc comment for the full race. A true two-thread
 * interleaving isn't reproducible in a synchronous JVM test without adding a
 * mocking/synchronization framework this codebase doesn't otherwise use, so
 * `pause on an already-terminal download` below tests the CONSEQUENCE the
 * fix guarantees (never a durable `paused=true` on a COMPLETE/
 * PERMANENT_FAILURE download) by presenting the terminal phase up front,
 * which exercises the same guard logic the second, race-only check shares.
 *
 * Singleton-state note: see `NotificationContentTest`'s own doc comment —
 * `DownloadEngine` is a shared, process-local singleton across every test in
 * this Robolectric sandbox, so every test here uses [seed] for its own,
 * never-reused downloadId.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class DownloadEnginePauseResumeTest {

    private var nextTestId = 950_001L

    @Before
    fun setUp() {
        DownloadEngine.init(ApplicationProvider.getApplicationContext())
    }

    private fun seed(phase: TransferPhase = TransferPhase.RUNNING, paused: Boolean = false): Long {
        val id = nextTestId++
        DownloadEngine.requestStoreForTest().put(
            id,
            DownloadRequestMetadata(
                url = "https://example.invalid/model-$id.gguf",
                relativePath = "models/model-$id.gguf",
                headers = null,
                allowMetered = true,
                title = "model-$id.gguf",
                description = null,
                bytesDownloaded = 0L,
                paused = paused,
            ),
        )
        DownloadEngine.stateForTest(id).setPhase(phase)
        return id
    }

    @Test
    fun `pauseDownload on a running download persists paused and demotes the phase`() {
        val id = seed(phase = TransferPhase.RUNNING)

        DownloadEngine.pauseDownload(id)

        assertTrue("paused must be persisted", DownloadEngine.requestStoreForTest().get(id)?.paused == true)
        assertEquals(TransferPhase.NOT_ATTEMPTED, DownloadEngine.stateForTest(id).phase)
    }

    @Test
    fun `pauseDownload on an already-complete download does not persist paused`() {
        val id = seed(phase = TransferPhase.COMPLETE)

        DownloadEngine.pauseDownload(id)

        assertFalse(
            "a COMPLETE download must never end up with a durable paused=true — PERMANENT_FAILURE/COMPLETE " +
                "do not survive a :downloader process restart and would silently reclassify as \"paused\" " +
                "instead of the correct terminal status (see pauseDownload's own doc comment)",
            DownloadEngine.requestStoreForTest().get(id)?.paused == true,
        )
        assertEquals(
            "the phase itself must be left untouched, not dragged back to NOT_ATTEMPTED",
            TransferPhase.COMPLETE,
            DownloadEngine.stateForTest(id).phase,
        )
    }

    @Test
    fun `pauseDownload on an already-permanently-failed download does not persist paused`() {
        val id = seed(phase = TransferPhase.PERMANENT_FAILURE)

        DownloadEngine.pauseDownload(id)

        assertFalse(DownloadEngine.requestStoreForTest().get(id)?.paused == true)
        assertEquals(TransferPhase.PERMANENT_FAILURE, DownloadEngine.stateForTest(id).phase)
    }

    @Test
    fun `pauseDownload on an unknown downloadId is a no-op`() {
        // No seed() call -- states[id] is empty for an id nothing ever
        // registered. Must not throw (mirrors abortAttempt's own
        // documented no-op-if-unknown contract).
        DownloadEngine.pauseDownload(999_999_999L)
    }

    @Test
    fun `unpauseDownload clears the persisted paused flag and requeues the download`() {
        val id = seed(phase = TransferPhase.NOT_ATTEMPTED, paused = true)

        val result = DownloadEngine.unpauseDownload(id)

        assertEquals("unpauseDownload must resolve with the SAME downloadId, never a new one", id, result)
        assertFalse("paused must be cleared", DownloadEngine.requestStoreForTest().get(id)?.paused == true)
    }

    @Test
    fun `unpauseDownload on an id requestStore does not know about returns null`() {
        // Mirrors forceResume's own null-handling for the same case (see
        // unpauseDownload's doc comment) -- no seed() call, so requestStore
        // has no persisted metadata for this id at all.
        val result = DownloadEngine.unpauseDownload(999_999_998L)

        assertEquals(null, result)
    }

    @Test
    fun `unpauseDownload does not touch allowMetered, unlike forceResume`() {
        val id = nextTestId++
        DownloadEngine.requestStoreForTest().put(
            id,
            DownloadRequestMetadata(
                url = "https://example.invalid/model-$id.gguf",
                relativePath = "models/model-$id.gguf",
                headers = null,
                allowMetered = false,
                title = "model-$id.gguf",
                description = null,
                bytesDownloaded = 0L,
                paused = true,
            ),
        )
        DownloadEngine.stateForTest(id).setPhase(TransferPhase.NOT_ATTEMPTED)

        DownloadEngine.unpauseDownload(id)

        assertFalse(
            "resuming from an explicit user pause must not flip allowMetered -- that flag stays exactly as " +
                "it was before the pause (see unpauseDownload's own doc comment contrasting it with forceResume)",
            DownloadEngine.requestStoreForTest().get(id)?.allowMetered == true,
        )
    }
}
