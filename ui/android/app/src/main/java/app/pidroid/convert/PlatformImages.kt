package app.pidroid.convert

import android.graphics.Bitmap
import android.media.MediaDataSource
import android.media.MediaMetadataRetriever
import android.os.SystemClock
import android.util.Log
import java.io.ByteArrayOutputStream
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ExecutionException
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException
import java.util.concurrent.atomic.AtomicBoolean

/**
 * HEIF (HEIC) and AVIF stills for the converter (owner decision 2026-11-28, option 1). The
 * `image` crate has no decoder for them, and the platform's decoder cannot run in the isolated
 * [ConvertService] (it needs the media codec services; task-11b-report.md), so the app asks the
 * platform's media service through [MediaMetadataRetriever], as MediaProvider's thumbnails do
 * (AOSP `ThumbnailUtils.createImageThumbnail`): the container parse and the HEVC/AV1 decode run
 * in the media server and codec processes, and this process gets a [Bitmap] back. Our code never
 * parses the untrusted bytes: [isHeifOrAvif] reads only the 4-byte `ftyp` brand, and the
 * [MediaDataSource] only hands out byte ranges.
 *
 * The [Bitmap] is our own pixels: it is encoded as a JPEG at quality [QUALITY] (`Bitmap.compress`
 * only encodes) and goes to the isolated converter like any picked JPEG, which fits and
 * re-encodes it for the model. JPEG rather than PNG: a 12 MP photo's PNG is slow to write and a
 * 50 MP one's would pass the converter's 64 MiB input; the converter re-encodes the result
 * anyway. The bitmap comes back upright: the retriever applies the image's rotation (AOSP
 * `android_media_MediaMetadataRetriever.cpp` `getBitmapFromVideoFrame`, `rotate(…,
 * mRotationAngle)`).
 *
 * Bounds: the primary image's declared size (`METADATA_KEY_IMAGE_WIDTH`/`HEIGHT`) is checked
 * against the converter's `MAX_PIXELS` before the decode; the decode runs on its own thread and
 * is abandoned at the caller's deadline (the media server finishes or fails it; one at a time).
 *
 * API reference (developer.android.com, read 2026-11-28): `MediaMetadataRetriever`
 * `setDataSource(MediaDataSource)`, `extractMetadata`, `getPrimaryImage(BitmapParams)`, `close()`
 * (API 29); `MediaMetadataRetriever.BitmapParams.setPreferredConfig` (API 28).
 */
internal object PlatformImages {
    private const val TAG = "PidroidConvert"

    /** The converter's `MAX_PIXELS` (`core/convert/src/image.rs`). */
    const val MAX_PIXELS = 50_000_000L

    /** The JPEG quality the decoded pixels are handed to the converter at (it re-encodes them). */
    private const val QUALITY = 92

    /** The converter's wire format (`pidroid-convert-wire`): refusal codes and the status byte. */
    private const val UNDECODABLE: Byte = 1
    private const val TOO_LARGE: Byte = 2
    private const val COMPLETE: Byte = 0xFE.toByte()

    /** HEIF and AVIF `ftyp` major brands (`pidroid-convert-wire` `heif_type`). */
    private val BRANDS = setOf("heic", "heix", "heim", "heis", "hevc", "hevx", "mif1", "msf1", "avif", "avis")

    private val running = AtomicBoolean(false)
    private val decoder = Executors.newSingleThreadExecutor { Thread(it, "convert-heif") }

    /** What [decode] made of an input: a JPEG of its pixels, or the reply to give at once. */
    sealed interface Outcome {
        class Jpeg(val bytes: ByteArray) : Outcome
        class Reply(val reply: ConvertReply) : Outcome
    }

    /** Whether [b] starts with an ISO-BMFF `ftyp` box whose major brand is HEIF or AVIF. */
    fun isHeifOrAvif(b: ByteArray): Boolean =
        b.size >= 12 && String(b, 4, 4, Charsets.ISO_8859_1) == "ftyp" && String(b, 8, 4, Charsets.ISO_8859_1) in BRANDS

    /** Decodes [input] (a HEIF or AVIF) with the platform within [timeoutMs]. */
    fun decode(input: ByteArray, timeoutMs: Long): Outcome {
        if (!running.compareAndSet(false, true)) {
            return Outcome.Reply(ConvertReply(ConvertReply.BUSY, null, "an earlier HEIF/AVIF decode is still running"))
        }
        val f = try {
            CompletableFuture.supplyAsync({
                try {
                    decodeNow(input)
                } finally {
                    running.set(false)
                }
            }, decoder)
        } catch (e: RuntimeException) {
            running.set(false)
            throw e
        }
        return try {
            f.get(timeoutMs, TimeUnit.MILLISECONDS)
        } catch (e: TimeoutException) {
            Log.w(TAG, "platform decode of ${input.size} bytes still running after $timeoutMs ms; abandoned")
            Outcome.Reply(ConvertReply(ConvertReply.TIMEOUT, null, "the platform decode took over $timeoutMs ms"))
        } catch (e: ExecutionException) {
            Outcome.Reply(ConvertReply(ConvertReply.FAILED, null, "platform decode: ${e.cause}"))
        }
    }

    private fun refused(code: Byte) = Outcome.Reply(ConvertReply(ConvertReply.OK, byteArrayOf(0, code, COMPLETE), null))

    private fun decodeNow(input: ByteArray): Outcome {
        val t0 = SystemClock.uptimeMillis()
        MediaMetadataRetriever().use { r ->
            try {
                r.setDataSource(Bytes(input))
            } catch (e: RuntimeException) {
                return refused(UNDECODABLE)
            }
            val w = r.extractMetadata(MediaMetadataRetriever.METADATA_KEY_IMAGE_WIDTH)?.toLongOrNull()
            val h = r.extractMetadata(MediaMetadataRetriever.METADATA_KEY_IMAGE_HEIGHT)?.toLongOrNull()
            if (w == null || h == null || w <= 0 || h <= 0) return refused(UNDECODABLE)
            if (w * h > MAX_PIXELS) return refused(TOO_LARGE)
            val params = MediaMetadataRetriever.BitmapParams().apply { preferredConfig = Bitmap.Config.ARGB_8888 }
            val bitmap = try {
                r.getPrimaryImage(params)
            } catch (e: RuntimeException) {
                null
            } ?: return refused(UNDECODABLE)
            try {
                if (bitmap.width.toLong() * bitmap.height > MAX_PIXELS) return refused(TOO_LARGE)
                val t1 = SystemClock.uptimeMillis()
                // Pre-sized (about 2 bits a pixel at this quality) so a 50 MP bitmap's JPEG does not
                // grow and copy its buffer several times.
                val out = ByteArrayOutputStream(minOf(bitmap.width.toLong() * bitmap.height / 4, ConvertService.MAX_INPUT_BYTES.toLong()).toInt())
                if (!bitmap.compress(Bitmap.CompressFormat.JPEG, QUALITY, out)) return refused(UNDECODABLE)
                if (out.size() > ConvertService.MAX_INPUT_BYTES) return refused(TOO_LARGE)
                // Sizes and times only, never content.
                Log.i(TAG, "platform decode: ${input.size} bytes to ${bitmap.width}x${bitmap.height} in ${t1 - t0} ms, JPEG ${out.size()} bytes in ${SystemClock.uptimeMillis() - t1} ms")
                return Outcome.Jpeg(out.toByteArray())
            } finally {
                bitmap.recycle()
            }
        }
    }

    /** [b] as a data source: the media server reads byte ranges of it; nothing here parses it. */
    private class Bytes(private val b: ByteArray) : MediaDataSource() {
        override fun readAt(position: Long, buffer: ByteArray, offset: Int, size: Int): Int {
            if (position < 0 || position >= b.size) return -1
            val n = minOf(size.toLong(), b.size - position).toInt()
            System.arraycopy(b, position.toInt(), buffer, offset, n)
            return n
        }

        override fun getSize(): Long = b.size.toLong()

        override fun close() {}
    }
}
