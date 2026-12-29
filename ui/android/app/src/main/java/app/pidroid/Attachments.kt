package app.pidroid

import android.content.ContentResolver
import android.content.Context
import android.content.pm.PackageManager
import android.net.Uri
import android.os.storage.StorageManager
import android.provider.OpenableColumns
import android.util.Log
import org.json.JSONObject
import java.io.File
import java.io.FileDescriptor
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream

/**
 * The composer's pickers (plan 1d Task 11): picked files are copied into
 * `noBackupFilesDir/attachments-staging/`, the one directory Rust's `import_attachment` takes
 * files from (F3), before Dart imports them into `/inbox`. (Share-in from other apps is deferred to after v1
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
 * - The staging directory is not in `cacheDir`, whose files Android may delete when storage runs
 *   low, also to satisfy this app's own `allocateBytes` for a later file of the same pick
 *   (developer.android.com "Access app-specific files", "Create cache files";
 *   `StorageManager.allocateBytes`). Import and `import_skill` delete what they take, and
 *   [emptyStaging] clears the rest at process start.
 * - A file is bounded by free storage alone: it is copied in pieces, and the copy stops while
 *   [RESERVE_BYTES] are still free.
 * - Every file is copied byte for byte and never decoded here (Task 11b): images, HEIF/AVIF
 *   included, are decoded only when the user sends them, in the isolated converter process
 *   (`app.pidroid.convert.ConvertService`, through Rust's `image_prepare`).
 */
object Attachments {
    /**
     * Storage staging leaves free, for the databases: a start that needs new SQLite files fails
     * with a few hundred KB free (the value of Rust's `disk_space::LOW_BYTES`).
     */
    const val RESERVE_BYTES: Long = 8L shl 20

    /** How often, in bytes written, the free space is looked at during a copy. */
    private const val SPACE_CHECK_BYTES: Long = 1L shl 20

    private const val NO_SPACE = "Not enough free storage."
    private const val UNREADABLE = "The file could not be read."

    /** The staging directory's name in the cache directory (Rust's `STAGING_DIR`). */
    const val STAGING_DIR = "attachments-staging"

    /** Longest display name or type passed on (Rust cuts names to 120 bytes). */
    private const val MAX_NAME_CHARS = 1024
    private const val MAX_MIME_CHARS = 255

    private const val TAG = "Pidroid"

    /**
     * A picked file: [name] the provider's display name, [path] the staging file, [mime] its type.
     * A file that could not be staged has [error], why in words for the user, and no path or type.
     */
    data class Staged(val name: String, val path: String, val mime: String, val error: String? = null) {
        fun json(): JSONObject = JSONObject().put("name", name).put("path", path).put("mime", mime)
    }

    /** The free-space calls staging makes, for the volume holding a directory. */
    interface Space {
        /** Bytes Android can give an app there, other apps' caches it would clear included; null when unknown. */
        fun allocatable(dir: File): Long?

        /** Reserves [bytes] for the open file [fd], clearing caches as needed. */
        fun allocate(fd: FileDescriptor, bytes: Long)

        /** Bytes free there now. */
        fun usable(dir: File): Long
    }

    /**
     * [Space] as developer.android.com "Access app-specific files", "Query free space", has it:
     * `getAllocatableBytes`, then `allocateBytes`.
     */
    private class DeviceSpace(ctx: Context) : Space {
        private val storage = ctx.getSystemService(StorageManager::class.java)

        override fun allocatable(dir: File): Long? = try {
            storage.getAllocatableBytes(storage.getUuidForPath(dir))
        } catch (e: IOException) {
            Log.w(TAG, "attachments: free space: ${e.javaClass.simpleName}")
            null
        }

        override fun allocate(fd: FileDescriptor, bytes: Long) = storage.allocateBytes(fd, bytes)

        override fun usable(dir: File): Long = dir.usableSpace
    }

    /** A file that cannot be staged; [message] is for the user. */
    class StageException(message: String) : IOException(message)

    /** The staging directory, created if needed. */
    fun stagingDir(ctx: Context): File = File(ctx.noBackupFilesDir, STAGING_DIR).apply { mkdirs() }

    /** Deletes every staged file in [dir]: for process start, before anything is picked. */
    fun emptyStaging(dir: File) {
        dir.listFiles()?.forEach { it.delete() }
    }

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
     * Copies [input] into a new `att…` file in [dir] (never named from [displayName]). [size] is
     * what the provider says the file holds, if it does: it is checked and allocated first. Either
     * way no copy starts, and none goes on, with less than [RESERVE_BYTES] free, and a refused
     * copy leaves nothing.
     * Pure JVM, unit-tested.
     */
    fun stageStream(
        input: InputStream,
        displayName: String?,
        mime: String?,
        dir: File,
        size: Long?,
        space: Space,
    ): Staged {
        var out: File? = null
        try {
            val file = File.createTempFile("att", null, dir).also { out = it }
            FileOutputStream(file).use { o ->
                if (size != null && size > 0) allocate(o, dir, size, space)
                checkReserve(dir, space)
                var total = 0L
                var nextCheck = SPACE_CHECK_BYTES
                val buf = ByteArray(64 * 1024)
                while (true) {
                    val n = input.read(buf)
                    if (n < 0) break
                    o.write(buf, 0, n)
                    total += n
                    if (total >= nextCheck) {
                        nextCheck = total + SPACE_CHECK_BYTES
                        checkReserve(dir, space)
                    }
                }
                // The provider may have said more than it gave.
                o.channel.truncate(total)
                o.fd.sync()
            }
        } catch (e: Exception) {
            out?.delete()
            if (e is IOException && e !is StageException && isNoSpace(e)) throw StageException(NO_SPACE)
            throw e
        }
        return Staged(
            name = displayName.orEmpty().take(MAX_NAME_CHARS),
            path = out!!.path,
            mime = (mime ?: "application/octet-stream").take(MAX_MIME_CHARS),
        )
    }

    private fun checkReserve(dir: File, space: Space) {
        if (space.usable(dir) < RESERVE_BYTES) throw StageException(NO_SPACE)
    }

    /** Refuses a file of [size] bytes that would not leave [RESERVE_BYTES] free, else reserves its space. */
    private fun allocate(o: FileOutputStream, dir: File, size: Long, space: Space) {
        val free = space.allocatable(dir) ?: return
        if (size > free - RESERVE_BYTES) throw StageException(NO_SPACE)
        try {
            // With the reserve, so that the caches Android clears leave it free too; cutting the
            // file to its size gives it back.
            space.allocate(o.fd, size + RESERVE_BYTES)
            o.channel.truncate(size)
        } catch (e: IOException) {
            if (isNoSpace(e)) throw e
            // A file system that cannot reserve: the checks during the copy remain.
        }
    }

    private fun isNoSpace(e: IOException): Boolean =
        e.message.orEmpty().let { "ENOSPC" in it || "No space left on device" in it }

    /**
     * Stages [uri] (F2 checked here, against [ownAuthorities] of [ctx]): `{name, path, mime}`.
     * Throws [StageException] (refused URI, no room, unreadable) with a message for the user.
     * Blocking.
     */
    fun stage(ctx: Context, uri: Uri): JSONObject = stageFile(ctx, uri, ownAuthorities(ctx)).json()

    private fun stageFile(ctx: Context, uri: Uri, own: Set<String>): Staged {
        if (!acceptable(uri, own)) throw StageException("This file cannot be attached.")
        val dir = stagingDir(ctx)
        val resolver = ctx.contentResolver
        val name = displayName(resolver, uri)
        val type = try { resolver.getType(uri) } catch (e: Exception) { null }
        val size = size(resolver, uri)
        val input = try {
            resolver.openInputStream(uri)
        } catch (e: Exception) {
            Log.w(TAG, "attachments: opening a picked file: ${e.javaClass.simpleName}")
            null
        } ?: throw StageException(UNREADABLE)
        return input.use { stageStream(it, name, type, dir, size, DeviceSpace(ctx)) }
    }

    /** The provider's display name, or null; untrusted (P0-3), passed on only as `name`. */
    private fun displayName(resolver: ContentResolver, uri: Uri): String? = try {
        resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst() && !c.isNull(0)) c.getString(0) else null
        }
    } catch (e: Exception) {
        null
    }

    /** The size the provider reports, or null when it reports none; untrusted. */
    private fun size(resolver: ContentResolver, uri: Uri): Long? = try {
        resolver.query(uri, arrayOf(OpenableColumns.SIZE), null, null, null)?.use { c ->
            if (c.moveToFirst() && !c.isNull(0)) c.getLong(0) else null
        }
    } catch (e: Exception) {
        null
    }

    /**
     * Stages each of [uris] (F2-checked): one answer per URI, in order, a file that cannot be
     * staged with its [Staged.error]. Blocking.
     */
    fun stageAll(ctx: Context, uris: List<Uri>): List<Staged> {
        val own = ownAuthorities(ctx)
        return stageEach(
            uris,
            // A refused URI's provider is not asked anything.
            name = { if (acceptable(it, own)) displayName(ctx.contentResolver, it) else null },
            stage = { stageFile(ctx, it, own) },
        )
    }

    /** [stage] on each of [items], a failure answered as a [Staged] with the item's [name]. Pure, unit-tested. */
    fun <T> stageEach(items: List<T>, name: (T) -> String?, stage: (T) -> Staged): List<Staged> = items.map { item ->
        try {
            stage(item)
        } catch (e: Exception) {
            val why = if (e is StageException) e.message.orEmpty() else UNREADABLE
            Staged(name(item).orEmpty().take(MAX_NAME_CHARS), "", "", why)
        }
    }
}
