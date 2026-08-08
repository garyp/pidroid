package app.pidroid.plugins.downloader

import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.util.Log

/**
 * Schedules/cancels the UIDT job for one download. `setUserInitiated(true)`
 * requires `setRequiredNetwork` to be set.
 *
 * The required network mirrors the download's own `allowMetered` flag
 * (whole-branch review finding I7):
 *  * `allowMetered == false` -> require `NET_CAPABILITY_NOT_METERED`, so
 *    JobScheduler itself wakes the job the MOMENT an unmetered network
 *    becomes available. With the previously-unconstrained request, a
 *    metered-blocked download only ever got re-dispatched on JobScheduler's
 *    exponential backoff (up to ~5 hours) — plugging in to Wi-Fi did
 *    nothing until that backoff happened to elapse.
 *  * `allowMetered == true` -> unconstrained (any network at all), as
 *    before.
 * DownloadEngine's own pre-attempt check (see `runJob`) still re-derives
 * metered-eligibility from the CURRENTLY persisted flag before every
 * attempt, so this constraint is an optimization for when the job is
 * dispatched, never the authority on whether it may transfer.
 *
 * `schedule()` must be called promptly in direct response to a user
 * action (the button click that reaches `DownloaderPlugin.startDownload`/
 * `forceResume`/`forceRestart` in the main process, relayed here over
 * Messenger) — UIDT eligibility is tied to the app's recent-user-interaction
 * state at schedule time, not to which process makes the call. When that
 * window has passed, `schedule()` returns `RESULT_FAILURE` instead of
 * throwing, so [scheduleJob] RETURNS whether the job was actually accepted
 * (whole-branch review finding I2) — a discarded return value used to leave
 * a persisted-but-jobless download behind that reads as "live" forever and
 * can therefore never be restarted through `startDownload`.
 */
object UidtScheduler {
    private const val TAG = "UidtScheduler"

    /** @return true iff JobScheduler ACCEPTED the job. Callers must handle
     * false — see this object's doc comment. */
    fun scheduleJob(context: Context, downloadId: Long, allowMetered: Boolean): Boolean {
        val scheduler = context.getSystemService(Context.JOB_SCHEDULER_SERVICE) as JobScheduler
        val component = ComponentName(context, DownloadUidtJobService::class.java)
        val network = NetworkRequest.Builder()
            .apply { if (!allowMetered) addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) }
            .build()
        val jobInfo = JobInfo.Builder(downloadId.toInt(), component)
            .setUserInitiated(true)
            .setRequiredNetwork(network)
            .build()
        val result = scheduler.schedule(jobInfo)
        if (result != JobScheduler.RESULT_SUCCESS) {
            Log.w(TAG, "JobScheduler refused the UIDT job for download $downloadId (allowMetered=$allowMetered)")
            return false
        }
        return true
    }

    /**
     * Whether JobScheduler already knows about a job for this download —
     * either waiting for its constraints or currently executing.
     *
     * Used by `DownloadEngine`'s boot-time re-schedule sweep (finding I1) to
     * avoid re-scheduling a job that already exists. That matters for more
     * than tidiness: `schedule()` with an id that is CURRENTLY RUNNING stops
     * the running job (the system delivers `onStopJob`) and replaces it —
     * and the boot sweep runs from `DownloadEngine.init()`, which
     * `DownloadUidtJobService.onStartJob` itself calls, so an unguarded
     * sweep would stop the very job that just started this process.
     */
    fun isJobPending(context: Context, downloadId: Long): Boolean {
        val scheduler = context.getSystemService(Context.JOB_SCHEDULER_SERVICE) as JobScheduler
        return scheduler.getPendingJob(downloadId.toInt()) != null
    }

    fun cancelJob(context: Context, downloadId: Long) {
        val scheduler = context.getSystemService(Context.JOB_SCHEDULER_SERVICE) as JobScheduler
        scheduler.cancel(downloadId.toInt())
    }
}

/**
 * The UIDT entry point JobScheduler calls into. Deliberately thin: all
 * real work happens in `DownloadEngine` (a process-local singleton this
 * class shares with `DownloadEngineBindService`) — `JobService.onBind()`
 * is reserved by the framework for JobScheduler's own callback contract,
 * so this class CANNOT also serve as the Messenger bind target for the
 * main process; that's `DownloadEngineBindService`'s job (see the design
 * spec's Architecture section for why these are two separate components).
 */
class DownloadUidtJobService : JobService() {
    override fun onStartJob(params: JobParameters): Boolean {
        DownloadEngine.init(applicationContext)
        val downloadId = params.jobId.toLong()
        // UIDT requires the notification to be attached to the JOB, via
        // JobService.setNotification() on this JobService object, promptly
        // after onStartJob — NOT merely posted with
        // NotificationManager.notify() (what this used to do, whole-branch
        // review finding C2). Without it the app gets an explicit ANR within
        // seconds on targetSdk 34+ and the system stops the job, so every
        // download died a few seconds in.
        //
        // Called BEFORE runJob so the notification is up even while the
        // attempt is still resolving DNS/connecting, and so it is
        // unconditionally set before any early-return path inside runJob can
        // call jobFinished().
        //
        // JOB_END_NOTIFICATION_POLICY_DETACH (changed from ...REMOVE for the
        // notification-actions follow-up task): pausing a download must
        // cancel its UIDT job outright (see DownloadEngine.pauseDownload) —
        // that's the actual mechanism that prevents JobScheduler from
        // auto-resuming it — but the notification must stay up, showing
        // "Paused" plus a Resume action. Under the old REMOVE policy,
        // cancelling the job for a pause would have made the system remove
        // the notification the instant the job ended, which is exactly the
        // opposite of what pausing needs. DETACH leaves the notification
        // exactly as it is when the job ends, whatever the reason — which
        // means DownloadEngine.cancelNotification() is no longer a backstop
        // for a handful of edge cases layered on top of the system's own
        // REMOVE-driven cleanup; it is now the ONLY thing that ever removes
        // a live download's notification. See that function's own doc
        // comment and DownloadEngine.kt's terminal-point audit for why every
        // genuine terminal transition (complete/failed/cancelled/removed)
        // calling it is now load-bearing, not optional.
        setNotification(
            params,
            downloadId.toInt(),
            DownloadEngine.buildNotification(downloadId),
            JobService.JOB_END_NOTIFICATION_POLICY_DETACH,
        )
        // DownloadEngine.runJob's callback reports whether this dispatch
        // should be retried later (network hiccup, 5xx, timeout, or a
        // dispatch declined because another attempt for this downloadId is
        // still unwinding) -- NOT a hardcoded false. See DownloadEngine.kt's
        // "Notes for Task 5" doc comment on `runJob`.
        DownloadEngine.runJob(downloadId) { needsReschedule ->
            jobFinished(params, needsReschedule)
        }
        return true // work continues asynchronously
    }

    override fun onStopJob(params: JobParameters): Boolean {
        // The system is revoking this job (e.g. a lost UIDT constraint).
        // abortAttempt releases the socket but PRESERVES resume progress --
        // unlike a user-initiated cancel, which goes through
        // DownloadEngine.cancelDownload directly, not onStopJob.
        //
        // abortAttempt does NOT itself request a reschedule or call
        // UidtScheduler.scheduleJob (see its doc comment) -- resumption
        // after a UIDT constraint loss depends ENTIRELY on this method
        // returning true. Returning false here would make the system
        // consider the job done and never call onStartJob for it again,
        // silently stalling the download forever.
        DownloadEngine.abortAttempt(params.jobId.toLong())
        return true
    }
}
