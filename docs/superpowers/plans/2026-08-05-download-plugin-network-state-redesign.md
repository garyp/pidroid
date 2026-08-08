# Download Plugin Network-State Redesign Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the broken PR #100 force-cellular feature with a correct one: `tauri-plugin-file-downloader`'s Kotlin plugin classifies pending/paused downloads itself (via `ConnectivityManager` plus `DownloadManager`'s own genuine size-cap/retry reasons), persists what it needs across app/device restarts, and exposes one `forceResume` action — PiDroid's UI only ever switches on a small status enum.

**Architecture:** Bottom-up: Kotlin plugin (classification + persistence + `forceResume`) → Rust wire types + guest-js → React UI + unit tests → Playwright E2E → Android emulator verification. Each task produces something the next consumes; earlier tasks are verified by compilation/build checks (no JVM test harness exists for this plugin), later tasks by their respective test suites, and the final task is the only one that exercises real `DownloadManager`/`ConnectivityManager` behavior.

**Tech Stack:** Kotlin (Android plugin), Rust (Tauri command layer), TypeScript/React 19 (guest-js + UI), Vitest, Playwright, Android emulator (`tests/android/`).

## Global Constraints

- TS strict mode; `verbatimModuleSyntax`; `noUnusedLocals`/`noUnusedParameters` — no unused imports/params.
- Every changed TS file must pass `npm run build` (`tsc --noEmit && vite build`). Default suite `npm test` must stay green after every TS-touching task.
- No dynamic `import()` inside function bodies.
- This is a straight replacement of the PR #100 feature (already on `main`), not additive — the old `PAUSED_QUEUED_FOR_WIFI`-gated code path, `EntryRuntimeState`'s `allowMetered` field, `handleForceCellular`, and the exported `PAUSED_QUEUED_FOR_WIFI` constant are all removed, not kept alongside the new path.
- New wire status enum, exact values, used verbatim across every layer: `"running" | "queued" | "retrying" | "blocked_metered" | "blocked_no_network" | "blocked_size_cap" | "complete" | "failed"`.
- `reason` on `DownloadEvent` is only ever populated for `status === "failed"` from this point on.
- Any change to `src-tauri/plugins/tauri-plugin-file-downloader/android/**` or `src-tauri/plugins/tauri-plugin-file-downloader/src/**` requires Android verification per AGENTS.md — Task 5 owns this. In this remote sandbox there is no `/dev/kvm` and no `adb`/`emulator` toolchain preinstalled (confirmed at plan-authoring time) — Task 5 must still install the toolchain and run every build-level check that doesn't require a running emulator (per AGENTS.md's "toolchain missing? install it" guidance), and must explicitly report BLOCKED only at the genuine emulator-boot wall, not before.
- Full design background: `docs/superpowers/specs/2026-08-05-download-plugin-network-state-redesign-design.md`.

---

### Task 1: Kotlin plugin — persistence, classification, `forceResume`

**Files:**
- Modify: `src-tauri/plugins/tauri-plugin-file-downloader/android/src/main/java/app/pidroid/plugins/downloader/DownloaderPlugin.kt` (full-file replacement — the changes touch roughly half the file's structure: new imports, new data classes, a new persistence class, `cursorToEntry`/`queryEvent` rewritten, `statusToString` deleted, `reasonToString` slimmed, `startDownload` split, `removeById` renamed and extracted, new `forceResume` command, constructor gets an `init` block)

**Interfaces:**
- Produces: a new Tauri Android command `forceResume` (args: `downloadId: Long`, `onEvent: Channel`; resolves `{downloadId: Long}` — a NEW id, since cancel-and-recreate is unavoidable). Every `DownloadEventPayload`/`DownloadEntryPayload`'s `status` field now one of the 7 values from Global Constraints; `reason` only set when `status == "failed"`. Consumed by Task 2 (Rust `mobile.rs`/`lib.rs` mirror this exact command name/args/response shape).

- [ ] **Step 1: Replace the file**

This is a full-file replacement. Read the current file first (`DownloaderPlugin.kt`) to confirm you're starting from the same baseline this plan was written against — the doc comments below are carried over verbatim from that file except where a comment describes now-changed behavior (marked "Redesign:" where updated). Replace the entire file content with:

```kotlin
// tauri-plugin-file-downloader — Android implementation.
//
// Deliberately self-contained: no PiDroid-specific imports or references.
// Everything this plugin needs comes from the Android SDK, kotlinx.coroutines,
// and the Tauri Android core (`app.tauri.*`, provided by the `:tauri-android`
// Gradle project every Tauri Android app/plugin depends on).
//
// Uses android.app.DownloadManager (a system service) rather than a
// hand-rolled HTTP client: it survives process death, handles retries, and
// (per the wire-shape spec this plugin implements) writes into the app's
// external-files-dir "downloads" subdirectory — DownloadManager cannot write
// into internal app data, which is why getDownloadsRoot() below resolves to
// getExternalFilesDir(null)/downloads rather than the internal filesDir.
//
// Redesign (docs/superpowers/specs/2026-08-05-download-plugin-network-state-redesign-design.md):
// DownloadManager's own STATUS_PENDING/STATUS_PAUSED + COLUMN_REASON do NOT
// reliably distinguish "blocked because this request disallows metered data
// and only cellular is available" from any other non-running state on
// modern (JobScheduler-backed) Android — PAUSED_QUEUED_FOR_WIFI is
// documented (AOSP DownloadManager.java Javadoc) as firing specifically when
// a download EXCEEDS A SIZE LIMIT over mobile, a distinct, legacy mechanism.
// This plugin now classifies every pending/paused row itself, combining
// DownloadManager's own genuine PAUSED_QUEUED_FOR_WIFI (size cap) and
// PAUSED_WAITING_TO_RETRY (transient backoff) reasons with a live
// ConnectivityManager check for everything else, and exposes the result as
// one of a small set of app-facing status strings (see classifyStatus's doc
// comment) — callers never see a raw DownloadManager reason for a
// pending/paused row.
package app.pidroid.plugins.downloader

import android.app.Activity
import android.app.DownloadManager
import android.content.Context
import android.content.SharedPreferences
import android.database.Cursor
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Uri
import androidx.appcompat.app.AppCompatActivity
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import org.json.JSONObject

@InvokeArg
class StartDownloadArgs {
    lateinit var url: String
    lateinit var relativePath: String
    var headers: Map<String, String>? = null
    var allowMetered: Boolean? = null
    // Opaque caller-supplied notification text — this plugin has no concept
    // of what is being downloaded, only that a caller may want the system
    // download notification to say something more specific than the
    // destination file name (which, per TEMP_SUFFIX below, is never the
    // real final name anyway). Left null = Android's default notification
    // text (whatever DownloadManager derives on its own).
    var title: String? = null
    var description: String? = null
    lateinit var onEvent: Channel
}

@InvokeArg
class WatchDownloadArgs {
    var downloadId: Long = 0
    lateinit var onEvent: Channel
}

@InvokeArg
class DownloadIdArgs {
    var downloadId: Long = 0
}

@InvokeArg
class ForceResumeArgs {
    var downloadId: Long = 0
    lateinit var onEvent: Channel
}

/**
 * Wire shape for a single `onEvent` message and for `watchDownload`'s
 * re-attached stream. Field names must stay camelCase exactly as written —
 * they are serialized as-is by Jackson (the Tauri Android core's default
 * ObjectMapper uses no naming-strategy override) and deserialized on the
 * Rust side into `DownloadEvent` (src/models.rs), which expects
 * `downloadId`/`bytesDownloaded`/`totalBytes`/`reason`/`absolutePath`.
 *
 * Redesign: `status` is now one of "running" | "queued" | "retrying" |
 * "blocked_metered" | "blocked_no_network" | "blocked_size_cap" |
 * "complete" | "failed" (see classifyStatus). `reason` is only ever
 * populated when `status == "failed"` — every other pause/block distinction
 * that used to be a DownloadManager reason string is now a first-class
 * status value instead.
 */
private data class DownloadEventPayload(
    val downloadId: Long,
    val status: String,
    val bytesDownloaded: Long,
    val totalBytes: Long,
    val reason: String? = null,
    val absolutePath: String? = null,
)

/** Same shape minus `reason` — mirrors Rust's `DownloadEntry`. */
private data class DownloadEntryPayload(
    val downloadId: Long,
    val status: String,
    val bytesDownloaded: Long,
    val totalBytes: Long,
    val absolutePath: String? = null,
)

/**
 * Everything the plugin needs to remember about one download in order to
 * (a) classify a pending/paused row correctly (`allowMetered`) and (b)
 * recreate the request in `forceResume` (everything else). Persisted via
 * `DownloadRequestStore` so both keep working across an app restart or
 * device reboot — the same durability `DownloadManager`'s own rows already
 * have.
 */
private data class DownloadRequestMetadata(
    val url: String,
    val relativePath: String,
    val headers: Map<String, String>?,
    val allowMetered: Boolean,
    val title: String?,
    val description: String?,
)

/**
 * Persists per-download request metadata to a private SharedPreferences
 * file, with an in-memory cache so classification (run every 200ms poll
 * tick, for every pending/paused download) never hits disk. One JSON blob
 * under a single key — the data volume (a handful of in-flight downloads at
 * most, each a few hundred bytes) makes whole-blob rewrite simpler and
 * safer than incremental JSON editing, and `SharedPreferences.Editor.apply()`
 * is async/non-blocking on the calling thread.
 *
 * Plain Android app-private storage — survives process death AND device
 * reboot, same durability `DownloadManager`'s own rows already have. Lost
 * only if the app is uninstalled or its data is cleared, matching
 * `DownloadManager`'s own rows' fate in that case too.
 */
private class DownloadRequestStore(ctx: Context) {
    private val prefs: SharedPreferences =
        ctx.getSharedPreferences("pidroid_downloader_state", Context.MODE_PRIVATE)
    private val cache = ConcurrentHashMap<Long, DownloadRequestMetadata>()

    init {
        val raw = prefs.getString(KEY, null)
        if (raw != null) {
            try {
                val obj = JSONObject(raw)
                for (key in obj.keys()) {
                    cache[key.toLong()] = fromJson(obj.getJSONObject(key))
                }
            } catch (e: Exception) {
                // Corrupt/unreadable persisted state — start empty rather
                // than crash the plugin. DownloadManager's own rows are
                // unaffected; only our own classification/forceResume
                // metadata is lost, degrading gracefully to "assume
                // allowMetered: false" (classifyStatus's own default) and
                // forceResume rejecting until a fresh download re-seeds it.
            }
        }
    }

    fun put(downloadId: Long, metadata: DownloadRequestMetadata) {
        cache[downloadId] = metadata
        persist()
    }

    fun get(downloadId: Long): DownloadRequestMetadata? = cache[downloadId]

    fun remove(downloadId: Long) {
        if (cache.remove(downloadId) != null) persist()
    }

    /** Drops any persisted entry whose downloadId no longer has a matching
     * DownloadManager row at all — defensive cleanup for an entry that
     * somehow survived past its row's own removal (e.g. a crash between the
     * two), mirroring the app-level `findOrphanedDownloads` pattern
     * (`src/local-llm/orphan-sweep.ts`) at this plugin's own layer. Called
     * once at plugin construction. */
    fun sweepOrphans(liveDownloadIds: Set<Long>) {
        val stale = cache.keys.filter { it !in liveDownloadIds }
        if (stale.isEmpty()) return
        stale.forEach { cache.remove(it) }
        persist()
    }

    private fun persist() {
        val obj = JSONObject()
        for ((id, metadata) in cache) {
            obj.put(id.toString(), toJson(metadata))
        }
        prefs.edit().putString(KEY, obj.toString()).apply()
    }

    private fun toJson(m: DownloadRequestMetadata): JSONObject = JSONObject().apply {
        put("url", m.url)
        put("relativePath", m.relativePath)
        put("headers", m.headers?.let { headers -> JSONObject().apply { headers.forEach { (k, v) -> put(k, v) } } } ?: JSONObject.NULL)
        put("allowMetered", m.allowMetered)
        put("title", m.title ?: JSONObject.NULL)
        put("description", m.description ?: JSONObject.NULL)
    }

    private fun fromJson(obj: JSONObject): DownloadRequestMetadata {
        val headersObj = obj.optJSONObject("headers")
        val headers = headersObj?.let { h -> h.keys().asSequence().associateWith { h.getString(it) } }
        return DownloadRequestMetadata(
            url = obj.getString("url"),
            relativePath = obj.getString("relativePath"),
            headers = headers,
            allowMetered = obj.getBoolean("allowMetered"),
            title = if (obj.isNull("title")) null else obj.getString("title"),
            description = if (obj.isNull("description")) null else obj.getString("description"),
        )
    }

    companion object {
        private const val KEY = "requests"
    }
}

@TauriPlugin
class DownloaderPlugin(private val activity: Activity) : Plugin(activity) {
    // applicationContext only — never hold the Activity itself. Downloads
    // (and their DownloadManager rows) can easily outlive the Activity that
    // started them.
    private val ctx: Context
        get() = activity.applicationContext

    private val downloadManager: DownloadManager
        get() = ctx.getSystemService(Context.DOWNLOAD_SERVICE) as DownloadManager

    private val root: File
        get() = File(ctx.getExternalFilesDir(null), "downloads")

    companion object {
        /**
         * Fix round 1 (Task 7 review, per-SoC model selection): EVERY
         * download now targets a temp destination (`finalPath + TEMP_SUFFIX`)
         * and gets atomically moved (`File.renameTo`, an atomic same-
         * filesystem rename) onto the FINAL destination only once
         * DownloadManager reports it complete — see `resolveCompletedPath`.
         *
         * Why: `DownloadManager.Request.setDestinationUri` rejects with
         * `ERROR_FILE_ALREADY_EXISTS` if given a path that already has a
         * file, so re-downloading a variant to the SAME fixed
         * `modelRelativePath(entry)` (the whole point of the on-disk-path
         * normalization in Task 6) used to require deleting the OLD working
         * file BEFORE the new download even started — violating the plan's
         * fail-closed constraint (a failed re-download left NO file at all).
         * Downloading to a temp path sidesteps the constraint entirely: the
         * OLD file at the final path is untouched (and still fully usable)
         * for the ENTIRE duration of the new download, and is only ever
         * replaced by a single atomic rename once the new content is fully
         * on disk and DownloadManager has confirmed success. A failed/
         * cancelled re-download leaves the temp file orphaned (cleaned up by
         * `cancelInternal`) and the old final file exactly as it was.
         *
         * A deliberately distinctive suffix (not `.part`/`.tmp`, which real
         * caller-supplied filenames could plausibly end in) so
         * `resolveCompletedPath`'s `removeSuffix` transform can never
         * misfire against a legitimate final filename that happens to share
         * a common temp-file extension.
         */
        private const val TEMP_SUFFIX = ".pidroid-download-tmp"
    }

    // SupervisorJob: one watcher coroutine throwing must not cancel its
    // siblings. Dispatchers.IO: DownloadManager.query() does a ContentProvider
    // round-trip, which is blocking I/O.
    private val scope = CoroutineScope(Dispatchers.IO + SupervisorJob())
    private val watchers = ConcurrentHashMap<Long, Job>()
    private val requestStore = DownloadRequestStore(ctx)

    init {
        // Defensive sweep: drop any persisted request metadata whose
        // downloadId no longer has a matching DownloadManager row — see
        // DownloadRequestStore.sweepOrphans's doc comment.
        val liveIds = mutableSetOf<Long>()
        downloadManager.query(DownloadManager.Query()).use { cursor ->
            val idIdx = cursor.getColumnIndexOrThrow(DownloadManager.COLUMN_ID)
            while (cursor.moveToNext()) liveIds.add(cursor.getLong(idIdx))
        }
        requestStore.sweepOrphans(liveIds)
    }

    @Command
    fun startDownload(invoke: Invoke) {
        val args = invoke.parseArgs(StartDownloadArgs::class.java)

        // Containment check. The Rust command (`start_download` in
        // src/lib.rs) already rejects absolute paths and `..` components
        // before dispatching here, and that is the check every PiDroid caller
        // actually passes through. This one is deliberate duplication: this
        // plugin module is documented as standalone-extractable (see the file
        // header — no PiDroid-specific imports), so it must not depend on a
        // caller-side check for the containment of a path it turns into a
        // DownloadManager destination. Canonical-prefix rather than a string
        // test on the raw input: canonicalPath resolves `..`, `.` AND
        // symlinks, and it works on a path that does not exist yet. It can
        // throw IOException, which fails CLOSED: PluginManager.kt wraps every
        // command dispatch in `catch (e: Exception) -> invoke.reject(...)`, so
        // an unresolvable path rejects the download rather than proceeding.
        val dest = File(root, args.relativePath)
        val rootCanonical = root.canonicalPath
        val destCanonical = dest.canonicalPath
        if (destCanonical != rootCanonical &&
            !destCanonical.startsWith(rootCanonical + File.separator)
        ) {
            invoke.reject("invalid relativePath: resolves outside the downloads root")
            return
        }

        // Fix round 1: DownloadManager targets the TEMP destination, never
        // the final one directly — see TEMP_SUFFIX's doc comment. The temp
        // path is derived from the already-validated final path (same
        // parent directory, suffix appended to the filename), so it is
        // within the root by construction; the canonical check above still
        // covers it transitively, but re-derive+re-check explicitly anyway
        // since this plugin is documented as standalone-extractable and
        // must not rely on that transitivity being obvious to a future
        // reader.
        val tempDest = File(dest.path + TEMP_SUFFIX)
        val tempDestCanonical = tempDest.canonicalPath
        if (tempDestCanonical != rootCanonical &&
            !tempDestCanonical.startsWith(rootCanonical + File.separator)
        ) {
            invoke.reject("invalid relativePath: temp destination resolves outside the downloads root")
            return
        }

        val metadata = DownloadRequestMetadata(
            url = args.url,
            relativePath = args.relativePath,
            headers = args.headers,
            allowMetered = args.allowMetered ?: false,
            title = args.title,
            description = args.description,
        )
        val id = enqueueDownload(dest, tempDest, metadata)
        requestStore.put(id, metadata)
        startWatching(id, args.onEvent)
        invoke.resolve(JSObject().put("downloadId", id))
    }

    /**
     * Redesign: replaces the paused-for-Wi-Fi cancel-then-restart the UI
     * used to orchestrate itself (PR #100). One plugin-owned action for
     * BOTH actionable states — `blocked_metered` (needs `allowMetered`
     * flipped) and `retrying` (just needs to skip DownloadManager's own
     * backoff wait) — the caller doesn't need to know or care which.
     * DownloadManager has no API to change an already-enqueued request's
     * network constraint or to force an immediate retry, so cancel-and-
     * recreate (reusing the persisted original request) is the only
     * available mechanism for either. This DOES discard any bytes already
     * downloaded — confirmed: `DownloadManager.Request.setDestinationUri`
     * rejects with `ERROR_FILE_ALREADY_EXISTS` if the destination already
     * has a file (see TEMP_SUFFIX's own doc comment on why this plugin
     * always downloads to a temp path in the first place), so a NEW request
     * can never resume an old, still-present partial file — resumability in
     * DownloadManager is scoped to a row that was never removed, not to a
     * file path. `cancelInternal` deletes the old temp file as part of
     * cancelling, so there genuinely is no partial file left to continue
     * even if there were a way to point a new request at it. PiDroid's UI
     * warns the user about this before calling `forceResume` when bytes are
     * already downloaded — this command itself has no opinion on that, it
     * just does what's asked.
     */
    @Command
    fun forceResume(invoke: Invoke) {
        val args = invoke.parseArgs(ForceResumeArgs::class.java)
        val original = requestStore.get(args.downloadId)
        if (original == null) {
            invoke.reject(
                "no persisted request metadata for downloadId ${args.downloadId} — cannot force-resume " +
                    "(app data may have been cleared, or this download predates this feature)",
            )
            return
        }

        // Re-derive the CURRENT classification rather than trusting a value
        // the caller might have cached — keeps this correct even if state
        // changed between the button rendering and the click landing.
        // Only flips allowMetered when the download was actually blocked on
        // it; for "retrying" (or any other reachable state), allowMetered is
        // carried over unchanged — a retry-backoff skip isn't a statement
        // about network permission.
        val currentStatus = queryEvent(args.downloadId)?.status
        val forceAllowMetered = currentStatus == "blocked_metered"
        val updated = original.copy(allowMetered = original.allowMetered || forceAllowMetered)

        cancelInternal(args.downloadId) // also drops args.downloadId's persisted metadata — see cancelInternal's doc comment

        val dest = File(root, updated.relativePath)
        val tempDest = File(dest.path + TEMP_SUFFIX)
        val newId = enqueueDownload(dest, tempDest, updated)
        requestStore.put(newId, updated)
        startWatching(newId, args.onEvent)
        invoke.resolve(JSObject().put("downloadId", newId))
    }

    /** Builds and enqueues a DownloadManager request for `metadata` at the
     * already-validated `dest`/`tempDest` paths, returning the new
     * downloadId. Assumes the caller has already run the containment check
     * — `startDownload` does so against fresh caller-supplied input;
     * `forceResume`'s `relativePath` is never re-validated because it's
     * always a value a PRIOR `startDownload` call already validated and
     * persisted (see `DownloadRequestMetadata`). Shared so the two commands
     * can't drift on how a request actually gets built. */
    private fun enqueueDownload(dest: File, tempDest: File, metadata: DownloadRequestMetadata): Long {
        dest.parentFile?.mkdirs()
        // A stale temp file from a previous killed/failed attempt at the
        // SAME relativePath would otherwise make setDestinationUri below
        // fail with ERROR_FILE_ALREADY_EXISTS — it's disposable scratch
        // state (never the durable final file), so clearing it is safe.
        if (tempDest.exists()) tempDest.delete()

        val request = DownloadManager.Request(Uri.parse(metadata.url))
            .setDestinationUri(Uri.fromFile(tempDest))
            .setAllowedOverMetered(metadata.allowMetered)
            .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE)
        metadata.title?.let { request.setTitle(it) }
        metadata.description?.let { request.setDescription(it) }
        metadata.headers?.forEach { (key, value) -> request.addRequestHeader(key, value) }

        return downloadManager.enqueue(request)
    }

    @Command
    fun watchDownload(invoke: Invoke) {
        val args = invoke.parseArgs(WatchDownloadArgs::class.java)
        startWatching(args.downloadId, args.onEvent)
        invoke.resolve()
    }

    @Command
    fun listDownloads(invoke: Invoke) {
        val entries = mutableListOf<DownloadEntryPayload>()
        downloadManager.query(DownloadManager.Query()).use { cursor ->
            while (cursor.moveToNext()) {
                entries.add(cursorToEntry(cursor))
            }
        }
        invoke.resolveObject(entries)
    }

    // cancelDownload and removeDownload are intentionally the same operation.
    // DownloadManager has no separate "abort but keep the row" call:
    // `DownloadManager.remove(id)` both stops an in-flight download AND
    // deletes its row plus any partial file, so it is the correct
    // implementation of each. Two commands rather than one because the two
    // wire-level intents differ for the CALLER (stop this running download vs.
    // forget this finished one), and the guest-js/Rust surface is a
    // 1:1 mirror of that; keeping both names means neither caller has to know
    // they collapse to one Android primitive.
    @Command
    fun cancelDownload(invoke: Invoke) {
        val args = invoke.parseArgs(DownloadIdArgs::class.java)
        cancelInternal(args.downloadId)
        invoke.resolve()
    }

    @Command
    fun removeDownload(invoke: Invoke) {
        val args = invoke.parseArgs(DownloadIdArgs::class.java)
        cancelInternal(args.downloadId)
        invoke.resolve()
    }

    /** Shared body for cancelDownload/removeDownload/forceResume's internal
     * cancel-before-recreate step (renamed from the original `removeById` —
     * same body, extracted so it no longer owns `invoke.resolve()` itself,
     * since `forceResume` needs to do more work after cancelling before it
     * resolves).
     *
     * Fix round 1: `downloadManager.remove()` only ever deletes the file
     * at whatever URI IT was given as the destination — the TEMP path
     * (see TEMP_SUFFIX). For a download that already completed and got
     * atomically moved onto the final path (`resolveCompletedPath`), the
     * temp file is already gone and the row's own local_uri no longer
     * corresponds to any real file — `downloadManager.remove()` would
     * silently do nothing to the actual (final) file. Explicitly delete
     * it here so cancelling/removing reliably deletes whatever is really on
     * disk for a completed row.
     *
     * Fix round 2 (CONFIRMED data-loss finding): the derived FINAL path
     * must ONLY be deleted when the row's status is STATUS_SUCCESSFUL
     * (i.e. the atomic move has already happened, so the final path
     * really is this row's own file). For a running/paused/failed row,
     * `local_uri` still ends in TEMP_SUFFIX but the atomic move has NOT
     * happened yet — the final path (if one exists) belongs to a
     * DIFFERENT, PREVIOUS download that is still the entry's valid,
     * in-use file (exactly the redownloadEntry scenario: old model
     * ready, new temp download in flight). Deleting the derived final
     * path unconditionally here (the round-1 bug) meant cancelling an
     * in-flight re-download deleted the still-valid OLD model too — a
     * plain Cancel must never touch a file this row never produced.
     *
     * Fix round 3 (residual data-loss finding): `STATUS_SUCCESSFUL`
     * alone is NOT proof the move already happened — the temp→final
     * rename is LAZY, only ever performed inside `resolveCompletedPath`
     * (called from `cursorToEntry`, itself only reached via the polling
     * watcher's next 200ms tick or a `listDownloads()` call). DownloadManager
     * can flip a row to `STATUS_SUCCESSFUL` before that next tick ever
     * runs — and `stopWatching()` above can cancel the watcher coroutine
     * mid-`delay(200)` before it ever observes this row as complete,
     * narrowing but not closing the window. In that window this row's temp
     * file is STILL the fully-downloaded new content (not yet moved) and
     * the string-derived final path is STILL the previous download's file
     * — deleting it would be the exact same data loss as the round-2 bug,
     * just gated on a status flip instead of a `TEMP_SUFFIX` check. The
     * only reliable signal that the move actually ran is the temp file's
     * own absence (mirrors `resolveCompletedPath`'s own race-safety logic):
     * only delete the derived final path when the row is
     * `STATUS_SUCCESSFUL` AND its temp file no longer exists.
     *
     * Redesign: also drops this downloadId's persisted request metadata —
     * a cancelled/removed row never needs force-resuming again. */
    private fun cancelInternal(downloadId: Long) {
        stopWatching(downloadId)
        downloadManager.query(DownloadManager.Query().setFilterById(downloadId)).use { cursor ->
            if (cursor.moveToFirst()) {
                val statusCode = cursor.getInt(cursor.getColumnIndexOrThrow(DownloadManager.COLUMN_STATUS))
                val idx = cursor.getColumnIndex(DownloadManager.COLUMN_LOCAL_URI)
                val localUriPath = if (idx >= 0) cursor.getString(idx)?.let { Uri.parse(it).path } else null
                if (localUriPath != null) {
                    val tempFile = File(localUriPath)
                    val tempExisted = tempFile.exists()
                    tempFile.delete()
                    if (statusCode == DownloadManager.STATUS_SUCCESSFUL &&
                        localUriPath.endsWith(TEMP_SUFFIX) &&
                        !tempExisted
                    ) {
                        File(localUriPath.removeSuffix(TEMP_SUFFIX)).delete()
                    }
                }
            }
        }
        downloadManager.remove(downloadId)
        requestStore.remove(downloadId)
    }

    @Command
    fun getDownloadsRoot(invoke: Invoke) {
        invoke.resolve(JSObject().put("path", root.absolutePath))
    }

    /**
     * Tauri's Android core calls this on the outgoing `Plugin` instance when
     * the hosting `Activity` is destroyed (e.g. a configuration change like
     * rotation recreates the `Activity`, which recreates every `@TauriPlugin`
     * with it — see `Plugin.kt`'s `triggerOnDestroy`, which calls this
     * overload before the deprecated no-arg one). Without this override,
     * `scope` (backed by a `SupervisorJob`, so cancelling one watcher can't
     * cancel it) is never cancelled: every in-flight 200ms poll loop keeps
     * running forever on the orphaned plugin instance, leaking a coroutine
     * per active download until process death.
     */
    override fun onDestroy(activity: AppCompatActivity) {
        scope.cancel()
        watchers.clear()
    }

    // -------------------------------------------------------------------
    // Polling watcher
    // -------------------------------------------------------------------

    /**
     * Starts (or restarts) a coroutine that polls `DownloadManager.query()`
     * for `downloadId` and forwards each observed row to `channel` as a
     * `DownloadEventPayload`, stopping once the row reaches a terminal
     * status ("complete"/"failed") or disappears (removed/cancelled).
     *
     * Poll interval: 200ms, not the more conservative 500ms a background
     * download watcher would normally use. This plugin's downloads are
     * frequently small (test fixtures, model shards fetched in chunks) and
     * can complete well inside a 500ms window over a fast/local network —
     * too coarse a poll risks missing every in-flight "running" sample and
     * jumping straight from the initial (0-byte) sample to "complete". The
     * extra wakeups are a `ContentProvider` query, not real I/O, so the
     * tighter interval costs negligible battery for a foreground/short-lived
     * download.
     *
     * Redesign: also drops this downloadId's persisted request metadata
     * once a terminal status is observed — a completed or genuinely-failed
     * download never needs `forceResume` again.
     */
    private fun startWatching(downloadId: Long, channel: Channel) {
        stopWatching(downloadId)
        watchers[downloadId] = scope.launch {
            while (isActive) {
                val event = queryEvent(downloadId) ?: break
                channel.sendObject(event)
                if (event.status == "complete" || event.status == "failed") {
                    requestStore.remove(downloadId)
                    break
                }
                delay(200)
            }
            watchers.remove(downloadId)
        }
    }

    private fun stopWatching(downloadId: Long) {
        watchers.remove(downloadId)?.cancel()
    }

    /** Redesign: `reason` is now only populated for a genuinely `"failed"`
     * row — every pause/block distinction that used to be conveyed via a
     * DownloadManager reason string on a "paused" event is now a
     * first-class value of `status` itself (see `classifyStatus`), computed
     * by `cursorToEntry` and passed through unchanged here. */
    private fun queryEvent(downloadId: Long): DownloadEventPayload? {
        downloadManager.query(DownloadManager.Query().setFilterById(downloadId)).use { cursor ->
            if (!cursor.moveToFirst()) return null
            val entry = cursorToEntry(cursor)
            val reason = if (entry.status == "failed") {
                val idx = cursor.getColumnIndex(DownloadManager.COLUMN_REASON)
                if (idx >= 0) reasonToString(cursor.getInt(idx)) else null
            } else {
                null
            }
            return DownloadEventPayload(
                downloadId = entry.downloadId,
                status = entry.status,
                bytesDownloaded = entry.bytesDownloaded,
                totalBytes = entry.totalBytes,
                reason = reason,
                absolutePath = entry.absolutePath,
            )
        }
    }

    /** Redesign: status is now `classifyStatus`'s result, not the old
     * 4-value `statusToString` — shared by BOTH `listDownloads()` (via this
     * function) and the polling watcher (via `queryEvent`, which also calls
     * this function), so a boot-time `listDownloads()` row is classified
     * exactly as precisely as a live polled event. Closes a gap the
     * original PR #100 review flagged (finding #7): `DownloadEntry` never
     * carried a reason before, so a reattached download had to wait for the
     * first poll tick to show the right UI — now `DownloadEntry` and
     * `DownloadEvent` are symmetric, both always carrying the fully
     * classified status. */
    private fun cursorToEntry(cursor: Cursor): DownloadEntryPayload {
        val id = cursor.getLong(cursor.getColumnIndexOrThrow(DownloadManager.COLUMN_ID))
        val statusCode = cursor.getInt(cursor.getColumnIndexOrThrow(DownloadManager.COLUMN_STATUS))
        val bytesDownloaded =
            cursor.getLong(cursor.getColumnIndexOrThrow(DownloadManager.COLUMN_BYTES_DOWNLOADED_SO_FAR))
        val totalBytes = cursor.getLong(cursor.getColumnIndexOrThrow(DownloadManager.COLUMN_TOTAL_SIZE_BYTES))
        val status = classifyStatus(id, statusCode, cursor)

        val absolutePath = if (status == "complete") {
            val idx = cursor.getColumnIndex(DownloadManager.COLUMN_LOCAL_URI)
            val localUriPath = if (idx >= 0) cursor.getString(idx)?.let { Uri.parse(it).path } else null
            resolveCompletedPath(localUriPath)
        } else {
            null
        }

        return DownloadEntryPayload(
            downloadId = id,
            status = status,
            bytesDownloaded = bytesDownloaded,
            totalBytes = totalBytes,
            absolutePath = absolutePath,
        )
    }

    /**
     * For a "complete" row, `localUriPath` is whatever `setDestinationUri`
     * was given — always our TEMP path (see TEMP_SUFFIX), never the final
     * one. This performs the one-time atomic replace of the final
     * destination with the completed temp file and returns the FINAL
     * absolute path — never the temp one — so every caller (the `onEvent`
     * "complete" message via `queryEvent`, and every `listDownloads()` row,
     * including a row observed complete for the first time after a process
     * restart, when no watcher was running to catch it earlier) sees the
     * real, permanent file location.
     *
     * Idempotent AND safe under concurrent callers (`listDownloads()` racing
     * the polling watcher — both funnel through `cursorToEntry`, so the same
     * row can be resolved from two threads at nearly the same instant): if
     * the move already happened (temp file gone, final file present), this
     * just returns the final path without touching the filesystem again.
     * See the fix round 2 note on the retry fallback below for how a
     * genuine race between two callers is told apart from a real rename
     * failure — this is NOT "call it any number of times, from any number
     * of threads, with no further care", the two branches below matter.
     *
     * `File.renameTo` is used because it maps to POSIX `rename(2)` on the
     * same filesystem, which atomically REPLACES an existing destination —
     * exactly the semantics a re-download onto an already-populated fixed
     * path (Task 6/7's variant re-download) needs: the OLD final file stays
     * fully intact and usable for the entire download, and is swapped for
     * the new one in a single filesystem operation only once the new
     * content is completely on disk. `renameTo` can occasionally fail on
     * some filesystem/OS combinations even for a same-directory rename; the
     * fallback below trades strict atomicity for NOT leaving a
     * fully-downloaded model stuck at a temp path forever — failure of both
     * attempts returns null rather than ever reporting the temp path as if
     * it were the real file.
     *
     * Fix round 2 (PLAUSIBLE finding): `renameTo` returning `false` is
     * ambiguous — it means either "the destination refused the rename" OR
     * "the SOURCE (temp file) no longer exists", and a concurrent caller
     * winning the race is exactly the second case. The original fallback
     * conflated the two: thread A renames temp→final successfully; thread
     * B (already past its own `tempFile.exists()` check before A's rename
     * ran) then calls `renameTo`, which fails because the source is gone —
     * NOT because the destination refused it — but the old code read that
     * as "destination refused, clear it and retry", deleting the final
     * file A had JUST correctly produced. The retry then fails too (temp
     * really is gone), so the download would incorrectly resolve to "no
     * final file" even though A's result was completely correct.
     * Re-checking `tempFile.exists()` before the destructive delete
     * distinguishes the two cases: if the temp file is ALREADY gone by the
     * time we'd retry, some other caller (almost certainly this exact race)
     * already completed the move — trust the existing final file and
     * return it rather than destroying it.
     */
    private fun resolveCompletedPath(localUriPath: String?): String? {
        if (localUriPath == null) return null
        if (!localUriPath.endsWith(TEMP_SUFFIX)) {
            // Not one of ours (shouldn't happen — every startDownload above
            // always targets a temp path) — return as-is defensively rather
            // than mangling an unrecognized path.
            return localUriPath
        }
        val finalPath = localUriPath.removeSuffix(TEMP_SUFFIX)
        val tempFile = File(localUriPath)
        val finalFile = File(finalPath)
        if (tempFile.exists()) {
            var moved = tempFile.renameTo(finalFile)
            if (!moved && finalFile.exists()) {
                if (!tempFile.exists()) {
                    // The source disappeared between our first check and
                    // this renameTo attempt — another caller (a concurrent
                    // listDownloads()/queryEvent() resolving the SAME row)
                    // already won the race and moved it. The final file is
                    // its correct, just-produced result: trust it, do NOT
                    // delete it.
                    return finalPath
                }
                // Genuine same-directory renameTo refusal on some
                // filesystem/OS combination (temp file still there, so this
                // isn't the race above) — clear the destination and retry
                // once.
                finalFile.delete()
                moved = tempFile.renameTo(finalFile)
            }
            if (!moved) return null
        }
        return if (finalFile.exists()) finalPath else null
    }

    /**
     * Resolves DownloadManager's own coarse status/reason into the
     * app-facing status enum: "running" | "queued" | "retrying" |
     * "blocked_metered" | "blocked_no_network" | "blocked_size_cap" |
     * "complete" | "failed". See
     * docs/superpowers/specs/2026-08-05-download-plugin-network-state-redesign-design.md
     * §1-2 for the full rationale.
     *
     * `PAUSED_QUEUED_FOR_WIFI`/`PAUSED_WAITING_TO_RETRY` are checked FIRST
     * because they're DownloadManager's own authoritative signal for a
     * specific, real, documented mechanism (a size-over-mobile cap, and a
     * transient-error backoff respectively) — no need or ability to
     * second-guess those with our own network check. The network-derived
     * branches only apply to the remaining, otherwise-unexplained
     * pending/paused cases — exactly the gap the original PR #100 got
     * wrong (treating PAUSED_QUEUED_FOR_WIFI as if it covered the general
     * "this request disallows metered" case too, which it never did).
     */
    private fun classifyStatus(downloadId: Long, statusCode: Int, cursor: Cursor): String = when (statusCode) {
        DownloadManager.STATUS_RUNNING -> "running"
        DownloadManager.STATUS_SUCCESSFUL -> "complete"
        DownloadManager.STATUS_FAILED -> "failed"
        DownloadManager.STATUS_PENDING, DownloadManager.STATUS_PAUSED -> {
            val nativeReason = if (statusCode == DownloadManager.STATUS_PAUSED) {
                val idx = cursor.getColumnIndex(DownloadManager.COLUMN_REASON)
                if (idx >= 0) cursor.getInt(idx) else null
            } else {
                null
            }
            when {
                nativeReason == DownloadManager.PAUSED_QUEUED_FOR_WIFI -> "blocked_size_cap"
                nativeReason == DownloadManager.PAUSED_WAITING_TO_RETRY -> "retrying"
                else -> {
                    // requestStore default false: matches startDownload's
                    // own real default (args.allowMetered ?: false) — the
                    // safe assumption when persisted metadata is somehow
                    // missing, rather than silently hiding a real block.
                    val requestAllowsMetered = requestStore.get(downloadId)?.allowMetered ?: false
                    when (currentMeteredAvailability()) {
                        MeteredAvailability.NO_NETWORK -> "blocked_no_network"
                        MeteredAvailability.METERED_ONLY -> if (requestAllowsMetered) "queued" else "blocked_metered"
                        MeteredAvailability.UNMETERED_AVAILABLE -> "queued"
                    }
                }
            }
        }
        else -> "failed"
    }

    private enum class MeteredAvailability { UNMETERED_AVAILABLE, METERED_ONLY, NO_NETWORK }

    /** A plain synchronous read inside the existing 200ms poll loop (called
     * from `classifyStatus`, itself called from `cursorToEntry`) — not a
     * registered `NetworkCallback`. The poll loop already exists at this
     * cadence for DownloadManager itself; a callback would add a second
     * lifecycle to manage (register/unregister, thread-safety between the
     * callback and the polling coroutine) for a case where at most one or
     * two downloads are ever being watched at once. */
    private fun currentMeteredAvailability(): MeteredAvailability {
        val cm = ctx.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
        val network = cm.activeNetwork ?: return MeteredAvailability.NO_NETWORK
        val caps = cm.getNetworkCapabilities(network) ?: return MeteredAvailability.NO_NETWORK
        if (!caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)) {
            return MeteredAvailability.NO_NETWORK
        }
        return if (caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)) {
            MeteredAvailability.UNMETERED_AVAILABLE
        } else {
            MeteredAvailability.METERED_ONLY
        }
    }

    /** Redesign: only ever called for a genuinely `"failed"` row now (see
     * `queryEvent`) — trimmed to the ERROR_* mappings only. The PAUSED_*
     * constants this used to also map are now read as raw ints directly in
     * `classifyStatus`, compared against `DownloadManager.PAUSED_QUEUED_FOR_WIFI`/
     * `PAUSED_WAITING_TO_RETRY`, and turned into one of the new app-facing
     * status values instead of a passthrough reason string. */
    private fun reasonToString(reason: Int): String = when (reason) {
        DownloadManager.ERROR_CANNOT_RESUME -> "ERROR_CANNOT_RESUME"
        DownloadManager.ERROR_DEVICE_NOT_FOUND -> "ERROR_DEVICE_NOT_FOUND"
        DownloadManager.ERROR_FILE_ALREADY_EXISTS -> "ERROR_FILE_ALREADY_EXISTS"
        DownloadManager.ERROR_FILE_ERROR -> "ERROR_FILE_ERROR"
        DownloadManager.ERROR_HTTP_DATA_ERROR -> "ERROR_HTTP_DATA_ERROR"
        DownloadManager.ERROR_INSUFFICIENT_SPACE -> "ERROR_INSUFFICIENT_SPACE"
        DownloadManager.ERROR_TOO_MANY_REDIRECTS -> "ERROR_TOO_MANY_REDIRECTS"
        DownloadManager.ERROR_UNHANDLED_HTTP_CODE -> "ERROR_UNHANDLED_HTTP_CODE"
        DownloadManager.ERROR_UNKNOWN -> "ERROR_UNKNOWN"
        else -> "UNKNOWN"
    }
}
```

- [ ] **Step 2: Verify it compiles**

The Android SDK/NDK toolchain is very likely not installed in this environment. Per AGENTS.md's "Toolchain missing? Install it — don't report BLOCKED": run

```bash
npm install
bash scripts/setup-android-env.sh
source scripts/android-env.sh
npm run android:init
npm run test:android:build
```

Expected: succeeds (compiles the Kotlin, links Gradle resources). This is the ~10 minute check available without an emulator — it catches Kotlin syntax errors, unresolved references, and signature mismatches, which is everything Step 1's correctness can be verified against at this stage (Task 2 hasn't updated the Rust/guest-js side yet, so nothing can exercise this command end-to-end).

If `scripts/setup-android-env.sh` was already run earlier in this environment (check for `$ANDROID_HOME`/`$NDK_HOME` already set and populated), skip straight to `source scripts/android-env.sh && npm run test:android:build`.

- [ ] **Step 3: Commit**

```bash
git add src-tauri/plugins/tauri-plugin-file-downloader/android/src/main/java/app/pidroid/plugins/downloader/DownloaderPlugin.kt
git commit -m "feat(file-downloader): classify pending/paused downloads via ConnectivityManager, persist request metadata, add forceResume"
```

---

### Task 2: Rust wire types + guest-js

**Files:**
- Modify: `src-tauri/plugins/tauri-plugin-file-downloader/src/models.rs`
- Modify: `src-tauri/plugins/tauri-plugin-file-downloader/src/lib.rs`
- Modify: `src-tauri/plugins/tauri-plugin-file-downloader/src/mobile.rs`
- Modify: `src-tauri/plugins/tauri-plugin-file-downloader/src/desktop.rs`
- Modify: `src-tauri/plugins/tauri-plugin-file-downloader/guest-js/index.ts`

**Interfaces:**
- Consumes: Task 1's `forceResume` Kotlin command name (`"forceResume"`) and args shape (`downloadId: Long`, `onEvent: Channel`), resolving `{downloadId: Long}`.
- Produces: guest-js `forceResume(downloadId: number, onEvent: (e: DownloadEvent) => void): Promise<{downloadId: number}>` and the updated `DownloadEvent`/`DownloadEntry` `status` union type, both consumed by Task 3.

- [ ] **Step 1: Update `models.rs`'s status doc comment**

In `src-tauri/plugins/tauri-plugin-file-downloader/src/models.rs`, change:

```rust
// Before:
    pub status: String, // "running" | "paused" | "complete" | "failed"
// After:
    pub status: String, // "running" | "queued" | "retrying" | "blocked_metered" | "blocked_no_network" | "blocked_size_cap" | "complete" | "failed"
```

(This is the only change in `models.rs` — `status` stays a plain `String` on the wire, unchanged serde derives, `reason`/`absolute_path` fields unchanged.)

- [ ] **Step 2: Add the `force_resume` Tauri command in `lib.rs`**

In `src-tauri/plugins/tauri-plugin-file-downloader/src/lib.rs`, add after the existing `watch_download` command (before `list_downloads`):

```rust
#[tauri::command]
async fn force_resume<R: Runtime>(
    app: AppHandle<R>,
    download_id: i64,
    on_event: Channel<DownloadEvent>,
) -> std::result::Result<StartDownloadResponse, String> {
    app.file_downloader()
        .force_resume(download_id, on_event)
        .map_err(Into::into)
}
```

Add `force_resume` to the `generate_handler!` list in `init()`:

```rust
// Before:
        .invoke_handler(tauri::generate_handler![
            start_download,
            watch_download,
            list_downloads,
            cancel_download,
            remove_download,
            sha256,
            get_downloads_root,
        ])
// After:
        .invoke_handler(tauri::generate_handler![
            start_download,
            watch_download,
            force_resume,
            list_downloads,
            cancel_download,
            remove_download,
            sha256,
            get_downloads_root,
        ])
```

- [ ] **Step 3: Add `force_resume` to `mobile.rs`**

In `src-tauri/plugins/tauri-plugin-file-downloader/src/mobile.rs`, add after `watch_download`'s existing `DownloadIdArgs`/before `FileDownloader`'s impl block, a new args struct:

```rust
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ForceResumeArgs {
    download_id: i64,
    on_event: Channel<DownloadEvent>,
}
```

And inside `impl<R: Runtime> FileDownloader<R>`, add after `watch_download`:

```rust
    pub fn force_resume(&self, download_id: i64, on_event: Channel<DownloadEvent>) -> Result<StartDownloadResponse> {
        self.0
            .run_mobile_plugin("forceResume", ForceResumeArgs { download_id, on_event })
            .map_err(Into::into)
    }
```

- [ ] **Step 4: Add the desktop stub in `desktop.rs`**

In `src-tauri/plugins/tauri-plugin-file-downloader/src/desktop.rs`, add inside `impl<R: Runtime> FileDownloader<R>`, after `watch_download`:

```rust
    pub fn force_resume(&self, _download_id: i64, _on_event: Channel<DownloadEvent>) -> Result<StartDownloadResponse> {
        Err(Error::Message(UNSUPPORTED_PLATFORM.into()))
    }
```

- [ ] **Step 5: Update guest-js**

In `src-tauri/plugins/tauri-plugin-file-downloader/guest-js/index.ts`, change the `DownloadEvent` interface's `status` field:

```ts
// Before:
export interface DownloadEvent {
  downloadId: number;
  status: "running" | "paused" | "complete" | "failed";
  bytesDownloaded: number;
  totalBytes: number;
  reason?: string;
  absolutePath?: string;
}
// After:
export interface DownloadEvent {
  downloadId: number;
  status: "running" | "queued" | "retrying" | "blocked_metered" | "blocked_no_network" | "blocked_size_cap" | "complete" | "failed";
  bytesDownloaded: number;
  totalBytes: number;
  /** Only ever populated when `status === "failed"` — every pause/block
   * distinction is now a first-class `status` value instead (see
   * DownloaderPlugin.kt's `classifyStatus`). */
  reason?: string;
  absolutePath?: string;
}
```

Add, after the existing `watchDownload` function:

```ts
export async function forceResume(
  downloadId: number,
  onEvent: (e: DownloadEvent) => void,
): Promise<{ downloadId: number }> {
  const channel = new Channel<DownloadEvent>();
  channel.onmessage = onEvent;
  return invoke("plugin:file-downloader|force_resume", { downloadId, onEvent: channel });
}
```

- [ ] **Step 6: Verify it compiles**

```bash
source scripts/android-env.sh   # if not already sourced this session
cargo check --manifest-path src-tauri/plugins/tauri-plugin-file-downloader/Cargo.toml
cargo check --manifest-path src-tauri/plugins/tauri-plugin-file-downloader/Cargo.toml --target aarch64-linux-android
```

Expected: both succeed. The plain host check exercises `desktop.rs`; the `aarch64-linux-android` target check exercises `mobile.rs` (behind `#[cfg(mobile)]`, which a host-target check skips entirely per AGENTS.md's note on this exact pattern). Then:

```bash
npx tsc --noEmit
```

Expected: clean — `guest-js/index.ts` isn't consumed by any TS code yet in this task (Task 3 does that), but this confirms the file itself type-checks in isolation.

- [ ] **Step 7: Commit**

```bash
git add src-tauri/plugins/tauri-plugin-file-downloader/src/models.rs src-tauri/plugins/tauri-plugin-file-downloader/src/lib.rs src-tauri/plugins/tauri-plugin-file-downloader/src/mobile.rs src-tauri/plugins/tauri-plugin-file-downloader/src/desktop.rs src-tauri/plugins/tauri-plugin-file-downloader/guest-js/index.ts
git commit -m "feat(file-downloader): add force_resume command, update status wire type"
```

---

### Task 3: React UI — `LocalModelSection.tsx` + unit tests

**Files:**
- Modify: `src/ui/LocalModelSection.tsx`
- Modify: `tests/local-model-force-cellular.test.tsx` (full-file replacement — every test in this file currently asserts on the old `reason`/`allowMetered` shape and must be rewritten against the new `downloadState` enum)

**Interfaces:**
- Consumes: `forceResume` from `@pidroid/plugin-file-downloader` (Task 2), `DownloadEvent.status` now one of the 8 values from Global Constraints.
- Produces: `EntryRuntimeState`'s `"downloading"` variant carries `downloadState` instead of `reason`/`allowMetered`. `handleForceResume(entry, preferred)` replaces `handleForceCellular`. Consumed by Task 4 (E2E tests drive this same UI).

- [ ] **Step 1: Update imports**

In `src/ui/LocalModelSection.tsx`, change the `@pidroid/plugin-file-downloader` import (around line 52-62):

```ts
// Before:
import {
  startDownload,
  watchDownload,
  listDownloads,
  cancelDownload,
  removeDownload,
  sha256,
  getDownloadsRoot,
  type DownloadEntry,
  type DownloadEvent,
} from "@pidroid/plugin-file-downloader";
// After:
import {
  startDownload,
  watchDownload,
  listDownloads,
  cancelDownload,
  removeDownload,
  forceResume,
  sha256,
  getDownloadsRoot,
  type DownloadEntry,
  type DownloadEvent,
} from "@pidroid/plugin-file-downloader";
```

- [ ] **Step 2: Update `EntryRuntimeState` and remove the `PAUSED_QUEUED_FOR_WIFI` constant**

Around line 130-149:

```ts
// Before:
type EntryRuntimeState =
  | { status: "idle"; notice?: string }
  | { status: "downloading"; downloadId: number; bytesDownloaded: number; totalBytes: number; reason?: string; allowMetered?: boolean; notice?: string }
  | { status: "verifying"; downloadId: number; notice?: string }
  | { status: "ready"; downloadId: number; absolutePath: string; notice?: string };

const IDLE_STATE: EntryRuntimeState = { status: "idle" };

/** Placeholder downloadId used for the brief instant between "Download"
 * being clicked and `startDownload`'s promise resolving with the real id. A
 * wire `DownloadEvent` can legitimately arrive first (it carries its own
 * real `downloadId`), in which case the resolved-promise handler must NOT
 * clobber that already-more-current state — see `startEntryDownload`. */
const PENDING_DOWNLOAD_ID = -1;

/** The one DownloadManager pause reason (Kotlin's `reasonToString()`) this
 * feature acts on — Android queued the request because only a metered
 * connection is currently available. Exported so the unit test asserts
 * against the same literal instead of a second hand-typed copy. */
export const PAUSED_QUEUED_FOR_WIFI = "PAUSED_QUEUED_FOR_WIFI";
// After:
/** The in-progress sub-states a "downloading" row can be in — everything
 * but "running"/"queued" is DownloaderPlugin.kt's own classification (see
 * its `classifyStatus` doc comment), not something this component
 * interprets itself. */
type DownloadingSubState = "running" | "queued" | "retrying" | "blocked_metered" | "blocked_no_network" | "blocked_size_cap";

type EntryRuntimeState =
  | { status: "idle"; notice?: string }
  | { status: "downloading"; downloadId: number; downloadState: DownloadingSubState; bytesDownloaded: number; totalBytes: number; notice?: string }
  | { status: "verifying"; downloadId: number; notice?: string }
  | { status: "ready"; downloadId: number; absolutePath: string; notice?: string };

const IDLE_STATE: EntryRuntimeState = { status: "idle" };

/** Placeholder downloadId used for the brief instant between "Download"
 * being clicked and `startDownload`'s promise resolving with the real id. A
 * wire `DownloadEvent` can legitimately arrive first (it carries its own
 * real `downloadId`), in which case the resolved-promise handler must NOT
 * clobber that already-more-current state — see `startEntryDownload`. */
const PENDING_DOWNLOAD_ID = -1;
```

- [ ] **Step 3: Rewrite `handleDownloadEvent`**

Around line 630-688, replace the `allowMetered`-threading doc comment and the `"running"`/`"paused"` branch:

```ts
// Before:
  /** Shared handler for both `startDownload`'s onEvent callback and a
   * re-attached `watchDownload`'s onEvent callback — same wire shape either
   * way (`DownloadEvent`). `preferred` is the artifact this particular
   * download was started for (see `verifyDownloadedFile`'s doc comment).
   *
   * `previousReadyState` (fix round 1, Task 7 review): passed only by
   * `redownloadEntry` — the "ready" state (old `downloadId`/`absolutePath`)
   * being replaced. The file-downloader plugin never touches the fixed
   * destination until DownloadManager itself reports the transfer complete
   * (DownloaderPlugin.kt's TEMP_SUFFIX scheme), so a "failed" event here
   * means the OLD file is STILL fully intact and usable — reverting to
   * `previousReadyState` (instead of a bare "idle") keeps the UI honest
   * about that. Undefined for a fresh download or a reattached in-flight
   * download found at boot (no known prior ready state to revert to in
   * either case) — those keep the original idle-on-failure behavior.
   *
   * `allowMetered` (whole-branch review fix): whether THIS download was
   * itself started with `allowMetered: true` (e.g. via `handleForceCellular`)
   * — carried through so the render can tell "paused for Wi-Fi, never tried
   * metered" apart from "paused for Wi-Fi despite metered being allowed" (a
   * real device/carrier data cap, `getMaxBytesOverMobile()`, can re-pause
   * with the identical reason even with metered allowed). Defaults to
   * `false` — the boot-time reattach path has no record of what the
   * original request was started with, so a reattached download is
   * conservatively treated as "haven't tried metered yet". */
  function handleDownloadEvent(
    entry: PinnedModelEntry,
    preferred: ResolvedArtifact,
    event: DownloadEvent,
    previousReadyState?: Extract<EntryRuntimeState, { status: "ready" }>,
    allowMetered: boolean = false,
  ): void {
    const key = slotKey(entry.id, preferred.soc);
    if (event.status === "running" || event.status === "paused") {
      setEntryStates((prev) => ({
        ...prev,
        [key]: {
          status: "downloading",
          downloadId: event.downloadId,
          bytesDownloaded: event.bytesDownloaded,
          totalBytes: event.totalBytes,
          reason: event.reason,
          allowMetered,
        },
      }));
    } else if (event.status === "complete") {
// After:
  /** Shared handler for both `startDownload`'s onEvent callback and a
   * re-attached `watchDownload`'s onEvent callback — same wire shape either
   * way (`DownloadEvent`). `preferred` is the artifact this particular
   * download was started for (see `verifyDownloadedFile`'s doc comment).
   *
   * `previousReadyState` (fix round 1, Task 7 review): passed only by
   * `redownloadEntry` — the "ready" state (old `downloadId`/`absolutePath`)
   * being replaced. The file-downloader plugin never touches the fixed
   * destination until DownloadManager itself reports the transfer complete
   * (DownloaderPlugin.kt's TEMP_SUFFIX scheme), so a "failed" event here
   * means the OLD file is STILL fully intact and usable — reverting to
   * `previousReadyState` (instead of a bare "idle") keeps the UI honest
   * about that. Undefined for a fresh download or a reattached in-flight
   * download found at boot (no known prior ready state to revert to in
   * either case) — those keep the original idle-on-failure behavior.
   *
   * Every non-terminal `event.status` value (`"running"`, `"queued"`,
   * `"retrying"`, `"blocked_metered"`, `"blocked_no_network"`,
   * `"blocked_size_cap"`) maps straight into `downloadState` — the plugin
   * has already done all the classification (see DownloaderPlugin.kt's
   * `classifyStatus`), this component just renders it. */
  function handleDownloadEvent(
    entry: PinnedModelEntry,
    preferred: ResolvedArtifact,
    event: DownloadEvent,
    previousReadyState?: Extract<EntryRuntimeState, { status: "ready" }>,
  ): void {
    const key = slotKey(entry.id, preferred.soc);
    if (event.status !== "complete" && event.status !== "failed") {
      setEntryStates((prev) => ({
        ...prev,
        [key]: {
          status: "downloading",
          downloadId: event.downloadId,
          downloadState: event.status,
          bytesDownloaded: event.bytesDownloaded,
          totalBytes: event.totalBytes,
        },
      }));
    } else if (event.status === "complete") {
```

(The `"complete"`/`"failed"` branches below this point are unchanged — leave them exactly as they are.)

- [ ] **Step 4: Update the boot-time reattach condition**

Around line 796, in the mount effect's `boot()` function:

```ts
// Before:
            } else if (row.status === "running" || row.status === "paused") {
              nextStates[key] = { status: "downloading", downloadId: row.downloadId, bytesDownloaded: row.bytesDownloaded, totalBytes: row.totalBytes };
// After:
            } else if (row.status !== "complete" && row.status !== "failed") {
              nextStates[key] = { status: "downloading", downloadId: row.downloadId, downloadState: row.status, bytesDownloaded: row.bytesDownloaded, totalBytes: row.totalBytes };
```

- [ ] **Step 5: Simplify `startEntryDownload`'s signature**

Around line 968-1004, remove the `allowMetered` parameter (no longer needed — `forceResume`, not a re-called `startEntryDownload`, is what handles the force-metered case now) and the pending-state's now-removed field:

```ts
// Before:
  async function startEntryDownload(
    entry: PinnedModelEntry,
    preferred: ResolvedArtifact,
    previousReadyState?: Extract<EntryRuntimeState, { status: "ready" }>,
    allowMetered: boolean = false,
  ): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    setEntryStates((prev) => ({
      ...prev,
      [key]: { status: "downloading", downloadId: PENDING_DOWNLOAD_ID, bytesDownloaded: 0, totalBytes: preferred.sizeBytes, allowMetered },
    }));
    try {
      const headers = entry.requiresHfToken && hfToken ? { Authorization: `Bearer ${hfToken}` } : undefined;
      const { downloadId } = await startDownload(
        {
          url: preferred.url,
          relativePath: modelRelativePath(entry, preferred.soc),
          headers,
          allowMetered,
          title: entry.name,
          description: "Downloading model…",
        },
        (event) => handleDownloadEvent(entry, preferred, event, previousReadyState, allowMetered),
      );
// After:
  async function startEntryDownload(
    entry: PinnedModelEntry,
    preferred: ResolvedArtifact,
    previousReadyState?: Extract<EntryRuntimeState, { status: "ready" }>,
  ): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    setEntryStates((prev) => ({
      ...prev,
      [key]: { status: "downloading", downloadId: PENDING_DOWNLOAD_ID, downloadState: "running", bytesDownloaded: 0, totalBytes: preferred.sizeBytes },
    }));
    try {
      const headers = entry.requiresHfToken && hfToken ? { Authorization: `Bearer ${hfToken}` } : undefined;
      const { downloadId } = await startDownload(
        {
          url: preferred.url,
          relativePath: modelRelativePath(entry, preferred.soc),
          headers,
          title: entry.name,
          description: "Downloading model…",
        },
        (event) => handleDownloadEvent(entry, preferred, event, previousReadyState),
      );
```

(The `allowMetered` request field is simply omitted now — Kotlin's `StartDownloadArgs.allowMetered` is already `Boolean?` defaulting to `false` server-side, matching the pre-PR#100 behavior for a fresh download. `redownloadEntry`'s call site, `startEntryDownload(entry, preferred, current)`, is unaffected — it already only passed 3 args.)

- [ ] **Step 6: Replace `handleForceCellular` with `handleForceResume`**

Around line 1134-1176, replace the entire function (and its doc comment):

```ts
// Before:
  /** Cancels a download currently paused waiting for Wi-Fi and immediately
   * restarts the same slot with `allowMetered: true`. DownloadManager has no
   * API to change an already-enqueued request's network constraint, so
   * cancel-then-restart is the only way to "allow metered" for a request
   * that's already paused.
   *
   * Whole-branch review fix: this DOES discard any bytes already
   * downloaded — `DownloadManager.remove()` deletes the temp file (see
   * `DownloaderPlugin.kt`'s `removeById`), and `PAUSED_QUEUED_FOR_WIFI`
   * fires on ANY resume attempt, not just at enqueue time, so a download
   * that dropped from Wi-Fi to cellular mid-transfer pauses with this
   * exact reason too. The render below warns the user before they click
   * when `bytesDownloaded > 0`. A cancel failure keeps the row in its
   * current "downloading" state with a notice — same failure posture as
   * `handleCancel` — rather than silently dropping to idle or attempting
   * the restart against a possibly-still-live download. The `reason`
   * check below is a defensive match for the render's own gate (redundant
   * today since the button only renders under that exact condition), so
   * this function's contract holds even if a future caller invokes it
   * without going through the render gate. */
  async function handleForceCellular(entry: PinnedModelEntry, preferred: ResolvedArtifact): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    const current = entryStates[key];
    if (
      !current ||
      current.status !== "downloading" ||
      current.reason !== PAUSED_QUEUED_FOR_WIFI ||
      current.downloadId === PENDING_DOWNLOAD_ID
    ) {
      return;
    }
    try {
      await cancelDownload(current.downloadId);
    } catch (err) {
      setEntryStates((prev) => ({
        ...prev,
        [key]: { ...current, notice: `Couldn't switch to cellular: ${err instanceof Error ? err.message : String(err)}` },
      }));
      return;
    }
    clearActiveDownloadId(entry.id, preferred.soc);
    await startEntryDownload(entry, preferred, undefined, true);
  }
// After:
  /** Forces a stuck download to resume right now — used for BOTH
   * `blocked_metered` (needs cellular permission) and `retrying` (just
   * skip DownloadManager's own backoff wait); the plugin's `forceResume`
   * command decides internally which one applies, this component doesn't
   * need to know. This DOES discard any bytes already downloaded — the
   * plugin has no way to resume an existing partial file once it has to
   * cancel and recreate the request (see DownloaderPlugin.kt's
   * `forceResume` doc comment) — the render below warns the user before
   * they click when `bytesDownloaded > 0`. A failure keeps the row in its
   * current "downloading" state with a notice, same posture as
   * `handleCancel`, rather than silently dropping to idle. The
   * `downloadState` check below is a defensive match for the render's own
   * gate (redundant today since the button only renders under those exact
   * conditions), so this function's contract holds even if a future caller
   * invokes it without going through the render gate. */
  async function handleForceResume(entry: PinnedModelEntry, preferred: ResolvedArtifact): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    const current = entryStates[key];
    if (
      !current ||
      current.status !== "downloading" ||
      (current.downloadState !== "blocked_metered" && current.downloadState !== "retrying") ||
      current.downloadId === PENDING_DOWNLOAD_ID
    ) {
      return;
    }
    try {
      const { downloadId } = await forceResume(current.downloadId, (event) => handleDownloadEvent(entry, preferred, event));
      writeActiveDownloadId(entry.id, preferred.soc, downloadId);
    } catch (err) {
      setEntryStates((prev) => ({
        ...prev,
        [key]: { ...current, notice: `Couldn't restart the download: ${err instanceof Error ? err.message : String(err)}` },
      }));
    }
  }
```

- [ ] **Step 7: Update the render block**

Around line 1377-1409, replace the `state.reason === PAUSED_QUEUED_FOR_WIFI` blocks:

```tsx
// Before:
                  {state.status === "downloading" && (
                    <>
                      <progress data-testid={`local-model-progress-${testIdSuffix}`} value={state.bytesDownloaded} max={state.totalBytes || 1} />
                      <span className="settings-hint">
                        {formatBytes(state.bytesDownloaded)} / {formatBytes(state.totalBytes)}
                      </span>
                      {state.reason === PAUSED_QUEUED_FOR_WIFI && !state.allowMetered && (
                        <>
                          <span className="settings-hint" data-testid={`local-model-wifi-wait-${testIdSuffix}`}>
                            Waiting for Wi-Fi
                            {state.bytesDownloaded > 0 && " — switching to cellular restarts this download from the beginning"}
                          </span>
                          <button
                            type="button"
                            data-testid={`local-model-force-cellular-${testIdSuffix}`}
                            onClick={() => void handleForceCellular(entry, slot)}
                          >
                            Download over cellular data anyway
                          </button>
                        </>
                      )}
                      {state.reason === PAUSED_QUEUED_FOR_WIFI && state.allowMetered && (
                        <span className="settings-hint" data-testid={`local-model-cellular-blocked-${testIdSuffix}`}>
                          Your device or carrier won't allow a download this large over cellular
                        </span>
                      )}
                      {state.downloadId !== PENDING_DOWNLOAD_ID && (
                        <button type="button" data-testid={`local-model-cancel-${testIdSuffix}`} onClick={() => void handleCancel(entry, slot)}>
                          Cancel
                        </button>
                      )}
                    </>
                  )}
// After:
                  {state.status === "downloading" && (
                    <>
                      <progress data-testid={`local-model-progress-${testIdSuffix}`} value={state.bytesDownloaded} max={state.totalBytes || 1} />
                      <span className="settings-hint">
                        {formatBytes(state.bytesDownloaded)} / {formatBytes(state.totalBytes)}
                      </span>
                      {state.downloadState === "blocked_metered" && (
                        <>
                          <span className="settings-hint" data-testid={`local-model-wifi-wait-${testIdSuffix}`}>
                            Waiting for Wi-Fi
                            {state.bytesDownloaded > 0 && " — restarting over cellular begins the download again from the start"}
                          </span>
                          <button
                            type="button"
                            data-testid={`local-model-force-cellular-${testIdSuffix}`}
                            onClick={() => void handleForceResume(entry, slot)}
                          >
                            Download over cellular data anyway
                          </button>
                        </>
                      )}
                      {state.downloadState === "retrying" && (
                        <>
                          <span className="settings-hint" data-testid={`local-model-retrying-${testIdSuffix}`}>
                            Having trouble downloading
                            {state.bytesDownloaded > 0 && " — restarting begins the download again from the start"}
                          </span>
                          <button
                            type="button"
                            data-testid={`local-model-retry-now-${testIdSuffix}`}
                            onClick={() => void handleForceResume(entry, slot)}
                          >
                            Restart now
                          </button>
                        </>
                      )}
                      {state.downloadState === "blocked_no_network" && (
                        <span className="settings-hint" data-testid={`local-model-no-network-${testIdSuffix}`}>
                          No internet connection
                        </span>
                      )}
                      {state.downloadState === "blocked_size_cap" && (
                        <span className="settings-hint" data-testid={`local-model-cellular-blocked-${testIdSuffix}`}>
                          Your device or carrier won't allow a download this large over cellular
                        </span>
                      )}
                      {state.downloadId !== PENDING_DOWNLOAD_ID && (
                        <button type="button" data-testid={`local-model-cancel-${testIdSuffix}`} onClick={() => void handleCancel(entry, slot)}>
                          Cancel
                        </button>
                      )}
                    </>
                  )}
```

- [ ] **Step 8: Write the failing/rewritten unit tests**

Replace the entire content of `tests/local-model-force-cellular.test.tsx` with:

```tsx
// @vitest-environment jsdom
/**
 * Per-download force-resume: DownloaderPlugin.kt classifies every
 * pending/paused download itself (ConnectivityManager + DownloadManager's
 * own genuine PAUSED_QUEUED_FOR_WIFI/PAUSED_WAITING_TO_RETRY reasons) and
 * reports one of a small set of high-level statuses — this component only
 * ever switches on that value, never a raw reason string or network
 * capability. See
 * docs/superpowers/specs/2026-08-05-download-plugin-network-state-redesign-design.md.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, waitFor, cleanup } from "@testing-library/react";
import { LocalModelSection } from "../src/ui/LocalModelSection";
import { LOCAL_MODEL_CATALOG, isPinned } from "../src/local-llm/catalog";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockRejectedValue(new Error("UNSUPPORTED_PLATFORM: test")),
  Channel: class {},
}));

let downloadEventHandler: ((event: Record<string, unknown>) => void) | undefined;
const startDownloadMock = vi.fn().mockImplementation((_opts: unknown, onEvent: (event: Record<string, unknown>) => void) => {
  downloadEventHandler = onEvent;
  return Promise.resolve({ downloadId: 1 });
});
const forceResumeMock = vi.fn().mockImplementation((_downloadId: number, onEvent: (event: Record<string, unknown>) => void) => {
  downloadEventHandler = onEvent;
  return Promise.resolve({ downloadId: 2 });
});

vi.mock("@pidroid/plugin-file-downloader", () => ({
  getDownloadsRoot: vi.fn().mockResolvedValue({ path: "/downloads" }),
  listDownloads: vi.fn().mockResolvedValue([]),
  startDownload: (...args: unknown[]) => startDownloadMock(...args),
  watchDownload: vi.fn(),
  cancelDownload: vi.fn().mockResolvedValue(undefined),
  removeDownload: vi.fn().mockResolvedValue(undefined),
  forceResume: (...args: unknown[]) => forceResumeMock(...args),
  sha256: vi.fn(),
}));

vi.mock("@pidroid/plugin-local-llm", () => ({
  status: vi.fn().mockResolvedValue({ loaded: false }),
  unloadModel: vi.fn().mockResolvedValue(undefined),
  getDeviceSoc: vi
    .fn()
    .mockResolvedValue({ socManufacturer: null, socModel: null, hardware: null, board: null }),
}));

vi.mock("../src/lib/auth", () => ({
  getCredential: vi.fn().mockResolvedValue(null),
  setCredential: vi.fn().mockResolvedValue(undefined),
  removeCredential: vi.fn().mockResolvedValue(undefined),
}));

beforeEach(() => {
  cleanup();
  localStorage.clear();
  startDownloadMock.mockClear();
  forceResumeMock.mockClear();
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  downloadEventHandler = undefined;
});

const FIRST_PINNED = LOCAL_MODEL_CATALOG.find(isPinned)!;
const TEST_ID_SUFFIX = `${FIRST_PINNED.id}-portable`;

async function startDownloadAndGetHandler(): Promise<void> {
  render(<LocalModelSection />);
  const downloadBtn = await screen.findByTestId(`local-model-download-${TEST_ID_SUFFIX}`);
  fireEvent.click(downloadBtn);
  await waitFor(() => expect(downloadEventHandler).toBeDefined());
}

describe("LocalModelSection — force-resume", () => {
  it("shows a Wi-Fi-wait hint and override button for blocked_metered", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "blocked_metered", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });

    await waitFor(() => {
      expect(screen.getByTestId(`local-model-wifi-wait-${TEST_ID_SUFFIX}`)).toBeTruthy();
      expect(screen.getByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeTruthy();
    });
  });

  it("shows a retrying hint and restart button for retrying", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "retrying", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });

    await waitFor(() => {
      expect(screen.getByTestId(`local-model-retrying-${TEST_ID_SUFFIX}`)).toBeTruthy();
      expect(screen.getByTestId(`local-model-retry-now-${TEST_ID_SUFFIX}`)).toBeTruthy();
    });
  });

  it("shows a no-network message with no button for blocked_no_network", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "blocked_no_network", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });

    await waitFor(() => expect(screen.getByTestId(`local-model-no-network-${TEST_ID_SUFFIX}`)).toBeTruthy());
    expect(screen.queryByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeNull();
    expect(screen.queryByTestId(`local-model-retry-now-${TEST_ID_SUFFIX}`)).toBeNull();
  });

  it("shows a size-cap message with no button for blocked_size_cap", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "blocked_size_cap", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });

    await waitFor(() => expect(screen.getByTestId(`local-model-cellular-blocked-${TEST_ID_SUFFIX}`)).toBeTruthy());
    expect(screen.queryByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeNull();
  });

  it("does not show any override for plain queued/running", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "queued", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });

    await waitFor(() => expect(screen.getByTestId(`local-model-progress-${TEST_ID_SUFFIX}`)).toBeTruthy());
    expect(screen.queryByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeNull();
    expect(screen.queryByTestId(`local-model-retry-now-${TEST_ID_SUFFIX}`)).toBeNull();
  });

  it("clears the hint once the download resumes running", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "blocked_metered", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });
    await waitFor(() => expect(screen.getByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeTruthy());

    downloadEventHandler!({ downloadId: 1, status: "running", bytesDownloaded: 1000, totalBytes: FIRST_PINNED.sizeBytes });

    await waitFor(() => expect(screen.queryByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeNull());
  });

  it("clicking the override calls forceResume, not cancelDownload/startDownload again", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "blocked_metered", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });
    const overrideBtn = await screen.findByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`);

    fireEvent.click(overrideBtn);

    await waitFor(() => expect(forceResumeMock).toHaveBeenCalledTimes(1));
    expect(forceResumeMock.mock.calls[0][0]).toBe(1);
    expect(startDownloadMock).toHaveBeenCalledTimes(1); // only the original start — no restart-via-startDownload anymore
  });

  it("clicking restart-now for retrying also calls forceResume", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "retrying", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });
    const retryBtn = await screen.findByTestId(`local-model-retry-now-${TEST_ID_SUFFIX}`);

    fireEvent.click(retryBtn);

    await waitFor(() => expect(forceResumeMock).toHaveBeenCalledTimes(1));
    expect(forceResumeMock.mock.calls[0][0]).toBe(1);
  });

  it("warns that progress will be lost when blocked_metered arrives with bytes already downloaded", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "running", bytesDownloaded: Math.floor(FIRST_PINNED.sizeBytes / 2), totalBytes: FIRST_PINNED.sizeBytes });
    downloadEventHandler!({ downloadId: 1, status: "blocked_metered", bytesDownloaded: Math.floor(FIRST_PINNED.sizeBytes / 2), totalBytes: FIRST_PINNED.sizeBytes });

    await waitFor(() => {
      expect(screen.getByTestId(`local-model-wifi-wait-${TEST_ID_SUFFIX}`).textContent).toContain("begins the download again from the start");
    });
  });

  it("does not show the data-loss caveat when blocked_metered arrives at 0 bytes", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "blocked_metered", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });

    await waitFor(() => expect(screen.getByTestId(`local-model-wifi-wait-${TEST_ID_SUFFIX}`)).toBeTruthy());
    expect(screen.getByTestId(`local-model-wifi-wait-${TEST_ID_SUFFIX}`).textContent).not.toContain("begins the download again from the start");
  });

  it("a forceResume rejection shows a notice and leaves the row in place", async () => {
    await startDownloadAndGetHandler();
    forceResumeMock.mockRejectedValueOnce(new Error("no persisted request metadata"));

    downloadEventHandler!({ downloadId: 1, status: "blocked_metered", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });
    const overrideBtn = await screen.findByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`);

    fireEvent.click(overrideBtn);

    await waitFor(() => expect(screen.getByTestId(`local-model-notice-${TEST_ID_SUFFIX}`)).toBeTruthy());
    expect(screen.getByTestId(`local-model-notice-${TEST_ID_SUFFIX}`).textContent).toContain("Couldn't restart");
    // Still showing the override — the row reverted to its prior state, not idle.
    expect(screen.getByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeTruthy();
  });
});
```

- [ ] **Step 9: Run the tests**

```bash
npx vitest run tests/local-model-force-cellular.test.tsx -v
```

Expected: PASS (12 tests).

```bash
npx vitest run tests/local-model
```

Expected: PASS — confirms the neighboring `tests/local-model-section-ready-callback.test.tsx` and any other `local-model`-prefixed suite still passes against the rewritten component.

```bash
npm test
```

Expected: full default suite green (this component and its tests are widely referenced — `tests/settings-view-local-model-picker.test.tsx` in particular renders `LocalModelSection` too).

```bash
npx tsc --noEmit && npm run build
```

Expected: clean.

- [ ] **Step 10: Commit**

```bash
git add src/ui/LocalModelSection.tsx tests/local-model-force-cellular.test.tsx
git commit -m "feat(local-model): switch to the plugin's classified download status, add forceResume UI"
```

---

### Task 4: Playwright E2E coverage

**Files:**
- Modify: `tests/e2e/fixtures/tauri-mock.ts`
- Modify: `tests/e2e/local-model-settings.spec.ts`

**Interfaces:**
- Consumes: Task 3's testids (`local-model-wifi-wait-*`, `local-model-force-cellular-*`, `local-model-retrying-*`, `local-model-retry-now-*`, `local-model-no-network-*`, `local-model-cellular-blocked-*`) and the `plugin:file-downloader|force_resume` command name from Task 2.

- [ ] **Step 1: Add a `force_resume` mock handler**

In `tests/e2e/fixtures/tauri-mock.ts`, add a new `case` after the existing `plugin:file-downloader|watch_download` case (around line 806-809):

```js
// Before:
      case "plugin:file-downloader|watch_download": {
        mockDownloadChannels.set(args.downloadId, args.onEvent);
        return null;
      }
      case "plugin:file-downloader|list_downloads":
// After:
      case "plugin:file-downloader|watch_download": {
        mockDownloadChannels.set(args.downloadId, args.onEvent);
        return null;
      }
      case "plugin:file-downloader|force_resume": {
        // Mirrors the real plugin: cancel-and-recreate, always a NEW
        // downloadId (see DownloaderPlugin.kt's forceResume doc comment —
        // there is no way to resume the old row in place).
        mockDownloadChannels.delete(args.downloadId);
        const newId = nextMockDownloadId++;
        mockDownloadChannels.set(newId, args.onEvent);
        return { downloadId: newId };
      }
      case "plugin:file-downloader|list_downloads":
```

- [ ] **Step 2: Rewrite the force-cellular / retrying E2E tests**

In `tests/e2e/local-model-settings.spec.ts`, replace the two existing tests `"metered-blocked path: paused-for-Wi-Fi shows an override that restarts over cellular"` and `"terminal blocked path: a metered restart that re-pauses for the same reason shows a terminal message"` (lines 317-389 as of this plan), and the `"a non-Wi-Fi pause reason does not show the cellular override"` test (lines 391-404), with:

```ts
  test("blocked_metered path: shows an override that force-resumes via the plugin", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);

    await emitEvent(page, downloadId, { status: "blocked_metered", bytesDownloaded: 0, totalBytes: QWEN_0_6B_SIZE_BYTES });

    await expect(page.getByTestId(`local-model-wifi-wait-${QWEN_0_6B_ID}-portable`)).toBeVisible();
    const overrideBtn = page.getByTestId(`local-model-force-cellular-${QWEN_0_6B_ID}-portable`);
    await expect(overrideBtn).toBeVisible();

    await overrideBtn.click();

    // The plugin's mock force_resume assigns a NEW downloadId — the UI
    // should be watching that one now (Cancel button reappears once its
    // PENDING_DOWNLOAD_ID placeholder resolves).
    await expect(page.getByTestId(`local-model-cancel-${QWEN_0_6B_ID}-portable`)).toBeVisible({ timeout: 5_000 });
    const forceResumeCalls = await page.evaluate(
      (id) =>
        (window.__pidroidTauriCalls as { cmd: string; args: { downloadId?: number } }[]).filter(
          (c) => c.cmd === "plugin:file-downloader|force_resume" && c.args.downloadId === id,
        ),
      downloadId,
    );
    expect(forceResumeCalls.length).toBe(1);
    // No cancel_download/start_download calls for this — force_resume owns
    // the whole restart internally now.
    const cancelCalls = await page.evaluate(
      () => (window.__pidroidTauriCalls as { cmd: string }[]).filter((c) => c.cmd === "plugin:file-downloader|cancel_download").length,
    );
    expect(cancelCalls).toBe(0);
    await expect(page.getByTestId(`local-model-wifi-wait-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);
  });

  test("retrying path: shows a restart-now button that also force-resumes", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);

    await emitEvent(page, downloadId, { status: "retrying", bytesDownloaded: 0, totalBytes: QWEN_0_6B_SIZE_BYTES });

    await expect(page.getByTestId(`local-model-retrying-${QWEN_0_6B_ID}-portable`)).toBeVisible();
    const retryBtn = page.getByTestId(`local-model-retry-now-${QWEN_0_6B_ID}-portable`);
    await expect(retryBtn).toBeVisible();

    await retryBtn.click();

    await expect(page.getByTestId(`local-model-cancel-${QWEN_0_6B_ID}-portable`)).toBeVisible({ timeout: 5_000 });
    const forceResumeCalls = await page.evaluate(
      (id) =>
        (window.__pidroidTauriCalls as { cmd: string; args: { downloadId?: number } }[]).filter(
          (c) => c.cmd === "plugin:file-downloader|force_resume" && c.args.downloadId === id,
        ),
      downloadId,
    );
    expect(forceResumeCalls.length).toBe(1);
  });

  test("blocked_no_network path: shows a message with no override", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);

    await emitEvent(page, downloadId, { status: "blocked_no_network", bytesDownloaded: 0, totalBytes: QWEN_0_6B_SIZE_BYTES });

    await expect(page.getByTestId(`local-model-no-network-${QWEN_0_6B_ID}-portable`)).toBeVisible();
    await expect(page.getByTestId(`local-model-force-cellular-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);
    await expect(page.getByTestId(`local-model-retry-now-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);
  });

  test("blocked_size_cap path: shows a terminal message with no override", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);

    await emitEvent(page, downloadId, { status: "blocked_size_cap", bytesDownloaded: 0, totalBytes: QWEN_0_6B_SIZE_BYTES });

    await expect(page.getByTestId(`local-model-cellular-blocked-${QWEN_0_6B_ID}-portable`)).toBeVisible();
    await expect(page.getByTestId(`local-model-force-cellular-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);
  });

  test("a plain queued status shows no override", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);

    await emitEvent(page, downloadId, { status: "queued", bytesDownloaded: 0, totalBytes: QWEN_0_6B_SIZE_BYTES });

    await expect(page.getByTestId(`local-model-progress-${QWEN_0_6B_ID}-portable`)).toBeVisible();
    await expect(page.getByTestId(`local-model-force-cellular-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);
    await expect(page.getByTestId(`local-model-retry-now-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);
  });
```

Note: `emitEvent`'s TypeScript parameter type (around line 88-97) currently types `event.status` as a bare `string`, so no signature change is needed there — the new status literals pass through fine.

- [ ] **Step 3: Run the tests**

```bash
npx playwright install chromium   # if needed, per AGENTS.md
npx playwright test local-model-settings
```

Expected: all tests in the file pass, including the 5 new/rewritten ones.

- [ ] **Step 4: Commit**

```bash
git add tests/e2e/fixtures/tauri-mock.ts tests/e2e/local-model-settings.spec.ts
git commit -m "test(local-model): rewrite E2E coverage for the plugin-classified download states"
```

---

### Task 5: Android emulator verification

**Files:**
- Modify: `tests/android/helpers/emulator.ts` (add wifi/mobile-data toggle helpers)
- Modify: `tests/android/file-downloader.spec.ts` (new test cases)

**Interfaces:**
- Consumes: the real, on-device behavior of Task 1's `classifyStatus`/`forceResume`/`DownloadRequestStore` — this task is the only one that exercises real `DownloadManager`/`ConnectivityManager`, which is the entire reason PR #100 shipped broken.

- [ ] **Step 1: Add network-toggle helpers**

In `tests/android/helpers/emulator.ts`, add after `forceStopApp`:

```ts
/** Toggles the emulator/device's Wi-Fi radio via `svc wifi` — used to force
 * a "metered-only" network state (mobile data left on, Wi-Fi off) for the
 * blocked_metered classification test. Requires the device to actually
 * have simulated cellular data available (the default AVD config does). */
export async function setWifiEnabled(enabled: boolean): Promise<void> {
  await adb("shell", "svc", "wifi", enabled ? "enable" : "disable");
}

/** Airplane mode toggle, for the blocked_no_network classification test —
 * the one network state that's reliably scriptable across any AVD
 * configuration without depending on simulated cellular radio specifics. */
export async function setAirplaneMode(enabled: boolean): Promise<void> {
  await adb("shell", "settings", "put", "global", "airplane_mode_on", enabled ? "1" : "0");
  await adb(
    "shell",
    "am",
    "broadcast",
    "-a",
    "android.intent.action.AIRPLANE_MODE_CHANGED",
    "--ez",
    "state",
    enabled ? "true" : "false",
  );
}
```

(`adb` here is the module-private helper already defined at the top of this file — these two functions are just thin wrappers over it, following the exact pattern every other exported function in this file already uses.)

- [ ] **Step 2: Add classification + persistence test cases**

In `tests/android/file-downloader.spec.ts`, add new imports and test cases. First, extend the import from `./helpers/emulator` (around line 31-40):

```ts
// Before:
import {
  clearAppData,
  clearLogcat,
  forceStopApp,
  forwardWebViewCdp,
  evaluateInTarget,
  listDevices,
  startApp,
  waitFor,
} from "./helpers/emulator";
// After:
import {
  clearAppData,
  clearLogcat,
  forceStopApp,
  forwardWebViewCdp,
  evaluateInTarget,
  listDevices,
  setAirplaneMode,
  setWifiEnabled,
  startApp,
  waitFor,
} from "./helpers/emulator";
```

Update the local `DownloadEventLike`/status-related interfaces to the new enum (around line 85-92):

```ts
// Before:
interface DownloadEventLike {
  downloadId: number;
  status: "running" | "paused" | "complete" | "failed";
  bytesDownloaded: number;
  totalBytes: number;
  reason?: string;
  absolutePath?: string;
}
// After:
interface DownloadEventLike {
  downloadId: number;
  status: "running" | "queued" | "retrying" | "blocked_metered" | "blocked_no_network" | "blocked_size_cap" | "complete" | "failed";
  bytesDownloaded: number;
  totalBytes: number;
  reason?: string;
  absolutePath?: string;
}
```

Add new test cases at the end of the `describe` block, before the closing `});` (after the existing `"sha256 constrains its path..."` test):

```ts
  // Redesign verification: this is the entire reason PR #100 shipped
  // broken — the classification logic depends on real DownloadManager +
  // ConnectivityManager behavior that no mock can reproduce. Always
  // restores Wi-Fi/airplane-mode state in a finally block so a failure here
  // doesn't leave the device in a bad network state for later tests.
  it(
    "a download requiring unmetered data is classified blocked_metered when only metered is available, and forceResume restarts it allowing metered",
    async () => {
      await setAirplaneMode(false); // ensure not airplane-moded from a prior failed run
      await setWifiEnabled(false);
      try {
        const raw = (await evaluateInTarget(
          cdpPort,
          "page",
          `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const events = [];
  const start = await mod.startDownload(
    { url: ${JSON.stringify(FIXTURE_URL)}, relativePath: "test/blocked-metered.bin", allowMetered: false },
    (e) => events.push(e),
  );
  const downloadId = start.downloadId;

  const deadline = Date.now() + 15000;
  let blocked = events.find((e) => e.status === "blocked_metered");
  while (!blocked && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 200));
    blocked = events.find((e) => e.status === "blocked_metered");
  }
  if (!blocked) {
    return JSON.stringify({ reachedBlocked: false, events });
  }

  const resumeEvents = [];
  const resumed = await mod.forceResume(downloadId, (e) => resumeEvents.push(e));
  const isTerminal = (e) => e && (e.status === "complete" || e.status === "failed");
  const resumeDeadline = Date.now() + 30000;
  let finalEvent = resumeEvents.find(isTerminal);
  while (!finalEvent && Date.now() < resumeDeadline) {
    await new Promise((r) => setTimeout(r, 200));
    finalEvent = resumeEvents.find(isTerminal);
  }
  return JSON.stringify({
    reachedBlocked: true,
    originalDownloadId: downloadId,
    resumedDownloadId: resumed.downloadId,
    finalEvent,
  });
})()
`.trim(),
        )) as string;
        const result = JSON.parse(raw) as {
          reachedBlocked: boolean;
          events?: DownloadEventLike[];
          originalDownloadId?: number;
          resumedDownloadId?: number;
          finalEvent?: DownloadEventLike;
        };

        expect(
          result.reachedBlocked,
          `download never reached blocked_metered within 15s with Wi-Fi off; events=${JSON.stringify(result.events)}`,
        ).toBe(true);
        expect(result.resumedDownloadId).not.toBe(result.originalDownloadId);
        expect(result.finalEvent?.status).toBe("complete");
        expect(result.finalEvent?.bytesDownloaded).toBeGreaterThan(0);
      } finally {
        await setWifiEnabled(true);
      }
    },
    60_000,
  );

  it(
    "no network at all is classified blocked_no_network",
    async () => {
      await setAirplaneMode(true);
      try {
        const raw = (await evaluateInTarget(
          cdpPort,
          "page",
          `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const events = [];
  await mod.startDownload(
    { url: ${JSON.stringify(FIXTURE_URL)}, relativePath: "test/blocked-no-network.bin" },
    (e) => events.push(e),
  );
  const deadline = Date.now() + 15000;
  let blocked = events.find((e) => e.status === "blocked_no_network");
  while (!blocked && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 200));
    blocked = events.find((e) => e.status === "blocked_no_network");
  }
  return JSON.stringify({ reachedBlocked: !!blocked, events });
})()
`.trim(),
        )) as string;
        const result = JSON.parse(raw) as { reachedBlocked: boolean; events: DownloadEventLike[] };
        expect(
          result.reachedBlocked,
          `download never reached blocked_no_network within 15s in airplane mode; events=${JSON.stringify(result.events)}`,
        ).toBe(true);
      } finally {
        await setAirplaneMode(false);
      }
    },
    30_000,
  );

  // Confirms DownloadRequestStore's persistence: a force-stop (simulating an
  // app/process kill, not a device reboot — this environment cannot reboot
  // the emulator itself, but SharedPreferences durability is identical
  // either way, both being "survives process death") does not lose the
  // metadata forceResume needs.
  it(
    "persisted request metadata survives an app process kill — forceResume still works after relaunch",
    async () => {
      await setAirplaneMode(false);
      await setWifiEnabled(false);
      try {
        const startRaw = (await evaluateInTarget(
          cdpPort,
          "page",
          `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const events = [];
  const start = await mod.startDownload(
    { url: ${JSON.stringify(FIXTURE_URL)}, relativePath: "test/persist-restart.bin", allowMetered: false },
    (e) => events.push(e),
  );
  const deadline = Date.now() + 15000;
  let blocked = events.find((e) => e.status === "blocked_metered");
  while (!blocked && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 200));
    blocked = events.find((e) => e.status === "blocked_metered");
  }
  return JSON.stringify({ downloadId: start.downloadId, reachedBlocked: !!blocked });
})()
`.trim(),
        )) as string;
        const started = JSON.parse(startRaw) as { downloadId: number; reachedBlocked: boolean };
        expect(started.reachedBlocked, "setup: must reach blocked_metered before killing the process").toBe(true);

        // Force-stop and relaunch WITHOUT clearing app data — the persisted
        // SharedPreferences metadata must survive this.
        await forceStopApp();
        await startApp();
        const newCdpPort = await waitFor(
          0,
          async () => {
            try {
              return await forwardWebViewCdp();
            } catch {
              return undefined;
            }
          },
          { timeoutMs: 30_000, pollMs: 500, label: "WebView CDP socket after relaunch" },
        );
        await evaluateInTarget(newCdpPort, "page", guestBundle);

        const resumeRaw = (await evaluateInTarget(
          newCdpPort,
          "page",
          `
(async () => {
  const mod = ${GUEST_MODULE_GLOBAL};
  const events = [];
  const resumed = await mod.forceResume(${started.downloadId}, (e) => events.push(e));
  return JSON.stringify({ resumedDownloadId: resumed.downloadId });
})()
`.trim(),
        )) as string;
        const resumed = JSON.parse(resumeRaw) as { resumedDownloadId: number };
        expect(
          resumed.resumedDownloadId,
          "forceResume must succeed against a downloadId from BEFORE the process kill — proves DownloadRequestStore's persisted metadata survived",
        ).not.toBe(started.downloadId);

        cdpPort = newCdpPort; // subsequent tests in this file use the new port
      } finally {
        await setWifiEnabled(true);
      }
    },
    90_000,
  );
```

- [ ] **Step 3: Verify — through the toolchain boundary, then attempt the emulator run**

```bash
source scripts/android-env.sh   # if not already sourced this session
npm run test:android:build
```

Expected: succeeds — confirms Steps 1-2's TS compiles and the Kotlin from Task 1 still links correctly with everything now wired end-to-end.

Then attempt the real suite:

```bash
$HOME/Android/Sdk/platform-tools/adb devices
```

If this lists no device: per AGENTS.md, check for `/dev/kvm`. If genuinely absent (as it was in this environment at plan-authoring time — no `/dev/kvm`, no `adb`/`emulator` binaries present before toolchain setup), **STOP here and report BLOCKED for exactly the emulator-execution step** — not for anything before it. Do not attempt to install/boot an emulator without KVM (it will not work). State plainly in the report: every step up through `test:android:build` passed; the new/extended `file-downloader.spec.ts` cases are written and committed but have NOT been run against a real device in this environment, and need a run on real hardware or a KVM-capable CI runner before this can be merged with full confidence — which is precisely the category of bug (real-device-only) this whole plan exists to fix, so this verification gap should not be waived silently.

If a device IS available (a real device attached, or a differently-configured environment where KVM does exist):

```bash
npm run test:android:build   # if not already run above
npx vitest run --config vitest.android.config.ts tests/android/file-downloader.spec.ts
```

Expected: all tests in the file pass, including the 3 new ones.

- [ ] **Step 4: Commit**

```bash
git add tests/android/helpers/emulator.ts tests/android/file-downloader.spec.ts
git commit -m "test(file-downloader): add Android emulator coverage for network-aware classification and forceResume persistence"
```
