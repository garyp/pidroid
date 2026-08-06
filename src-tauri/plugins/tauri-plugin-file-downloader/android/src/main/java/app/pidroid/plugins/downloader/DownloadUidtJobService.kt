package app.pidroid.plugins.downloader

import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import android.net.NetworkRequest

/**
 * Schedules/cancels the UIDT job for one download. `setUserInitiated(true)`
 * requires `setRequiredNetwork` to be set — an unconstrained
 * `NetworkRequest.Builder().build()` (any network at all) is deliberate:
 * DownloadEngine's own pre-attempt check (see `runJob`) decides
 * metered-eligibility itself, so the JobScheduler-level constraint only
 * needs to guarantee SOME connectivity exists before the job starts at
 * all, not which kind.
 *
 * `schedule()` must be called promptly in direct response to a user
 * action (the button click that reaches `DownloaderPlugin.startDownload`/
 * `forceResume`/`forceRestart` in the main process, relayed here over
 * Messenger) — UIDT eligibility is tied to the app's recent-user-interaction
 * state at schedule time, not to which process makes the call.
 */
object UidtScheduler {
    fun scheduleJob(context: Context, downloadId: Long) {
        val scheduler = context.getSystemService(Context.JOB_SCHEDULER_SERVICE) as JobScheduler
        val component = ComponentName(context, DownloadUidtJobService::class.java)
        val jobInfo = JobInfo.Builder(downloadId.toInt(), component)
            .setUserInitiated(true)
            .setRequiredNetwork(NetworkRequest.Builder().build())
            .build()
        scheduler.schedule(jobInfo)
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
        // UIDT requires a notification to be posted promptly once the job
        // starts. Posted before runJob so it's up even while the attempt is
        // still resolving DNS/connecting — DownloadEngine's own completion/
        // permanent-failure paths cancel it (see DownloadEngine.kt).
        DownloadEngine.postNotification(downloadId, DownloadEngine.titleFor(downloadId))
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
