package app.pidroid.runtime

import android.app.Service
import android.content.Intent
import android.os.Debug
import android.os.IBinder
import android.os.ParcelFileDescriptor
import android.os.Process
import app.pidroid.DebugHooks
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean

/**
 * The JS runtime's process (Phase 4): `android:isolatedProcess="true"` in `:runtime`, not
 * exported, as [app.pidroid.codemode.CodemodeService]. An isolated process "has no permissions of
 * its own. The only communication with it is through the Service API" (the `<service>` element's
 * `android:isolatedProcess`): a fresh isolated UID with no access to the app's data, network or
 * other components. It loads only `libpidroid_runtime.so` ([RuntimeNative]), and only once it
 * serves.
 *
 * [IRuntime.probe] reports the process's pid and `oom_score_adj` (the M5 lifecycle probe, and
 * the pid [RuntimeClient.spawn] hands Rust). [IRuntime.serve] serves one child (Task 7: a sandbox
 * job, an extension's tests; Task 11: the agent's runtime) over two pipes: [RuntimeClient] binds each child under a new
 * instance name, so no process is ever reused, and the core kills it by unbinding (the system
 * kills an isolated process with no service left, AOSP `OomAdjuster` "isolated not needed").
 * The job's limits are in Rust (`core/runtime/src/child.rs`); the core enforces its wall.
 * [IRuntime.memory] reports the process's own PSS (the perf record, M4).
 */
class RuntimeService : Service() {
    private val served = AtomicBoolean(false)

    /**
     * Debug builds only: the self-test's isolation report (`DebugHooks.runtimeIsolationReport`),
     * written by [IRuntime.serve] instead of serving. Always null in the device build.
     */
    @Volatile
    private var isolationReport: String? = null

    private val binder = object : IRuntime.Stub() {
        override fun probe(): String {
            val adj = File("/proc/self/oom_score_adj").readText().trim()
            return "${Process.myPid()} $adj"
        }

        override fun serve(input: ParcelFileDescriptor, output: ParcelFileDescriptor, kind: Int) {
            if (!served.compareAndSet(false, true)) {
                input.close()
                output.close()
                throw IllegalStateException("this runtime process already serves a child")
            }
            isolationReport?.let { report ->
                input.close()
                ParcelFileDescriptor.AutoCloseOutputStream(output).use { it.write(report.toByteArray()) }
                return
            }
            val inFd = input.detachFd()
            val outFd = output.detachFd()
            // The binder thread returns at once; the child is served on a thread of its own (the
            // engine runs on a thread of its own too, `RuntimeHandle::spawn_named`).
            Thread(null, { RuntimeNative.serve(inFd, outFd, kind) }, "runtime-serve").start()
        }

        override fun memory(): Long = Debug.getPss()
    }

    override fun onBind(intent: Intent): IBinder {
        isolationReport = DebugHooks.runtimeIsolationReport(intent)
        return binder
    }
}
