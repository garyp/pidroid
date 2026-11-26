package app.pidroid.core

import android.content.Context
import android.util.Log

/**
 * What Rust calls in Kotlin. There is no catch-all here: an exception propagates to Rust,
 * which clears it and turns it into an error (`jni/bridge.rs`).
 */
class HostBridge(context: Context) {
    val context: Context = context.applicationContext

    /** Wraps [plain] (the data key) under Keystore key [alias], creating that key if missing. */
    fun wrapKey(alias: String, plain: ByteArray): ByteArray = KeystoreWrapper.wrap(alias, plain)

    /**
     * Unwraps [wrapped] under Keystore key [alias]; never creates a key. Rust zeroes the
     * returned array (the cipher's own output) as soon as it has copied it.
     */
    fun unwrapKey(alias: String, wrapped: ByteArray): ByteArray =
        KeystoreWrapper.unwrap(alias, wrapped)

    /** Carries out a wake plan; -1 is "none". Logs only until the lifecycle code (Task 8). */
    fun applyWake(service: Boolean, wakelockMs: Long, alarmAtMs: Long) {
        Log.i(TAG, "applyWake service=$service wakelockMs=$wakelockMs alarmAtMs=$alarmAtMs")
    }

    private companion object {
        const val TAG = "Pidroid"
    }
}
