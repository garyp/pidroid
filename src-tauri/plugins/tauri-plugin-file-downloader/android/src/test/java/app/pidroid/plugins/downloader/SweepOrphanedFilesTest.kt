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
 * Robolectric coverage for `DownloadEngine.sweepOrphanedFiles` — the generic
 * orphan reclamation of an arbitrary downloads-root-relative subtree.
 * Robolectric's shadowed `getExternalFilesDir` gives a real temp
 * `getDownloadsRoot()`, so this drives the actual walk/delete against real
 * files. A non-"models" `relativeDir` is used deliberately: the plugin has no
 * model-specific knowledge; the caller owns the directory and keep set.
 *
 * Singleton-state note (see DownloadEnginePauseResumeTest): `DownloadEngine` is
 * a shared process-local singleton across the Robolectric run, so each test
 * clears the swept subtree up front and seeds live downloads under unique ids.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class SweepOrphanedFilesTest {

    private val dir = "widgets"
    private var nextId = 970_001L

    @Before
    fun setUp() {
        DownloadEngine.init(ApplicationProvider.getApplicationContext())
        File(DownloadEngine.getDownloadsRoot(), dir).deleteRecursively()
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
    fun `keeps caller keep-paths and live download files, deletes orphans, prunes empty dirs`() {
        val keepPath = "$dir/keep-entry/v1/blob.bin"
        write(keepPath)

        // Orphans: a leftover from an older on-disk layout, a removed entry, and
        // a stale temp whose base is not a live download.
        write("$dir/keep-entry/blob.bin")
        write("$dir/removed-entry/v1/blob.bin")
        write("$keepPath.pidroid-download-tmp")

        // A live (in-progress) download whose final path is NOT in the caller
        // keep-set: it and its temp must survive via requestStore.
        val livePath = "$dir/live-entry/v1/blob.bin"
        seedLive(livePath)
        write(livePath)
        write("$livePath.pidroid-download-tmp")

        val deleted = DownloadEngine.sweepOrphanedFiles(dir, setOf(keepPath))

        assertTrue("caller keep-path kept", exists(keepPath))
        assertTrue("live download kept", exists(livePath))
        assertTrue("live download temp kept", exists("$livePath.pidroid-download-tmp"))
        assertFalse("old-layout orphan deleted", exists("$dir/keep-entry/blob.bin"))
        assertFalse("removed-entry orphan deleted", exists("$dir/removed-entry/v1/blob.bin"))
        assertFalse("stale non-live temp reclaimed", exists("$keepPath.pidroid-download-tmp"))
        assertFalse("emptied dir pruned", File(DownloadEngine.getDownloadsRoot(), "$dir/removed-entry").exists())
        assertEquals(3, deleted)
    }

    @Test
    fun `absent directory is a no-op`() {
        assertEquals(0, DownloadEngine.sweepOrphanedFiles(dir, setOf("$dir/x/v1/blob.bin")))
    }

    @Test
    fun `refuses to sweep outside the downloads root`() {
        // A file directly under the downloads root, i.e. OUTSIDE any subtree, must
        // never be touched by a traversal-escaping relativeDir.
        write("sentinel.bin")
        assertEquals(0, DownloadEngine.sweepOrphanedFiles("..", emptySet()))
        assertEquals(0, DownloadEngine.sweepOrphanedFiles("../..", emptySet()))
        assertTrue("a `..` relativeDir must sweep nothing", exists("sentinel.bin"))
        File(DownloadEngine.getDownloadsRoot(), "sentinel.bin").delete()
    }

    @Test
    fun `refuses to sweep the whole downloads root (empty or dot relativeDir)`() {
        // "" and "." both resolve to the downloads root itself. Sweeping the whole
        // root is never supported — it must be refused, not silently reclaim every
        // subtree (e.g. an unrelated sibling of models/).
        write("$dir/keep-entry/v1/blob.bin")
        write("other-feature/blob.bin") // a sibling subtree the sweep must never touch
        assertEquals("empty relativeDir must sweep nothing", 0, DownloadEngine.sweepOrphanedFiles("", emptySet()))
        assertEquals("dot relativeDir must sweep nothing", 0, DownloadEngine.sweepOrphanedFiles(".", emptySet()))
        assertTrue(exists("$dir/keep-entry/v1/blob.bin"))
        assertTrue(exists("other-feature/blob.bin"))
        File(DownloadEngine.getDownloadsRoot(), "other-feature").deleteRecursively()
    }
}
