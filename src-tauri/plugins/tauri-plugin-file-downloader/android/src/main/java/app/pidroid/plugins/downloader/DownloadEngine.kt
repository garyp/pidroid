package app.pidroid.plugins.downloader

import android.content.Context
import java.io.File
import java.io.IOException
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import okhttp3.Call
import okhttp3.Callback
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okio.buffer
import okio.sink

data class DownloadEventSnapshot(
    val downloadId: Long,
    val status: String,
    val bytesDownloaded: Long,
    val totalBytes: Long,
    val reason: String?,
    val absolutePath: String?,
)

data class DownloadEntrySnapshot(
    val downloadId: Long,
    val status: String,
    val bytesDownloaded: Long,
    val totalBytes: Long,
    val absolutePath: String?,
)

/**
 * Process-local singleton (lives in the `:downloader` process — see the
 * design spec's Architecture section) owning the OkHttp transfer loop,
 * `DownloadRequestStore`, and classification. `DownloadUidtJobService`
 * (Task 5) calls into this on `onStartJob`; `DownloadEngineBindService`
 * (Task 5) relays this object's events over Messenger to the main
 * process.
 *
 * A plain Kotlin `object` rather than an injected instance: this mirrors
 * `AgentService`'s own use of process-local shared state (see
 * `docs/architecture/foreground-service.md`) — there is exactly one
 * `:downloader` process, so a singleton correctly models "the one engine
 * this process runs," and both `DownloadUidtJobService` and
 * `DownloadEngineBindService` need to reach the SAME in-memory state
 * (in-flight OkHttp `Call`s, listeners) without their own IPC layer
 * between them (they're in the same process — no IPC needed there at
 * all).
 */
object DownloadEngine {
    private lateinit var appContext: Context
    private lateinit var requestStore: DownloadRequestStore
    private val client = OkHttpClient()
    private val scope = CoroutineScope(Dispatchers.IO + SupervisorJob())
    private val listeners = ConcurrentHashMap.newKeySet<(DownloadEventSnapshot) -> Unit>()
    private val activeCalls = ConcurrentHashMap<Long, Call>()
    private val phases = ConcurrentHashMap<Long, TransferPhase>()
    private val totalBytesById = ConcurrentHashMap<Long, Long>()
    private val nextId = AtomicLong(1)
    @Volatile private var initialized = false

    private const val TEMP_SUFFIX = ".pidroid-download-tmp"
    /** Throttle for persisting progress to DownloadRequestStore — see the
     * design spec: a process kill between persists loses at most this
     * much resume precision, never correctness. */
    private const val PROGRESS_PERSIST_INTERVAL_BYTES = 1_000_000L

    fun init(context: Context) {
        if (initialized) return
        synchronized(this) {
            if (initialized) return
            appContext = context.applicationContext
            requestStore = DownloadRequestStore(appContext)
            initialized = true
        }
    }

    fun addListener(listener: (DownloadEventSnapshot) -> Unit) = listeners.add(listener)
    fun removeListener(listener: (DownloadEventSnapshot) -> Unit) { listeners.remove(listener) }

    fun getDownloadsRoot(): File = File(appContext.getExternalFilesDir(null), "downloads")

    fun startDownload(
        url: String,
        relativePath: String,
        headers: Map<String, String>?,
        allowMetered: Boolean,
        title: String?,
        description: String?,
    ): Long {
        val id = nextId.getAndIncrement()
        val metadata = DownloadRequestMetadata(url, relativePath, headers, allowMetered, title, description)
        requestStore.put(id, metadata)
        phases[id] = TransferPhase.NOT_ATTEMPTED
        UidtScheduler.scheduleJob(appContext, id)
        emitCurrentState(id)
        return id
    }

    /** True resume: does NOT touch persisted bytesDownloaded/validator —
     * the next attempt (via UidtScheduler -> attempt()) reads them as-is
     * from requestStore and sends Range/If-Range per RangeResume.kt. */
    fun forceResume(downloadId: Long): Long? {
        if (requestStore.get(downloadId) == null) return null
        phases[downloadId] = TransferPhase.NOT_ATTEMPTED
        UidtScheduler.scheduleJob(appContext, downloadId)
        emitCurrentState(downloadId)
        return downloadId
    }

    /** Discards resume state and the partial temp file, then re-attempts
     * from byte 0 — the data-loss-warning path (see LocalModelSection.tsx
     * Task 8 for the UI-side warning). */
    fun forceRestart(downloadId: Long): Long? {
        val original = requestStore.get(downloadId) ?: return null
        tempFile(original.relativePath).delete()
        requestStore.put(downloadId, original.copy(bytesDownloaded = 0, validator = null))
        phases[downloadId] = TransferPhase.NOT_ATTEMPTED
        UidtScheduler.scheduleJob(appContext, downloadId)
        emitCurrentState(downloadId)
        return downloadId
    }

    fun cancelDownload(downloadId: Long) {
        activeCalls.remove(downloadId)?.cancel()
        requestStore.get(downloadId)?.let { tempFile(it.relativePath).delete() }
        requestStore.remove(downloadId)
        phases.remove(downloadId)
        totalBytesById.remove(downloadId)
        UidtScheduler.cancelJob(appContext, downloadId)
    }

    fun removeDownload(downloadId: Long) = cancelDownload(downloadId)

    fun listDownloads(): List<DownloadEntrySnapshot> =
        (requestStore.allIds() + phases.keys).distinct().mapNotNull { id ->
            val metadata = requestStore.get(id) ?: return@mapNotNull null
            val phase = phases[id] ?: TransferPhase.NOT_ATTEMPTED
            DownloadEntrySnapshot(
                downloadId = id,
                status = classify(phase, metadata.allowMetered, currentMeteredAvailability()),
                bytesDownloaded = metadata.bytesDownloaded,
                totalBytes = totalBytesById[id] ?: 0,
                absolutePath = if (phase == TransferPhase.COMPLETE) finalFile(metadata.relativePath).absolutePath else null,
            )
        }

    /** Called by `DownloadUidtJobService.onStartJob` — runs one attempt
     * (which may itself be a resume) and reports completion back via
     * `onDone` so the caller can call `jobFinished`. */
    fun runJob(downloadId: Long, onDone: () -> Unit) {
        val metadata = requestStore.get(downloadId)
        if (metadata == null) {
            onDone()
            return
        }
        val availability = currentMeteredAvailability()
        if (availability == MeteredAvailability.NO_NETWORK ||
            (availability == MeteredAvailability.METERED_ONLY && !metadata.allowMetered)
        ) {
            // Pre-attempt check (design spec): don't waste a request:
            phases[downloadId] = TransferPhase.NOT_ATTEMPTED
            emitCurrentState(downloadId)
            onDone()
            return
        }
        phases[downloadId] = TransferPhase.RUNNING
        emitCurrentState(downloadId)
        attempt(downloadId, metadata, onDone)
    }

    private fun attempt(downloadId: Long, metadata: DownloadRequestMetadata, onDone: () -> Unit) {
        val dest = finalFile(metadata.relativePath)
        val temp = tempFile(metadata.relativePath)
        dest.parentFile?.mkdirs()
        val resumeState = if (temp.exists() && metadata.bytesDownloaded > 0) {
            ResumeState(metadata.bytesDownloaded, metadata.validator)
        } else {
            null
        }
        val resumeHeaders = buildResumeHeaders(resumeState)
        val requestedResume = resumeHeaders.isNotEmpty()
        val builder = Request.Builder().url(metadata.url)
        metadata.headers?.forEach { (k, v) -> builder.addHeader(k, v) }
        resumeHeaders.forEach { (k, v) -> builder.addHeader(k, v) }
        val call = client.newCall(builder.build())
        activeCalls[downloadId] = call
        call.enqueue(object : Callback {
            override fun onFailure(call: Call, e: IOException) {
                activeCalls.remove(downloadId)
                phases[downloadId] = TransferPhase.FAILED_ATTEMPT
                emitCurrentState(downloadId)
                onDone()
            }

            override fun onResponse(call: Call, response: Response) {
                activeCalls.remove(downloadId)
                try {
                    handleResponse(downloadId, metadata, response, requestedResume, temp, dest)
                } finally {
                    onDone()
                }
            }
        })
    }

    private fun handleResponse(
        downloadId: Long,
        metadata: DownloadRequestMetadata,
        response: Response,
        requestedResume: Boolean,
        temp: File,
        dest: File,
    ) {
        if (!response.isSuccessful) {
            response.close()
            val terminal = response.code in 400..499
            phases[downloadId] = if (terminal) TransferPhase.PERMANENT_FAILURE else TransferPhase.FAILED_ATTEMPT
            emitCurrentState(downloadId, reason = if (terminal) "HTTP_${response.code}" else null)
            return
        }
        val outcome = interpretResumeResponse(response.code, requestedResume)
        if (outcome == ResumeOutcome.FRESH_DOWNLOAD && temp.exists()) temp.delete()
        val body = response.body ?: run {
            phases[downloadId] = TransferPhase.FAILED_ATTEMPT
            emitCurrentState(downloadId)
            return
        }
        val validator = response.header("ETag") ?: response.header("Last-Modified")
        val totalBytes = (if (outcome == ResumeOutcome.RESUMED) temp.length() else 0) + body.contentLength()
        totalBytesById[downloadId] = totalBytes
        var written = if (outcome == ResumeOutcome.RESUMED) temp.length() else 0
        var lastPersistedAt = written
        val append = outcome == ResumeOutcome.RESUMED
        try {
            temp.sink(append = append).buffer().use { sink ->
                body.source().use { source ->
                    val buffer = okio.Buffer()
                    var read: Long
                    while (source.read(buffer, 65536).also { read = it } != -1L) {
                        sink.write(buffer, read)
                        written += read
                        if (written - lastPersistedAt >= PROGRESS_PERSIST_INTERVAL_BYTES) {
                            requestStore.updateProgress(downloadId, written, validator)
                            lastPersistedAt = written
                            emitCurrentState(downloadId, bytesOverride = written, totalOverride = totalBytes)
                        }
                    }
                }
            }
        } catch (e: IOException) {
            requestStore.updateProgress(downloadId, written, validator)
            phases[downloadId] = TransferPhase.FAILED_ATTEMPT
            emitCurrentState(downloadId, bytesOverride = written, totalOverride = totalBytes)
            return
        }
        requestStore.updateProgress(downloadId, written, validator)
        if (!temp.renameTo(dest)) {
            dest.delete()
            if (!temp.renameTo(dest)) {
                phases[downloadId] = TransferPhase.FAILED_ATTEMPT
                emitCurrentState(downloadId)
                return
            }
        }
        phases[downloadId] = TransferPhase.COMPLETE
        totalBytesById[downloadId] = written
        emitCurrentState(downloadId, bytesOverride = written, totalOverride = written, absolutePathOverride = dest.absolutePath)
        requestStore.remove(downloadId)
    }

    private fun emitCurrentState(
        downloadId: Long,
        reason: String? = null,
        bytesOverride: Long? = null,
        totalOverride: Long? = null,
        absolutePathOverride: String? = null,
    ) {
        val metadata = requestStore.get(downloadId)
        val phase = phases[downloadId] ?: return
        val status = classify(phase, metadata?.allowMetered ?: false, currentMeteredAvailability())
        val snapshot = DownloadEventSnapshot(
            downloadId = downloadId,
            status = status,
            bytesDownloaded = bytesOverride ?: metadata?.bytesDownloaded ?: 0,
            totalBytes = totalOverride ?: totalBytesById[downloadId] ?: 0,
            reason = if (status == "failed") reason else null,
            absolutePath = absolutePathOverride,
        )
        listeners.forEach { it(snapshot) }
    }

    private fun currentMeteredAvailability(): MeteredAvailability {
        val cm = appContext.getSystemService(Context.CONNECTIVITY_SERVICE) as android.net.ConnectivityManager
        val network = cm.activeNetwork ?: return MeteredAvailability.NO_NETWORK
        val caps = cm.getNetworkCapabilities(network) ?: return MeteredAvailability.NO_NETWORK
        if (!caps.hasCapability(android.net.NetworkCapabilities.NET_CAPABILITY_INTERNET)) {
            return MeteredAvailability.NO_NETWORK
        }
        return if (caps.hasCapability(android.net.NetworkCapabilities.NET_CAPABILITY_NOT_METERED)) {
            MeteredAvailability.UNMETERED_AVAILABLE
        } else {
            MeteredAvailability.METERED_ONLY
        }
    }

    private fun finalFile(relativePath: String) = File(getDownloadsRoot(), relativePath)
    private fun tempFile(relativePath: String) = File(finalFile(relativePath).path + TEMP_SUFFIX)
}
