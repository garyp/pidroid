package app.pidroid

import android.content.ActivityNotFoundException
import android.content.Intent
import android.os.Handler
import android.os.Looper
import androidx.activity.ComponentActivity
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import java.lang.ref.WeakReference
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * The app's activity while it is resumed, tracked with its Jetpack `Lifecycle` (ON_RESUME /
 * ON_PAUSE, with no delay; `ProcessLifecycleOwner` reports a stop 700 ms late, during which an
 * activity start from the app would be blocked silently). Only a resumed activity starts the
 * share chooser; without one, `DeviceProvider` posts a notification instead.
 */
object ResumedActivity {
    private val main = Handler(Looper.getMainLooper())
    @Volatile
    private var current: WeakReference<ComponentActivity>? = null

    /** Tracks [activity] (call in `onCreate`). */
    fun track(activity: ComponentActivity) {
        activity.lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onResume(owner: LifecycleOwner) {
                current = WeakReference(activity)
            }

            override fun onPause(owner: LifecycleOwner) {
                if (current?.get() === activity) current = null
            }
        })
    }

    /** Whether an activity is resumed now (a hint: [start] checks again on the main thread). */
    fun any(): Boolean = current?.get() != null

    /**
     * Starts [intent] from the resumed activity, on the main thread, where the lifecycle state
     * cannot change under the check. False when no activity is resumed there (or within
     * [timeoutMs]), or nothing can handle [intent]; with [rethrowNotFound], "nothing can
     * handle it" throws that `ActivityNotFoundException` instead (a link, Task 15).
     */
    fun start(intent: Intent, timeoutMs: Long = 2_000, rethrowNotFound: Boolean = false): Boolean {
        var started = false
        var notFound: ActivityNotFoundException? = null
        val run = {
            val a = current?.get()
            if (a != null && a.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) {
                started = try {
                    a.startActivity(intent)
                    true
                } catch (e: ActivityNotFoundException) {
                    notFound = e
                    false
                }
            }
        }
        val ran = if (Looper.myLooper() == Looper.getMainLooper()) {
            run()
            true
        } else {
            val done = CountDownLatch(1)
            main.post {
                run()
                done.countDown()
            }
            done.await(timeoutMs, TimeUnit.MILLISECONDS)
        }
        if (rethrowNotFound) notFound?.let { throw it }
        return ran && started
    }
}
