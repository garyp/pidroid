package app.pidroid.anytype

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.IBinder
import android.util.Log
import androidx.core.app.ActivityOptionsCompat
import androidx.core.content.ContextCompat
import io.anytype.apibridge.client.AnytypeBridge
import io.anytype.apibridge.client.BridgeException

/**
 * [AnytypePort] over the Anytype bridge client library (`AnytypeBridge`, preflight F2): the only
 * file in `src/main` that names the library (`scripts/test.sh` checks it). Rust passes the pin
 * on every call; nothing here keeps one.
 *
 * Threading (preflight F7): the library runs every state change on the main looper, so
 * [connect] must never be awaited from the main thread (`HostBridge.anytypeConnect` refuses
 * that). The death watch's callbacks arrive on the main thread too.
 */
class LibraryAnytypePort(context: Context, private val pkg: String, pin: String?) : AnytypePort {
    private val context: Context = context.applicationContext ?: context
    private val bridge = AnytypeBridge(this.context, pkg, expectedCertSha256 = pin)

    override suspend fun connect(): AnytypeEndpoint {
        val endpoint = try {
            bridge.connect()
        } catch (e: BridgeException) {
            throw AnytypeFailure(codeOf(e))
        }
        return AnytypeEndpoint(endpoint.baseUrl, endpoint.apiKey)
    }

    override fun close() = bridge.close()

    /**
     * The death watch (Decision 5): the library keeps its binding private, so `linkToDeath` is
     * out of reach. This binds the same bind intent with no flags, so it never starts or keeps
     * Anytype alive; it only hears the service go away. A watch that cannot bind is logged and
     * watches nothing: a loss is then found at the next 401 or refused connect (`DESIGN` Risk 3).
     */
    override fun watch(onLost: () -> Unit): AutoCloseable {
        val watch = Watch(onLost)
        val bound = try {
            context.bindService(
                Intent(AnytypeBridge.BIND_ACTION).setPackage(pkg),
                0,
                ContextCompat.getMainExecutor(context),
                watch,
            )
        } catch (e: Exception) {
            Log.w(TAG, "anytype: the death watch did not bind: ${e.javaClass.simpleName}")
            false
        }
        if (!bound) {
            Log.w(TAG, "anytype: no death watch for $pkg")
            watch.close()
        }
        return watch
    }

    override fun approvalIntent(): Intent = bridge.approvalIntent()

    override fun approvalOptions(): ActivityOptionsCompat = bridge.approvalOptions()

    /** One watch binding; [onLost] runs at most once, and never after [close]. */
    private inner class Watch(private val onLost: () -> Unit) : ServiceConnection, AutoCloseable {
        @Volatile
        private var done = false

        @Volatile
        private var unbound = false

        override fun onServiceConnected(name: ComponentName?, service: IBinder?) {}

        override fun onServiceDisconnected(name: ComponentName?) = lost()

        override fun onBindingDied(name: ComponentName?) = lost()

        override fun onNullBinding(name: ComponentName?) = lost()

        private fun lost() {
            if (done) return
            done = true
            onLost()
        }

        override fun close() {
            done = true
            synchronized(this) {
                if (unbound) return
                unbound = true
            }
            try {
                context.unbindService(this)
            } catch (_: Exception) {
                // Never bound, or already unbound.
            }
        }
    }

    /** Makes [LibraryAnytypePort]s over [context] and lists the installed bridge apps. */
    class Factory(context: Context) : AnytypePortFactory {
        private val context: Context = context.applicationContext ?: context

        override fun find(pin: String?): List<String> = AnytypeBridge.findInstalled(context, pin)

        override fun create(pkg: String, pin: String?): AnytypePort = LibraryAnytypePort(context, pkg, pin)
    }

    companion object {
        private const val TAG = "Pidroid"

        /** The reply code Rust reads for each of the library's failures (`DESIGN` "Kotlin host"). */
        fun codeOf(e: BridgeException): Int = when (e) {
            is BridgeException.ApprovalRequired -> AnytypeHost.APPROVAL_REQUIRED
            is BridgeException.NotInstalled -> AnytypeHost.NOT_INSTALLED
            is BridgeException.Untrusted -> AnytypeHost.UNTRUSTED
            // 0 is success, never a failure's code.
            is BridgeException.Failed -> if (e.code == AnytypeHost.OK) AnytypeHost.INTERNAL else e.code
        }
    }
}
