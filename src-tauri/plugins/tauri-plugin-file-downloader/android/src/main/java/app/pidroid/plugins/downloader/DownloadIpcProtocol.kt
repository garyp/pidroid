package app.pidroid.plugins.downloader

/**
 * The Messenger IPC contract between the main process's `DownloaderPlugin`
 * (client) and the `:downloader` process's `DownloadEngineBindService`
 * (server). Both processes load this SAME object from the SAME classes.dex
 * (one APK, two process instances) so the integer `what` constants below
 * are guaranteed to agree without any cross-process schema negotiation —
 * this is why a plain Kotlin object works here instead of AIDL.
 *
 * Every message carries its payload in `Message.data` (a `Bundle`) rather
 * than `Message.obj`, because `obj` is not guaranteed to survive a
 * cross-process `Messenger` send (only `Parcelable`/primitive extras in a
 * `Bundle` reliably do).
 */
object DownloadIpcProtocol {
    // ---- Commands: main process -> :downloader process ----
    const val CMD_START_DOWNLOAD = 1
    const val CMD_FORCE_RESUME = 2
    const val CMD_FORCE_RESTART = 3
    const val CMD_CANCEL_DOWNLOAD = 4
    const val CMD_REMOVE_DOWNLOAD = 5
    /** Requests an immediate EVT_SNAPSHOT reply — sent once right after a
     * successful bind, covering app-relaunch reattachment (this replaces
     * PR #104's listDownloads()-based boot-reattach path). */
    const val CMD_REQUEST_SNAPSHOT = 6
    const val CMD_PAUSE_DOWNLOAD = 7
    const val CMD_UNPAUSE_DOWNLOAD = 8
    /** Deletes orphaned files under the caller-supplied downloads-root-relative
     * directory (KEY_SWEEP_DIR) that are neither a caller-supplied keep path
     * (KEY_KEEP_PATHS) nor part of a live download. Replies EVT_COMMAND_RESULT
     * with the deleted-file count in KEY_DOWNLOAD_ID. */
    const val CMD_SWEEP_ORPHANED_FILES = 9

    // ---- Events: :downloader process -> main process ----
    /** One DownloadEvent (a single download's current state). */
    const val EVT_DOWNLOAD_EVENT = 101
    /** Full DownloadEntry[] snapshot, sent in reply to CMD_REQUEST_SNAPSHOT. */
    const val EVT_SNAPSHOT = 102
    /** Reply to CMD_START_DOWNLOAD/CMD_FORCE_RESUME/CMD_FORCE_RESTART carrying
     * the new downloadId on success. */
    const val EVT_COMMAND_RESULT = 103
    /** Reply to any command that failed synchronously (e.g. no persisted
     * metadata for a forceResume/forceRestart target). */
    const val EVT_COMMAND_ERROR = 104

    // ---- Bundle keys ----
    const val KEY_DOWNLOAD_ID = "downloadId"
    const val KEY_URL = "url"
    const val KEY_RELATIVE_PATH = "relativePath"
    /** A Bundle of String->String, set via Bundle.putBundle. */
    const val KEY_HEADERS = "headers"
    const val KEY_ALLOW_METERED = "allowMetered"
    const val KEY_TITLE = "title"
    const val KEY_DESCRIPTION = "description"
    const val KEY_STATUS = "status"
    const val KEY_BYTES_DOWNLOADED = "bytesDownloaded"
    const val KEY_TOTAL_BYTES = "totalBytes"
    const val KEY_REASON = "reason"
    const val KEY_ABSOLUTE_PATH = "absolutePath"
    const val KEY_ERROR_MESSAGE = "errorMessage"
    /** An ArrayList<Bundle> (each a DownloadEntry-shaped Bundle using the
     * keys above minus KEY_REASON), set via Bundle.putParcelableArrayList. */
    const val KEY_ENTRIES = "entries"
    /** A String[] of downloads-root-relative paths that CMD_SWEEP_ORPHANED_FILES
     * must preserve, set via Bundle.putStringArray. */
    const val KEY_KEEP_PATHS = "keepPaths"
    /** The downloads-root-relative directory CMD_SWEEP_ORPHANED_FILES sweeps,
     * set via Bundle.putString. */
    const val KEY_SWEEP_DIR = "sweepDir"
}
