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
import java.io.File

/**
 * Robolectric coverage for `DownloadEngine.sweepModelFiles` — the file-level
 * orphan reclamation of the downloads `models/` subtree. Robolectric's shadowed
 * `getExternalFilesDir` gives a real temp `getDownloadsRoot()`, so this drives
 * the actual walk/delete against real files.
 *
 * Singleton-state note (see DownloadEnginePauseResumeTest): `DownloadEngine` is
 * a shared process-local singleton across the Robolectric run, so each test
 * clears the `models/` tree up front and seeds live downloads under unique ids.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class SweepModelFilesTest {

    private var nextId = 970_001L

    @Before
    fun setUp() {
        DownloadEngine.init(ApplicationProvider.getApplicationContext())
        File(DownloadEngine.getDownloadsRoot(), "models").deleteRecursively()
    }

    private fun write(rel: String) {
        val f = File(DownloadEngine.getDownloadsRoot(), rel)
        f.parentFile?.mkdirs()
        f.writeBytes(ByteArray(4))
    }

    private fun exists(rel: String) = File(DownloadEngine.getDownloadsRoot(), rel).exists()

    private fun seedLive(rel: String) {
        DownloadEngine.requestStoreForTest().put(
            nextId++,
            DownloadRequestMetadata(
                url = "https://example.invalid/$rel",
                relativePath = rel,
                headers = null,
                allowMetered = true,
                title = null,
                description = null,
                bytesDownloaded = 0L,
                paused = false,
            ),
        )
    }

    @Test
    fun `keeps catalog paths and live download files, deletes orphans, prunes empty dirs`() {
        val keepPath = "models/entry-a/portable/model.litertlm"
        write(keepPath)

        // Orphans: an old pre-<soc> path, a removed catalog entry, and a stale
        // temp for a path that is not a live download.
        write("models/entry-a/model.litertlm")
        write("models/old-removed/portable/model.litertlm")
        write("$keepPath.pidroid-download-tmp")

        // A live (in-progress) download whose final path is NOT in the caller
        // keep-set: it and its temp must survive via requestStore.
        val livePath = "models/entry-b/portable/model.litertlm"
        seedLive(livePath)
        write(livePath)
        write("$livePath.pidroid-download-tmp")

        val deleted = DownloadEngine.sweepModelFiles(setOf(keepPath))

        assertTrue("catalog slot kept", exists(keepPath))
        assertTrue("live download kept", exists(livePath))
        assertTrue("live download temp kept", exists("$livePath.pidroid-download-tmp"))
        assertFalse("pre-<soc> orphan deleted", exists("models/entry-a/model.litertlm"))
        assertFalse("removed-entry orphan deleted", exists("models/old-removed/portable/model.litertlm"))
        assertFalse("stale non-live temp reclaimed", exists("$keepPath.pidroid-download-tmp"))
        assertFalse("emptied dir pruned", File(DownloadEngine.getDownloadsRoot(), "models/old-removed").exists())
        assertEquals(3, deleted)
    }

    @Test
    fun `absent models directory is a no-op`() {
        assertEquals(0, DownloadEngine.sweepModelFiles(setOf("models/x/portable/model.litertlm")))
    }
}
