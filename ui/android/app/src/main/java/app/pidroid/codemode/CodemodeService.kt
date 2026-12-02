package app.pidroid.codemode

import android.app.Service
import android.content.Intent
import android.os.IBinder
import android.os.ParcelFileDescriptor
import java.util.concurrent.atomic.AtomicBoolean

/**
 * One codemode script's process (plan 2c Task 1b, owner answer 9): `android:isolatedProcess="true"`
 * in `:codemode`, not exported. An isolated process "has no permissions of its own. The only
 * communication with it is through the Service API" (the `<service>` element's
 * `android:isolatedProcess`): a fresh isolated UID with no access to the app's data, network or
 * other components. It loads only `libpidroid_codemode.so` ([CodemodeNative]).
 *
 * [CodemodeClient] binds every script under a new instance name, so each script gets a process of
 * its own that is never reused, and the core can kill it outright: QuickJS cannot be interrupted
 * inside a C built-in, and a thread cannot be killed. The VM's limits and its watchdog are in
 * Rust (`core/codemode/src/child.rs`): it exits at the end of its input, on `stop`, after the
 * run's last message and past its compute time plus a margin. The client unbinds to kill it (the
 * system kills an isolated process with no service left, AOSP `OomAdjuster` "isolated not
 * needed"). Memory has no cap of its own: the client binds it `BIND_NOT_PERCEPTIBLE`, so the
 * low-memory killer reclaims it before the app, as the converter ([app.pidroid.convert.ConvertService]).
 */
class CodemodeService : Service() {
    private val opened = AtomicBoolean(false)

    private val binder = object : ICodemode.Stub() {
        override fun open(input: ParcelFileDescriptor): ParcelFileDescriptor {
            if (!opened.compareAndSet(false, true)) {
                input.close()
                throw IllegalStateException("this codemode process already serves a script")
            }
            val (read, write) = ParcelFileDescriptor.createReliablePipe()
            val inFd = input.detachFd()
            val outFd = write.detachFd()
            // The binder thread returns the read end at once (closing this process's copy, as a
            // return value); the run is served on its own thread, whose stack holds the serve
            // loop (the VM runs on a 4 MiB thread of its own, `CODEMODE_THREAD_STACK_BYTES`).
            Thread(null, { CodemodeNative.serve(inFd, outFd) }, "codemode-serve", SERVE_STACK_BYTES).start()
            return read
        }
    }

    override fun onBind(intent: Intent): IBinder = binder

    companion object {
        /** The serve thread's stack size. */
        const val SERVE_STACK_BYTES = 4L * 1024 * 1024
    }
}
