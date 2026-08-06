package app.pidroid.plugins.downloader

/**
 * Persisted resume state for one download's next transfer attempt.
 * `bytesDownloaded <= 0` or a wholly absent `ResumeState` both mean "no
 * partial file — download from scratch."
 */
data class ResumeState(val bytesDownloaded: Long, val validator: String?)

/**
 * Builds the request headers for one transfer attempt. Empty map for a
 * fresh (non-resuming) download.
 *
 * Always sends `If-Range` alongside `Range` when a validator (`ETag` or
 * `Last-Modified`, whichever the previous response provided) is known —
 * this lets the SERVER resolve "did the file change since we paused" in
 * the SAME round trip: it honors the partial range (206) only if the
 * validator still matches, and falls back to the whole file (200)
 * otherwise. No separate validator-mismatch-detection step is needed on
 * our side; see `interpretResumeResponse`.
 */
fun buildResumeHeaders(state: ResumeState?): Map<String, String> {
    if (state == null || state.bytesDownloaded <= 0) return emptyMap()
    val headers = mutableMapOf("Range" to "bytes=${state.bytesDownloaded}-")
    if (state.validator != null) headers["If-Range"] = state.validator
    return headers
}

/** What a completed HTTP response means for the partial file already on
 * disk (if any). */
enum class ResumeOutcome {
    /** This response body IS the complete file from byte 0 — either this
     * was never a resume attempt, or the server rejected the resume
     * (validator mismatch / no range support). Discard any existing
     * partial file before writing. */
    FRESH_DOWNLOAD,
    /** The server honored the Range/If-Range request — append this
     * response body to the existing partial file. */
    RESUMED,
}

/**
 * Decides which of the two cases above applies, purely from the HTTP
 * response code and whether this attempt asked for a resume.
 *
 * `requestedResume` is true iff `buildResumeHeaders` returned a non-empty
 * map for this attempt. A response code other than 200/206 is a transfer
 * failure the caller handles before ever reaching this function — it is
 * not this function's concern.
 */
fun interpretResumeResponse(responseCode: Int, requestedResume: Boolean): ResumeOutcome =
    if (responseCode == 206 && requestedResume) ResumeOutcome.RESUMED else ResumeOutcome.FRESH_DOWNLOAD
