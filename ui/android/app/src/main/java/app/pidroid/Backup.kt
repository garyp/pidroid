package app.pidroid

import android.content.Context
import android.net.Uri
import app.pidroid.core.Native
import org.json.JSONObject
import java.io.File
import java.io.IOException

/** Export and restore staging for the host channel (spec §7.4). Blocking: call off the main thread. */
object Backup {
    /**
     * Exports to `cacheDir/export.age` (Rust writes paths), then copies it to [uri]. The archive
     * is encrypted; the cache copy is deleted either way. Returns `Native.exportTo`'s JSON
     * (`{"databases","files","bytes"}` or `{"error","message",…}`).
     */
    fun export(ctx: Context, uri: Uri, passphrase: String): JSONObject {
        val tmp = File(ctx.cacheDir, "export.age")
        try {
            val out = JSONObject(Native.exportTo(tmp.path, passphrase))
            if (!out.has("error")) {
                val o = ctx.contentResolver.openOutputStream(uri, "wt")
                    ?: throw IOException("Could not open the file to save the backup to.")
                o.use { tmp.inputStream().use { i -> i.copyTo(it) } }
            }
            return out
        } finally {
            tmp.delete()
        }
    }

    /** Copies the picked backup to `cacheDir/restore.age` for `Restore.begin`; no partial copy is left behind. */
    fun stageRestore(ctx: Context, uri: Uri): File {
        val copy = File(ctx.cacheDir, "restore.age")
        try {
            val i = ctx.contentResolver.openInputStream(uri)
                ?: throw IOException("Could not open the backup file.")
            i.use { copy.outputStream().use { o -> it.copyTo(o) } }
        } catch (e: Throwable) {
            copy.delete()
            throw e
        }
        return copy
    }
}
