package app.pidroid.core

import android.content.Context
import app.pidroid.lifecycle.Waker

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

    /** Carries out a wake plan ([Waker.apply]); -1 is "none". Called on every change and tick. */
    fun applyWake(service: Boolean, wakelockMs: Long, alarmAtMs: Long) {
        Waker.apply(context, service, wakelockMs, alarmAtMs)
    }
}
