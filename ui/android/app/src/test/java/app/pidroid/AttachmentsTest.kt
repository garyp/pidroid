package app.pidroid

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.File
import java.io.InputStream
import java.nio.file.Files

/** Share-in staging (plan 1d Task 11): F2 (which URIs are staged) and P0-3 (generated staging names). */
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
        val staged = Attachments.stageStream(ByteArrayInputStream("hello".toByteArray()), "../../x", "text/plain", dir)
        val file = File(staged.path)
        assertEquals(dir.canonicalFile, file.canonicalFile.parentFile)
        assertTrue(file.name, file.name.startsWith("att"))
        assertEquals("../../x", staged.name)
        assertEquals("text/plain", staged.mime)
        assertEquals("hello", file.readText())
        assertEquals(listOf(file.name), dir.list()!!.toList())
        // No name or type: empty name (Rust names it "file"), octet-stream.
        val bare = Attachments.stageStream(ByteArrayInputStream(ByteArray(0)), null, null, dir)
        assertEquals("", bare.name)
        assertEquals("application/octet-stream", bare.mime)
    }

    @Test
    fun oversizeStreamRefusedAndNothingLeft() {
        val dir = tempDir()
        // MAX_BYTES + 1 bytes, generated (never held in memory).
        val big = object : InputStream() {
            var left = Attachments.MAX_BYTES + 1
            override fun read(): Int = if (left-- > 0) 0 else -1
            override fun read(b: ByteArray, off: Int, len: Int): Int {
                if (left <= 0) return -1
                val n = minOf(len.toLong(), left).toInt()
                left -= n
                return n
            }
        }
        try {
            Attachments.stageStream(big, "big.bin", null, dir)
            fail("staged a file over the cap")
        } catch (e: Attachments.StageException) {
            // expected
        }
        assertEquals(0, dir.list()!!.size)
    }

    @Test
    fun heifAndAvifSniffed() {
        fun box(brand: String) = byteArrayOf(0, 0, 0, 0x18) + "ftyp$brand".toByteArray(Charsets.US_ASCII)
        assertTrue(Attachments.isHeifOrAvif(box("heic")))
        assertTrue(Attachments.isHeifOrAvif(box("mif1")))
        assertTrue(Attachments.isHeifOrAvif(box("avif")))
        assertFalse(Attachments.isHeifOrAvif(box("isom"))) // an MP4 video
        assertFalse(Attachments.isHeifOrAvif(byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte())))
    }
}
