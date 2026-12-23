package app.pidroid

import android.content.Context
import android.net.Uri
import android.provider.DocumentsContract
import android.util.Log
import app.pidroid.core.Native
import org.json.JSONObject
import java.io.File
import java.io.IOException

/** A backup step failed; [message] is for the user. */
class BackupException(override val message: String, cause: Throwable? = null) : Exception(message, cause)

/** Export and restore staging for the host channel (spec §7.4). Blocking: call off the main thread. */
object Backup {
    private const val TAG = "Pidroid"

    /**
     * Exports to `cacheDir/export.age` (Rust writes paths), then copies it to [uri]. The archive
     * is encrypted; the cache copy is deleted either way. Unless the export succeeded, the target
     * (the save picker's empty file, or a half-written one) is deleted too: on a core error, a bad
     * reply or any exception. Returns `Native.exportTo`'s JSON (`{"databases","files","bytes"}` or
     * `{"error","message",…}`); throws [BackupException] when the copy fails, and rethrows
     * anything else.
     */
    fun export(ctx: Context, uri: Uri, passphrase: String, includeKeys: Boolean): JSONObject {
        val tmp = File(ctx.cacheDir, "export.age")
        try {
            val out = JSONObject(Native.exportTo(tmp.path, passphrase, includeKeys))
            if (out.has("error")) {
                discard(ctx, uri)
                return out
            }
            val o = ctx.contentResolver.openOutputStream(uri, "wt") ?: throw IOException("no output stream")
            o.use { tmp.inputStream().use { i -> i.copyTo(it) } }
            return out
        } catch (e: Throwable) {
            Log.w(TAG, "backup: exporting to $uri: $e")
            discard(ctx, uri)
            if (e is IOException || e is SecurityException) {
                throw BackupException("Could not write the backup file. Pick another place and try again.", e)
            }
            throw e
        } finally {
            tmp.delete()
        }
    }

    /**
     * Copies the picked backup to `cacheDir/restore.age` for `Restore.begin`; no partial copy is
     * left behind. Throws [BackupException] when the file cannot be read.
     */
    fun stageRestore(ctx: Context, uri: Uri): File {
        val copy = File(ctx.cacheDir, "restore.age")
        try {
            val i = ctx.contentResolver.openInputStream(uri) ?: throw IOException("no input stream")
            i.use { copy.outputStream().use { o -> it.copyTo(o) } }
        } catch (e: Throwable) {
            copy.delete()
            if (e is IOException || e is SecurityException) {
                Log.w(TAG, "backup: reading $uri: $e")
                throw BackupException("Could not read the backup file. Pick it again, or copy it to this device first.", e)
            }
            throw e
        }
        return copy
    }

    /** Deletes the document at [uri] (a save target left empty or half written); failure is only logged. */
    fun discard(ctx: Context, uri: Uri) {
        try {
            DocumentsContract.deleteDocument(ctx.contentResolver, uri)
        } catch (e: Exception) {
            Log.w(TAG, "backup: deleting $uri: $e")
        }
    }
}
