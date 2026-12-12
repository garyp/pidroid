package app.pidroid

import android.content.ContentResolver
import android.content.Context
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.OpenableColumns
import android.util.Log
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream

/**
 * The composer's pickers (plan 1d Task 11): picked files are copied into
 * `cacheDir/attachments-staging/`, the one directory Rust's `import_attachment` takes files from
 * (F3), before Dart imports them into `/inbox`. (Share-in from other apps is deferred to after v1
 * by the owner.)
 *
 * - **F2:** only `content://` URIs of other apps' providers are staged. `file:`,
 *   `android.resource:` and the rest, and every URI of PiDroid's own providers (its
 *   FileProvider over the VFS, say), are refused, so a hostile provider cannot copy PiDroid's own
 *   files (`policy.db`, `harness.db`, sealed keys) into the inbox ("FileProvider risks",
 *   developer.android.com: "Check and validate the external URIs").
 * - **P0-3:** the staging file is named `File.createTempFile("att", null, dir)`, never from the
 *   provider's `DISPLAY_NAME` ("Untrustworthy ContentProvider-provided filename"); the display
 *   name travels only as `name`, which Rust's `safe_name` cleans.
 * - At most [MAX_BYTES] + 1 bytes are copied; a larger file is refused (no full copy first).
 * - Every file is copied byte for byte and never decoded here (Task 11b): images, HEIF/AVIF
 *   included, are decoded only when the user sends them, in the isolated converter process
 *   (`app.pidroid.convert.ConvertService`, through Rust's `image_prepare`).
 */
object Attachments {
    /** Largest staged file (Global Constraints "Attachment import"). */
    const val MAX_BYTES: Long = 64L shl 20

    /** Most files one pick stages (the attachment cap per message). */
    const val MAX_FILES = 8

    /** The staging directory's name in the cache directory (Rust's `STAGING_DIR`). */
    const val STAGING_DIR = "attachments-staging"

    /** Longest display name or type passed on (Rust cuts names to 120 bytes). */
    private const val MAX_NAME_CHARS = 1024
    private const val MAX_MIME_CHARS = 255

    /** Staged files older than this are deleted on the next stage (never imported). */
    private const val STALE_MS = 24L * 3600 * 1000

    private const val TAG = "Pidroid"

    /** A staged file: [name] the provider's display name, [path] the staging file, [mime] its type. */
    data class Staged(val name: String, val path: String, val mime: String) {
        fun json(): JSONObject = JSONObject().put("name", name).put("path", path).put("mime", mime)
    }

    /** A file that cannot be staged; [message] is for the user. */
    class StageException(message: String) : IOException(message)

    /** The staging directory, created if needed. */
    fun stagingDir(ctx: Context): File = File(ctx.cacheDir, STAGING_DIR).apply { mkdirs() }

    /**
     * F2 for [uri]: [acceptable] on its scheme and its decoded authority, the one
     * `ContentResolver` looks the provider up by (so `content://app%2Epidroid.files/…` is ours too).
     */
    fun acceptable(uri: Uri, ownAuthorities: Set<String>): Boolean =
        acceptable(uri.scheme, uri.authority, ownAuthorities)

    /**
     * F2: only scheme `content` (exactly, as `ContentResolver` requires) with an authority that,
     * without the `<userId>@` prefix the resolver strips (`ContentProvider.getAuthorityWithoutUserId`),
     * is none of [ownAuthorities] (compared case-insensitively). Pure, unit-tested.
     */
    fun acceptable(scheme: String?, authority: String?, ownAuthorities: Set<String>): Boolean {
        if (scheme != "content" || authority.isNullOrEmpty()) return false
        val bare = authority.substringAfterLast('@')
        if (bare.isEmpty()) return false
        val own = ownAuthorities.map { it.lowercase() }.toSet()
        return bare.lowercase() !in own && authority.lowercase() !in own
    }

    /** Every authority of PiDroid's own providers (FileProvider, the debug build's test provider). */
    fun ownAuthorities(ctx: Context): Set<String> {
        val info = ctx.packageManager.getPackageInfo(
            ctx.packageName,
            PackageManager.PackageInfoFlags.of(PackageManager.GET_PROVIDERS.toLong()),
        )
        return info.providers.orEmpty().flatMap { it.authority.orEmpty().split(';') }
            .filter { it.isNotEmpty() }.toSet() + "${ctx.packageName}.files"
    }

    /**
     * Copies [input] into a new `att…` file in [dir] (never named from [displayName]), at most
     * [MAX_BYTES]; a larger stream is refused after [MAX_BYTES] + 1 bytes and nothing stays.
     * Pure JVM, unit-tested.
     */
    fun stageStream(input: InputStream, displayName: String?, mime: String?, dir: File): Staged {
        val out = File.createTempFile("att", null, dir)
        try {
            var total = 0L
            FileOutputStream(out).use { o ->
                val buf = ByteArray(64 * 1024)
                while (true) {
                    val n = input.read(buf)
                    if (n < 0) break
                    total += n
                    if (total > MAX_BYTES) throw StageException("The file is larger than 64 MB.")
                    o.write(buf, 0, n)
                }
                o.fd.sync()
            }
        } catch (e: Exception) {
            out.delete()
            throw e
        }
        return Staged(
            name = displayName.orEmpty().take(MAX_NAME_CHARS),
            path = out.path,
            mime = (mime ?: "application/octet-stream").take(MAX_MIME_CHARS),
        )
    }

    /**
     * Stages [uri] (F2 checked here, against [ownAuthorities] of [ctx]): `{name, path, mime}`.
     * Throws [StageException] (refused URI, too large, unreadable) with a message for the user.
     * Blocking.
     */
    fun stage(ctx: Context, uri: Uri): JSONObject = stageFile(ctx, uri, ownAuthorities(ctx)).json()

    private fun stageFile(ctx: Context, uri: Uri, own: Set<String>): Staged {
        if (!acceptable(uri, own)) throw StageException("This file cannot be attached.")
        val dir = stagingDir(ctx)
        sweep(dir)
        val resolver = ctx.contentResolver
        val name = displayName(resolver, uri)
        val type = try { resolver.getType(uri) } catch (e: Exception) { null }
        val input = try {
            resolver.openInputStream(uri)
        } catch (e: Exception) {
            Log.w(TAG, "attachments: opening a picked file: ${e.javaClass.simpleName}")
            null
        } ?: throw StageException("The file could not be read.")
        return input.use { stageStream(it, name, type, dir) }
    }

    /** The provider's display name, or null; untrusted (P0-3), passed on only as `name`. */
    private fun displayName(resolver: ContentResolver, uri: Uri): String? = try {
        resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst() && !c.isNull(0)) c.getString(0) else null
        }
    } catch (e: Exception) {
        null
    }

    /** Deletes staged files older than [STALE_MS]: picked, never imported. */
    private fun sweep(dir: File) {
        val cutoff = System.currentTimeMillis() - STALE_MS
        dir.listFiles()?.forEach { if (it.isFile && it.lastModified() < cutoff) it.delete() }
    }

    /**
     * Stages up to [MAX_FILES] of [uris] (each F2-checked); a file that cannot be staged is
     * skipped and logged. Throws [StageException] when nothing could be staged though something
     * was picked. Blocking.
     */
    fun stageAll(ctx: Context, uris: List<Uri>): List<Staged> {
        val own = ownAuthorities(ctx)
        val out = mutableListOf<Staged>()
        var failure: StageException? = null
        for (uri in uris.take(MAX_FILES)) {
            try {
                out += stageFile(ctx, uri, own)
            } catch (e: StageException) {
                Log.w(TAG, "attachments: not staged: ${e.message}")
                failure = failure ?: e
            } catch (e: Exception) {
                Log.w(TAG, "attachments: not staged: ${e.javaClass.simpleName}")
                failure = failure ?: StageException("The file could not be read.")
            }
        }
        if (out.isEmpty() && failure != null) throw failure
        return out
    }
}
