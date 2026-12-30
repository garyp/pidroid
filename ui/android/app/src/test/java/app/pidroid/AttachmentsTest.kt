package app.pidroid

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.File
import java.io.FileDescriptor
import java.io.IOException
import java.io.InputStream
import java.nio.file.Files

/** Attachment staging (plan 1d Task 11: the composer's pickers; share-in is deferred): F2 (which URIs are staged) and P0-3 (generated staging names). */
class AttachmentsTest {
    private val own = setOf("app.pidroid.files", "app.pidroid.debug.files", "app.pidroid.debug.documents")

    @Test
    fun refusesOwnAndFileUris() {
        // F2: PiDroid's own files, by path or through its own providers, never reach the inbox.
        assertFalse(Attachments.acceptable("file", null, own)) // file:///data/user/0/app.pidroid/...
        assertFalse(Attachments.acceptable("content", "app.pidroid.files", own))
        assertFalse(Attachments.acceptable("content", "app.pidroid.debug.files", own))
        assertFalse(Attachments.acceptable("android.resource", "app.pidroid", own))
        // The resolver strips a `<userId>@` prefix and finds the same provider; case does not help.
        assertFalse(Attachments.acceptable("content", "0@app.pidroid.files", own))
        assertFalse(Attachments.acceptable("content", "App.Pidroid.Files", own))
        // Only the exact scheme `content`, with an authority.
        assertFalse(Attachments.acceptable("CONTENT", "com.other.provider", own))
        assertFalse(Attachments.acceptable("content", null, own))
        assertFalse(Attachments.acceptable("content", "", own))
        assertFalse(Attachments.acceptable("content", "0@", own))
        assertFalse(Attachments.acceptable("https", "example.com", own))
        assertFalse(Attachments.acceptable(null, null, own))
        // Other apps' providers are accepted.
        assertTrue(Attachments.acceptable("content", "com.other.provider", own))
        assertTrue(Attachments.acceptable("content", "media", own))
        assertTrue(Attachments.acceptable("content", "10@media", own))
    }

    private fun tempDir(): File = Files.createTempDirectory("staging").toFile()

    @Test
    fun stagingNameIsGenerated() {
        // P0-3: the provider's display name never names the staging file; it travels as `name`.
        val dir = tempDir()
        val staged = Attachments.stageStream(
            ByteArrayInputStream("hello".toByteArray()), "../../x", "text/plain", dir, null, Volume(100L shl 20),
        )
        val file = File(staged.path)
        assertEquals(dir.canonicalFile, file.canonicalFile.parentFile)
        assertTrue(file.name, file.name.startsWith("att"))
        assertEquals("../../x", staged.name)
        assertEquals("text/plain", staged.mime)
        assertEquals("hello", file.readText())
        assertEquals(listOf(file.name), dir.list()!!.toList())
        // No name or type: empty name (Rust names it "file"), octet-stream.
        val bare = Attachments.stageStream(ByteArrayInputStream(ByteArray(0)), null, null, dir, null, Volume(100L shl 20))
        assertEquals("", bare.name)
        assertEquals("application/octet-stream", bare.mime)
    }

    /** [size] zero bytes, generated (never held in memory). */
    private fun zeros(size: Long): InputStream = object : InputStream() {
        var left = size
        override fun read(): Int = if (left-- > 0) 0 else -1
        override fun read(b: ByteArray, off: Int, len: Int): Int {
            if (left <= 0) return -1
            val n = minOf(len.toLong(), left).toInt()
            left -= n
            return n
        }
    }

    /** A volume with [free] bytes, of which everything in the staging directory is taken. */
    private class Volume(private val free: Long, private val allocatable: Long? = free) : Attachments.Space {
        val allocations = mutableListOf<Long>()
        override fun allocatable(dir: File): Long? = allocatable
        override fun allocate(fd: FileDescriptor, bytes: Long) {
            allocations += bytes
        }
        override fun usable(dir: File): Long = free - dir.listFiles()!!.sumOf { it.length() }
    }

    private fun refusedForSpace(dir: File, stage: () -> Unit) {
        try {
            stage()
            fail("staged a file there is no room for")
        } catch (e: Attachments.StageException) {
            assertEquals("Not enough free storage.", e.message)
        }
        assertEquals(0, dir.list()!!.size)
    }

    private val mib = 1L shl 20

    @Test
    fun knownSizeOverAllocatableRefusedBeforeReading() {
        val dir = tempDir()
        val unread = object : InputStream() {
            override fun read(): Int = throw AssertionError("read")
        }
        // The reserve must stay free beside the file.
        refusedForSpace(dir) {
            Attachments.stageStream(unread, "big", null, dir, 93 * mib, Volume(100 * mib))
        }
    }

    @Test
    fun knownSizeIsAllocatedWithTheReserveAndCutToWhatWasWritten() {
        val dir = tempDir()
        val volume = Volume(100 * mib)
        // The provider says more than it gives.
        val staged = Attachments.stageStream(zeros(3 * mib), "f", null, dir, 5 * mib, volume)
        assertEquals(listOf(5 * mib + Attachments.RESERVE_BYTES), volume.allocations)
        assertEquals(3 * mib, File(staged.path).length())
    }

    @Test
    fun spaceFallingUnderTheReserveMidCopyRefused() {
        val dir = tempDir()
        // No size, and a size that is too small.
        for (size in listOf(null, mib)) {
            refusedForSpace(dir) {
                Attachments.stageStream(zeros(100 * mib), "big", null, dir, size, Volume(20 * mib))
            }
        }
    }

    @Test
    fun aSmallFileOfNoSizeIsRefusedWhenTheReserveIsAlreadyGone() {
        val dir = tempDir()
        val unread = object : InputStream() {
            override fun read(): Int = throw AssertionError("read")
            override fun read(b: ByteArray, off: Int, len: Int): Int = read()
        }
        refusedForSpace(dir) { Attachments.stageStream(unread, "f", null, dir, null, Volume(4 * mib)) }
    }

    @Test
    fun emptyingStagingRemovesEveryFile() {
        val dir = tempDir()
        File.createTempFile("att", null, dir).writeText("left over")
        File.createTempFile("att", null, dir)
        Attachments.emptyStaging(dir)
        assertEquals(0, dir.list()!!.size)
        // A directory not made yet is nothing to empty.
        Attachments.emptyStaging(File(dir, "missing"))
    }

    @Test
    fun aFullDiskIsReportedAsSuch() {
        val dir = tempDir()
        val full = object : InputStream() {
            override fun read(): Int = throw IOException("write failed: ENOSPC (No space left on device)")
            override fun read(b: ByteArray, off: Int, len: Int): Int = read()
        }
        refusedForSpace(dir) { Attachments.stageStream(full, "f", null, dir, null, Volume(100 * mib)) }
    }

    @Test
    fun aStreamOver64MibStages() {
        val dir = tempDir()
        val size = 64 * mib + 1
        val staged = Attachments.stageStream(zeros(size), "big.bin", null, dir, null, Volume(200 * mib))
        assertEquals(size, File(staged.path).length())
    }

    @Test
    fun everyPickedFileIsAnsweredStagedOrNot() {
        val out = Attachments.stageEach(
            (0 until 20).toList(),
            name = { "f$it" },
            stage = {
                when {
                    it == 3 -> throw Attachments.StageException("Not enough free storage.")
                    it == 5 -> throw SecurityException("no")
                    else -> Attachments.Staged("f$it", "/staging/att$it", "text/plain")
                }
            },
        )
        assertEquals((0 until 20).map { "f$it" }, out.map { it.name })
        assertEquals(Attachments.Staged("f3", "", "", "Not enough free storage."), out[3])
        assertEquals(Attachments.Staged("f5", "", "", "The file could not be read."), out[5])
        assertEquals(18, out.count { it.error == null })
    }
}
