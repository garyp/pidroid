package app.pidroid.plugins.downloader

import android.app.Notification
import android.content.Context
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * Robolectric-backed coverage for `DownloadEngine.buildNotification` (and,
 * through it, `actionsFor`) -- the first genuinely Android-framework-
 * dependent test in this codebase. Contrast `ClassificationTest`,
 * `DownloadStateTest`, `RangeResumeTest`, and `NotificationFormattingTest`,
 * all deliberately pure-JVM: `Notification`/`Notification.Builder` (and the
 * `extras` Bundle / `actions` array this suite reads back) are real
 * Android framework classes with no meaningful behavior outside a
 * (real or simulated) Android runtime, so there is no way to exercise the
 * actual `Notification.Builder` assembly with plain JUnit the way
 * `NotificationFormattingTest` exercises the pure `formatPercent`/
 * `formatRemainingTime`/`formatByteSize` functions `buildNotification`
 * composes.
 *
 * Also covers the two assertions that used to live in
 * `tests/android/notifications.spec.ts`'s "declares POST_NOTIFICATIONS in
 * the installed APK's manifest" test (see [declares POST_NOTIFICATIONS...]
 * below) -- Robolectric loads this MODULE's own merged `AndroidManifest.xml`
 * (declaring `POST_NOTIFICATIONS` for its own reasons -- see that
 * manifest's doc comment) into its simulated `PackageManager`, which is a
 * faster, real check of the same underlying fact for a different manifest
 * than the emulator spec's device-installed-APK check. It does NOT prove
 * anything about the main app module's manifest (a separate file, where the
 * actual runtime permission *request* lives, in `MainActivity.kt`) -- see
 * this test's own doc comment for the distinction, and
 * `tests/android/notifications.spec.ts`'s remaining test for what still has
 * to stay emulator-based.
 *
 * Singleton-state note: `DownloadEngine` is a process-local singleton
 * `object` (see its own class doc in `DownloadEngine.kt`). Robolectric does
 * NOT give each `@Test` method a fresh instance of it the way
 * `DownloadStateTest` gets a fresh `DownloadState()` per test -- every test
 * method that runs in the same Robolectric sandbox (same `@Config`, so in
 * practice every test in this file) shares this ONE `DownloadEngine`
 * object, and its `requestStore`/`states` maps persist across test methods
 * within it. Resetting the whole engine between tests isn't practical
 * (`init()`'s own `initialized` guard is a one-way latch, by design -- see
 * its doc comment) and wouldn't be representative of the real singleton's
 * behavior anyway. Instead, every test here calls [seed] for its OWN,
 * never-reused downloadId, so tests cannot collide with each other's
 * `requestStore`/`DownloadState` entries -- exactly the isolation two real,
 * unrelated downloads get from each other in production, where the engine
 * is ALSO one shared singleton. See `DownloadEngine.requestStoreForTest`/
 * `.stateForTest`'s own doc comment for why those seams exist (skipping
 * `startDownload`'s full OkHttp/UidtScheduler flow, which has nothing to do
 * with what `buildNotification` renders).
 *
 * `@Config(sdk = [34])`: this module's own `compileSdk`/`minSdk` are both 34
 * (see `build.gradle.kts`; the app module is ahead at compileSdk 36, but
 * this plugin is not), and its `AndroidManifest.xml` declares no
 * `targetSdkVersion` of its own for Robolectric to infer one from. Pinning
 * explicitly avoids depending on whatever Robolectric's un-configured
 * default resolves to for a library module's merged test manifest.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class NotificationContentTest {

    /** Monotonically increasing, so every test in this file gets a
     * downloadId no other test in this file (or run of this file within
     * the same Robolectric sandbox) has ever used -- see this class's own
     * doc comment for why that isolation matters. Starts well above any
     * range a real download would plausibly use, purely so a stray
     * collision is easy to spot in a failure message. */
    private var nextTestId = 900_001L

    @Before
    fun setUp() {
        DownloadEngine.init(ApplicationProvider.getApplicationContext())
    }

    /** Seeds a fresh, never-reused downloadId with the given content via
     * `DownloadEngine`'s test seams, then returns it. `url`/`relativePath`
     * are irrelevant to `buildNotification` and given fixed
     * (`downloadId`-unique, so [DownloadRequestStore] sees them as distinct
     * entries) placeholder values. */
    private fun seed(
        title: String = "gemma-3-4b-it.Q4_K_M.gguf",
        paused: Boolean = false,
        bytesDownloaded: Long = 0L,
        totalBytes: Long = 0L,
        bytesPerSecond: Double = 0.0,
    ): Long {
        val id = nextTestId++
        DownloadEngine.requestStoreForTest().put(
            id,
            DownloadRequestMetadata(
                url = "https://example.invalid/model-$id.gguf",
                relativePath = "models/model-$id.gguf",
                headers = null,
                allowMetered = true,
                title = title,
                description = null,
                bytesDownloaded = bytesDownloaded,
                paused = paused,
            ),
        )
        val state = DownloadEngine.stateForTest(id)
        state.totalBytes = totalBytes
        if (bytesPerSecond > 0.0) {
            // Bootstrap sample: resetSpeedSample zeroes the rate, and the
            // very next recordSpeedSample (no prior smoothing target to
            // blend against) reports the instant rate directly -- see
            // DownloadState.recordSpeedSample's own doc comment. An
            // elapsedSeconds of exactly 1.0 here makes the instant rate
            // exactly `bytesPerSecond`, with no rounding to account for.
            state.resetSpeedSample(bytesAlreadyWritten = 0L, nowMs = 0L)
            state.recordSpeedSample(writtenBytes = bytesPerSecond.toLong(), nowMs = 1_000L)
        }
        return id
    }

    private fun actionTitles(notification: Notification): Set<String> =
        (notification.actions ?: emptyArray()).map { it.title.toString() }.toSet()

    // --- Running, determinate progress --------------------------------------

    @Test
    fun `running with a known total shows determinate progress, subtext, and content text`() {
        val id = seed(
            title = "my-model.gguf",
            bytesDownloaded = 2_500_000L,
            totalBytes = 10_000_000L,
            bytesPerSecond = 50_000.0,
        )

        val notification = DownloadEngine.buildNotification(id)

        assertEquals("my-model.gguf", notification.extras.getString(Notification.EXTRA_TITLE))

        val pct = formatPercent(2_500_000L, 10_000_000L)!!
        assertEquals(pct, notification.extras.getInt(Notification.EXTRA_PROGRESS))
        assertEquals(100, notification.extras.getInt(Notification.EXTRA_PROGRESS_MAX))
        assertFalse(notification.extras.getBoolean(Notification.EXTRA_PROGRESS_INDETERMINATE))
        assertEquals("$pct%", notification.extras.getString(Notification.EXTRA_SUB_TEXT))

        val contentText = notification.extras.getString(Notification.EXTRA_TEXT).orEmpty()
        assertTrue(
            "content text must show bytes-downloaded/total",
            contentText.contains("${formatByteSize(2_500_000L)} of ${formatByteSize(10_000_000L)}"),
        )
        assertTrue(
            "content text must show the current transfer speed",
            contentText.contains("${formatByteSize(50_000L)}/s"),
        )
        val eta = formatRemainingTime(remainingBytes = 10_000_000L - 2_500_000L, bytesPerSecond = 50_000.0)
        assertNotNull("this scenario has enough info to compute an ETA", eta)
        assertTrue("content text must show the remaining-time estimate", contentText.contains("$eta left"))

        assertEquals(setOf("Pause", "Cancel"), actionTitles(notification))
    }

    // --- Running, indeterminate progress -------------------------------------

    @Test
    fun `running with an unknown total shows indeterminate progress and no subtext`() {
        val id = seed(bytesDownloaded = 1_000_000L, totalBytes = 0L)

        val notification = DownloadEngine.buildNotification(id)

        assertTrue(
            "an unknown total must produce an indeterminate progress bar",
            notification.extras.getBoolean(Notification.EXTRA_PROGRESS_INDETERMINATE),
        )
        assertEquals(100, notification.extras.getInt(Notification.EXTRA_PROGRESS_MAX))
        assertFalse(
            "an unknown total has no percentage to show in the subtext",
            notification.extras.containsKey(Notification.EXTRA_SUB_TEXT),
        )
        val contentText = notification.extras.getString(Notification.EXTRA_TEXT).orEmpty()
        assertTrue(contentText.contains("${formatByteSize(1_000_000L)} downloaded"))

        assertEquals(setOf("Pause", "Cancel"), actionTitles(notification))
    }

    // --- Paused ----------------------------------------------------------------

    @Test
    fun `paused shows no progress bar, a paused content text, and Resume not Pause`() {
        val id = seed(paused = true, bytesDownloaded = 3_000_000L, totalBytes = 8_000_000L)

        val notification = DownloadEngine.buildNotification(id)

        assertFalse(
            "a paused download must not show a progress bar at all -- determinate or indeterminate",
            notification.extras.containsKey(Notification.EXTRA_PROGRESS),
        )
        // The percentage subtext is NOT gated on `paused` in buildNotification
        // -- it's computed from bytesDownloaded/totalBytes regardless of
        // whether anything is actively transferring right now, so it still
        // shows while paused.
        val pct = formatPercent(3_000_000L, 8_000_000L)!!
        assertEquals("$pct%", notification.extras.getString(Notification.EXTRA_SUB_TEXT))

        val contentText = notification.extras.getString(Notification.EXTRA_TEXT).orEmpty()
        assertTrue("paused content text must say so", contentText.startsWith("Paused"))
        assertTrue(
            contentText.contains("${formatByteSize(3_000_000L)} of ${formatByteSize(8_000_000L)}"),
        )

        val titles = actionTitles(notification)
        assertTrue("Resume must be present while paused", "Resume" in titles)
        assertFalse("Pause must NOT be present while paused", "Pause" in titles)
        assertTrue("Cancel is always present", "Cancel" in titles)
        assertEquals("the action set must be EXACTLY Resume + Cancel, nothing else", setOf("Resume", "Cancel"), titles)
    }

    // --- Running (not paused) ----------------------------------------------------

    @Test
    fun `running (not paused) shows Pause not Resume`() {
        val id = seed(paused = false, bytesDownloaded = 500_000L, totalBytes = 1_000_000L)

        val notification = DownloadEngine.buildNotification(id)

        val titles = actionTitles(notification)
        assertTrue("Pause must be present while running", "Pause" in titles)
        assertFalse("Resume must NOT be present while running", "Resume" in titles)
        assertTrue("Cancel is always present", "Cancel" in titles)
        assertEquals("the action set must be EXACTLY Pause + Cancel, nothing else", setOf("Pause", "Cancel"), titles)
    }

    // --- Actions wire real, distinguishable PendingIntents ------------------------

    @Test
    fun `every action carries a non-null PendingIntent, distinguishable per download and per action`() {
        val runningId = seed(paused = false, bytesDownloaded = 100L, totalBytes = 1_000L)
        val pausedId = seed(paused = true, bytesDownloaded = 100L, totalBytes = 1_000L)

        val runningActions = DownloadEngine.buildNotification(runningId).actions!!.associateBy { it.title.toString() }
        val pausedActions = DownloadEngine.buildNotification(pausedId).actions!!.associateBy { it.title.toString() }

        for (action in runningActions.values + pausedActions.values) {
            assertNotNull("every notification action must carry a PendingIntent", action.actionIntent)
        }

        // Two different downloads' Cancel actions must not resolve to the
        // same PendingIntent -- see DownloadActionReceiver's request-code
        // collision-avoidance scheme (folding downloadId into the request
        // code): if this ever collided, tapping Cancel on one download's
        // notification could cancel a completely different download.
        assertNotEquals(
            "different downloads must get different Cancel PendingIntents",
            runningActions.getValue("Cancel").actionIntent,
            pausedActions.getValue("Cancel").actionIntent,
        )
        // Pause and Cancel for the SAME download must also be distinct
        // PendingIntents from each other (different action offsets).
        assertNotEquals(
            "Pause and Cancel for the same download must be distinct PendingIntents",
            runningActions.getValue("Pause").actionIntent,
            runningActions.getValue("Cancel").actionIntent,
        )
    }

    // --- Manifest (moved from tests/android/notifications.spec.ts) ---------------

    /**
     * The Robolectric-side half of the scope correction in Task 4's plan
     * section: converts the emulator spec's "declares POST_NOTIFICATIONS in
     * the installed APK's manifest" assertion into a Robolectric check
     * against THIS PLUGIN's own merged `AndroidManifest.xml` (see
     * `src/main/AndroidManifest.xml`'s own doc comment for why it declares
     * the permission independently of the main app module).
     *
     * Deliberately does NOT claim to prove anything about the main app
     * module's manifest (a different file, at a different Gradle project
     * boundary) -- Robolectric here loads only the manifest merged into
     * THIS test's classpath, i.e. this plugin module's own. See
     * `tests/android/notifications.spec.ts`'s header comment for where the
     * main-app-manifest-adjacent behavior (the runtime permission request
     * `MainActivity.onCreate` fires) still lives, and why it stays
     * emulator-based rather than moving here too.
     */
    @Test
    fun `this plugin's own manifest declares POST_NOTIFICATIONS`() {
        val context = ApplicationProvider.getApplicationContext<Context>()
        val packageInfo = context.packageManager.getPackageInfo(
            context.packageName,
            android.content.pm.PackageManager.GET_PERMISSIONS,
        )
        val requestedPermissions = packageInfo.requestedPermissions?.toList().orEmpty()
        assertTrue(
            "this plugin module's own AndroidManifest.xml must declare POST_NOTIFICATIONS " +
                "(requested: $requestedPermissions)",
            "android.permission.POST_NOTIFICATIONS" in requestedPermissions,
        )
    }
}
