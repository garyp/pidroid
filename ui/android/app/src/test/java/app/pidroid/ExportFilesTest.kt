package app.pidroid

import org.junit.Assert.assertEquals
import org.junit.Assert.fail
import org.junit.Test
import java.io.File
import java.nio.file.Files

/** The staged Markdown export (plan 2f Task 5): Save and Share take only a file directly inside `cacheDir/export`. */
class ExportFilesTest {
    private fun refused(cache: File, path: String) {
        try {
            ExportFiles.staged(cache, path)
            fail("accepted $path")
        } catch (e: IllegalArgumentException) {
            assertEquals("Not an exported file.", e.message)
        }
    }

    @Test
    fun staged_accepts_only_direct_children() {
        val root = Files.createTempDirectory("export-test").toFile()
        val cache = File(root, "cache").apply { mkdirs() }
        val dir = File(cache, ExportFiles.DIR).apply { mkdirs() }
        val file = File(dir, "Trip 2026-12-05.md").apply { writeText("# Trip\n") }
        assertEquals(file.canonicalFile, ExportFiles.staged(cache, file.path))

        // Outside the directory by `..`, in a subdirectory, or elsewhere in or out of the cache.
        File(cache, "x").writeText("secret")
        refused(cache, "${dir.path}/../x")
        val sub = File(dir, "sub").apply { mkdirs() }
        File(sub, "x").writeText("x")
        refused(cache, File(sub, "x").path)
        val outside = File(root, "outside.md").apply { writeText("x") }
        refused(cache, outside.path)
        // A symlink in the directory to a file outside it.
        val link = File(dir, "link.md")
        Files.createSymbolicLink(link.toPath(), outside.toPath())
        refused(cache, link.path)
        // A directory, a missing file, the directory itself, an empty or relative path.
        refused(cache, sub.path)
        refused(cache, File(dir, "missing.md").path)
        refused(cache, dir.path)
        refused(cache, "")
        refused(cache, "export/Trip 2026-12-05.md")
    }
}
