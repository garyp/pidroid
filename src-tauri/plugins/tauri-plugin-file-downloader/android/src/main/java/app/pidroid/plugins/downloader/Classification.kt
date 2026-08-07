package app.pidroid.plugins.downloader

/** Live network state relevant to a metered-sensitive download, as read
 * from `ConnectivityManager` — decoupled into a plain enum here so
 * `classify` stays framework-free and unit-testable. */
enum class MeteredAvailability { UNMETERED_AVAILABLE, METERED_ONLY, NO_NETWORK }

/** One download's transfer state as tracked by `DownloadEngine`, decoupled
 * from any Android framework type for the same reason. */
enum class TransferPhase {
    /** Never attempted yet (freshly started, or engine restarted and
     * hasn't re-attempted this download this session). */
    NOT_ATTEMPTED,
    /** An OkHttp call is currently streaming. */
    RUNNING,
    /** The most recent attempt failed with a retryable error (network
     * I/O exception, 5xx, timeout) — not yet re-attempted. */
    FAILED_ATTEMPT,
    COMPLETE,
    /** The most recent attempt failed with a non-retryable error (e.g. a
     * 4xx client error, or the engine's own max-retry-count exceeded). */
    PERMANENT_FAILURE,
}

/**
 * Decides the app-facing status string for one download. Called before
 * every attempt (the design spec's "pre-attempt check": skip the network
 * call entirely if the current network can't satisfy this request) and
 * again after any failure to decide whether to report a live retry or a
 * network-based block.
 *
 * "blocked_size_cap" (present in PR #104's DownloadManager-based
 * classifyStatus) has NO equivalent here — see the design spec's Wire
 * Contract Changes: that value represented DownloadManager's own internal
 * size-over-mobile auto-cap, a mechanism specific to DownloadManager's own
 * queueing that a self-implemented engine has no analog for.
 *
 * `paused` is checked right after the terminal-phase checks (COMPLETE/
 * PERMANENT_FAILURE) and before every other branch: a user-initiated pause
 * (`DownloadEngine.pauseDownload`) overrides whatever the phase/network
 * state would otherwise report, because unlike `blocked_metered`/
 * `blocked_no_network` it must NOT auto-resume when conditions change —
 * only an explicit `unpauseDownload` clears it. Terminal states are never
 * overridden: a completed or permanently-failed download stays "complete"/
 * "failed" even if it happens to still be marked paused.
 */
fun classify(phase: TransferPhase, allowMetered: Boolean, metered: MeteredAvailability, paused: Boolean): String = when (phase) {
    TransferPhase.COMPLETE -> "complete"
    TransferPhase.PERMANENT_FAILURE -> "failed"
    TransferPhase.RUNNING -> if (paused) "paused" else "running"
    TransferPhase.NOT_ATTEMPTED, TransferPhase.FAILED_ATTEMPT -> if (paused) "paused" else when (metered) {
        MeteredAvailability.NO_NETWORK -> "blocked_no_network"
        MeteredAvailability.METERED_ONLY -> if (allowMetered) retryOrQueued(phase) else "blocked_metered"
        MeteredAvailability.UNMETERED_AVAILABLE -> retryOrQueued(phase)
    }
}

private fun retryOrQueued(phase: TransferPhase): String =
    if (phase == TransferPhase.FAILED_ATTEMPT) "retrying" else "queued"
