package app.pidroid

import android.content.Context
import java.io.File

/**
 * The conversation exports Rust stages (plan 2f Task 5: `App::export_markdown` writes
 * `<cacheDir>/export/<name>.md`, emptying the directory first). Save (`copyToTarget`) and Share
 * (`shareFile`) take only such a file, so a path from Dart can name nothing else of the app's
 * data; `file_paths.xml`'s `export` root lets the `FileProvider` name it for a share.
 */
object ExportFiles {
    /** The staging directory under `cacheDir` (Rust's `EXPORT_STAGING_DIR`). */
    const val DIR = "export"

    /** [path] as a staged export of this app ([staged] over `ctx.cacheDir`). */
    fun staged(ctx: Context, path: String): File = staged(ctx.cacheDir, path)

    /**
     * The canonical file of [path], which must be absolute and, once symlinks and `..` are
     * resolved, a regular file directly inside the canonical `cacheDir/export`; anything else
     * throws `IllegalArgumentException("Not an exported file.")`.
     */
    fun staged(cacheDir: File, path: String): File {
        val dir = File(cacheDir, DIR).canonicalFile
        val raw = File(path)
        val file = if (raw.isAbsolute) raw.canonicalFile else null
        require(file != null && file.parentFile == dir && file.isFile) { "Not an exported file." }
        return file
    }
}
