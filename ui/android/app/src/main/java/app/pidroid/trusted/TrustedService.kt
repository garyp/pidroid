package app.pidroid.trusted

import android.app.Service
import android.content.Intent
import android.os.IBinder
import android.os.ParcelFileDescriptor
import android.os.Process
import java.util.concurrent.atomic.AtomicBoolean

/**
 * The trusted side's process: `android:isolatedProcess="true"` in `:trusted`, not exported, apart
 * from the agent runtime's process so that nothing untrusted runs beside it. Its bundle so far
 * only answers pings, so it is trusted with nothing and decides nothing.
 */
class TrustedService : Service() {
    private val served = AtomicBoolean(false)

    private val binder = object : ITrusted.Stub() {
        override fun probe(): Int = Process.myPid()

        override fun serve(input: ParcelFileDescriptor, output: ParcelFileDescriptor) {
            if (!served.compareAndSet(false, true)) {
                input.close()
                output.close()
                throw IllegalStateException("this trusted process is already serving")
            }
            val inFd = input.detachFd()
            val outFd = output.detachFd()
            Thread(null, { TrustedNative.serve(inFd, outFd) }, "trusted-serve").start()
        }
    }

    override fun onBind(intent: Intent): IBinder = binder
}
