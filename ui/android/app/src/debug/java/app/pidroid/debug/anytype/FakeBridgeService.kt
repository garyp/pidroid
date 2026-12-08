package app.pidroid.debug.anytype

import android.app.Service
import android.content.Intent
import android.os.IBinder
import android.os.RemoteException
import android.util.Log
import app.pidroid.debug.DebugNative
import io.anytype.apibridge.ApiEndpoint
import io.anytype.apibridge.IApiBridge
import io.anytype.apibridge.IConnectCallback
import kotlin.concurrent.thread
import org.json.JSONObject

/**
 * Debug build only (journey J47): a fake Anytype bridge in PiDroid's own APK, on the bind action
 * `io.anytype.apibridge.BIND`. It is signed with the debug key, which the debug core adds to the
 * Anytype pins (`DebugHooks.anytypeTestPin`), so `findInstalled` finds PiDroid itself; the
 * release pin never matches it.
 *
 * It speaks the library's own AIDL ([IApiBridge] version 3). [IApiBridge.connect] answers
 * `APPROVAL_REQUIRED` until [FakeApprovalActivity] approved, then `OK` with the base URL and key
 * of the fake's loopback MCP server. Everything else (the server, its key, the approved flag,
 * the port rotation) is in Rust (`core/pidroid-core/src/anytype/fake.rs`, debug op `anytypeFake`).
 */
class FakeBridgeService : Service() {
    private val binder = object : IApiBridge.Stub() {
        override fun version(): Int = IApiBridge.VERSION

        // Oneway: in this process a call runs on the caller's thread (the main thread, from the
        // library), so the answer, which may start the server, comes from a thread of its own.
        override fun connect(callback: IConnectCallback?) {
            val cb = callback ?: return
            thread(name = "anytype-fake-connect") {
                val endpoint = answer()
                try {
                    cb.onResult(endpoint)
                } catch (e: RemoteException) {
                    Log.w(TAG, "anytype fake: the connect callback failed: $e")
                }
            }
        }
    }

    override fun onBind(intent: Intent?): IBinder = binder

    companion object {
        private const val TAG = "Pidroid"

        /** The reply of one connect: approval needed, the endpoint, or `INTERNAL` on a failure. */
        private fun answer(): ApiEndpoint = try {
            val status = fake("status")
            if (!status.optBoolean("approved")) {
                ApiEndpoint(IApiBridge.APPROVAL_REQUIRED, null, null)
            } else {
                val start = fake("start")
                ApiEndpoint(IApiBridge.OK, start.getString("baseUrl"), start.getString("key"))
            }
        } catch (e: Exception) {
            Log.w(TAG, "anytype fake: ${e.message}")
            ApiEndpoint(IApiBridge.INTERNAL, null, null)
        }

        /** Runs debug op `anytypeFake {op}`; throws on its `{"error"}`. */
        fun fake(op: String): JSONObject {
            val out = JSONObject(DebugNative.debugCall("anytypeFake", JSONObject().put("op", op).toString()))
            out.optString("error").takeIf { it.isNotEmpty() }?.let { throw IllegalStateException("$op: $it") }
            return out
        }
    }
}
