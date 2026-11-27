package app.pidroid

import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.net.Uri
import android.provider.OpenableColumns
import android.util.Log
import androidx.core.app.ShareCompat
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream

/**
 * Share-in and the composer's pickers (plan 1d Task 11): files from other apps are copied into
 * `cacheDir/attachments-staging/`, the one directory Rust's `import_attachment` takes files from
 * (F3), before Dart imports them into `/inbox`.
 *
 * - **F2:** only `content://` URIs of other apps' providers are staged. `file:`,
 *   `android.resource:` and the rest, and every URI of PiDroid's own providers (its
 *   FileProvider over the VFS, say), are refused, so a hostile share cannot copy PiDroid's own
 *   files (`policy.db`, `harness.db`, sealed keys) into the inbox ("FileProvider risks",
 *   developer.android.com: "Check and validate the external URIs").
 * - **P0-3:** the staging file is named `File.createTempFile("att", null, dir)`, never from the
 *   provider's `DISPLAY_NAME` ("Untrustworthy ContentProvider-provided filename"); the display
 *   name travels only as `name`, which Rust's `safe_name` cleans.
 * - At most [MAX_BYTES] + 1 bytes are copied; a larger file is refused (no full copy first).
 * - HEIF/HEIC/AVIF, which the Rust `image` crate cannot decode, are converted to JPEG with the
 *   platform `ImageDecoder` (software allocator, bounded by the header's pixel count, scaled
 *   down at decode); every other type is copied byte for byte. Rust fits images to the model
 *   afterwards (`image_prepare`), so nothing else is resized here.
 *
 * Share intents are read with Jetpack's `ShareCompat.IntentReader` ("Receive simple data",
 * developer.android.com).
 */
object Attachments {
    /** Largest staged file (Global Constraints "Attachment import"). */
    const val MAX_BYTES: Long = 64L shl 20

    /** Most files one share or one pick stages (the attachment cap per message). */
    const val MAX_FILES = 8

    /** The staging directory's name in the cache directory (Rust's `STAGING_DIR`). */
    const val STAGING_DIR = "attachments-staging"

    /** Longest display name or type passed on (Rust cuts names to 120 bytes). */
    private const val MAX_NAME_CHARS = 1024
    private const val MAX_MIME_CHARS = 255

    /** Longest shared text passed on, in characters. */
    const val MAX_SHARED_TEXT = 100_000

    /** Most pixels a HEIF/AVIF header may declare (Rust's `MAX_PIXELS`). */
    private const val MAX_HEIF_PIXELS = 50_000_000L

    /** HEIF/AVIF are decoded at most this long on their longest side (the model takes 2000). */
    private const val HEIF_MAX_SIDE = 4096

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

    /** Whether [head] (a file's first 12 bytes or more) is an ISO-BMFF HEIF or AVIF image. Pure. */
    fun isHeifOrAvif(head: ByteArray): Boolean {
        if (head.size < 12) return false
        if (String(head, 4, 4, Charsets.US_ASCII) != "ftyp") return false
        return String(head, 8, 4, Charsets.US_ASCII) in HEIF_BRANDS
    }

    private val HEIF_BRANDS = setOf("heic", "heix", "heim", "heis", "hevc", "hevx", "mif1", "msf1", "avif", "avis")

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
            Log.w(TAG, "attachments: opening a shared file: ${e.javaClass.simpleName}")
            null
        } ?: throw StageException("The file could not be read.")
        val staged = input.use { stageStream(it, name, type, dir) }
        val file = File(staged.path)
        val head = ByteArray(12)
        val n = file.inputStream().use { it.read(head) }
        if (n < 12 || !isHeifOrAvif(head)) return staged
        // The Rust decoders take no HEIF or AVIF: the platform converts it, then the original goes.
        return try {
            val jpeg = toJpeg(file, dir)
            staged.copy(path = jpeg.path, mime = "image/jpeg")
        } finally {
            file.delete()
        }
    }

    /**
     * [src] (HEIF/AVIF) as a new staged JPEG: decoded with the software allocator (a hardware
     * bitmap would have to be copied before `compress`), refused when its header declares more
     * than [MAX_HEIF_PIXELS], sampled down to at most [HEIF_MAX_SIDE] on its longest side.
     */
    private fun toJpeg(src: File, dir: File): File {
        val bitmap = try {
            ImageDecoder.decodeBitmap(ImageDecoder.createSource(src)) { decoder, info, _ ->
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                val w = info.size.width
                val h = info.size.height
                if (w <= 0 || h <= 0 || w.toLong() * h > MAX_HEIF_PIXELS) {
                    throw StageException("The image is too large.")
                }
                val longest = maxOf(w, h)
                if (longest > HEIF_MAX_SIDE) decoder.setTargetSampleSize((longest + HEIF_MAX_SIDE - 1) / HEIF_MAX_SIDE)
            }
        } catch (e: StageException) {
            throw e
        } catch (e: Exception) {
            throw StageException("The image could not be converted.")
        }
        val (w, h) = bitmap.width to bitmap.height
        val out = File.createTempFile("att", null, dir)
        try {
            FileOutputStream(out).use { o ->
                if (!bitmap.compress(Bitmap.CompressFormat.JPEG, 90, o)) throw StageException("The image could not be converted.")
                o.fd.sync()
            }
        } catch (e: Exception) {
            out.delete()
            throw if (e is StageException) e else StageException("The image could not be converted.")
        } finally {
            bitmap.recycle()
        }
        Log.i(TAG, "attachments: converted a HEIF/AVIF image to a ${w}x$h JPEG of ${out.length()} bytes")
        return out
    }

    /** The provider's display name, or null; untrusted (P0-3), passed on only as `name`. */
    private fun displayName(resolver: ContentResolver, uri: Uri): String? = try {
        resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst() && !c.isNull(0)) c.getString(0) else null
        }
    } catch (e: Exception) {
        null
    }

    /** Deletes staged files older than [STALE_MS]: picked or shared, never imported. */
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

    /**
     * A `SEND`/`SEND_MULTIPLE` [intent]'s share route payload, `{"text"?, "files": [{name, path,
     * mime}]}` (each stream staged through [stageAll], so F2 applies; text cut to
     * [MAX_SHARED_TEXT]); null for any other intent, or when nothing could be taken. Blocking.
     */
    fun fromShare(ctx: Context, intent: Intent): JSONObject? {
        if (intent.action != Intent.ACTION_SEND && intent.action != Intent.ACTION_SEND_MULTIPLE) return null
        val reader = ShareCompat.IntentReader(ctx, intent)
        val uris = (0 until reader.streamCount).mapNotNull { reader.getStream(it) }
        val staged = try {
            stageAll(ctx, uris)
        } catch (e: StageException) {
            emptyList()
        }
        val text = reader.text?.toString()?.take(MAX_SHARED_TEXT)
        if (staged.isEmpty() && text.isNullOrEmpty()) return null
        val files = JSONArray()
        staged.forEach { files.put(it.json()) }
        return JSONObject().put("files", files).apply { if (!text.isNullOrEmpty()) put("text", text) }
    }
}
