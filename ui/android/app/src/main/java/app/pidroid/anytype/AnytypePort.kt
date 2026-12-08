package app.pidroid.anytype

import android.content.Intent
import androidx.core.app.ActivityOptionsCompat

/**
 * The seam between PiDroid and the Anytype bridge client (`DESIGN` "The client library or the
 * raw AIDL"). [LibraryAnytypePort] implements it with the library, and is the only file in
 * `src/main` that names the library; [AnytypeHost] and its JUnit tests see only this.
 *
 * One port per bridge package and pin. The port keeps its binding after [connect] (Anytype
 * serves only while an app is bound) until [close].
 */
interface AnytypePort {
    /**
     * Binds the package (checking its signing certificate against the pin first) if needed, and
     * asks it for its endpoint. Throws [AnytypeFailure] with the reply code (`IApiBridge`'s 1–5,
     * or 100 not installed, 101 untrusted). Cancelling stops the wait and keeps the binding.
     */
    suspend fun connect(): AnytypeEndpoint

    /** Unbinds (a no-op when not bound). */
    fun close()

    /**
     * Watches the package's bridge service without keeping it alive (a binding with no flags,
     * Decision 5): [onLost] runs once the service disconnects, its binding dies or it answers
     * with no binder. Closing the result unbinds the watch; [onLost] does not run after that.
     */
    fun watch(onLost: () -> Unit): AutoCloseable

    /** The intent that opens the package's approval screen. */
    fun approvalIntent(): Intent

    /** The options to start [approvalIntent] with (they share PiDroid's identity on API 34+). */
    fun approvalOptions(): ActivityOptionsCompat
}

/** Makes ports and lists the installed bridge apps (preflight F2). */
interface AnytypePortFactory {
    /** The packages that expose the bridge and, when [pin] is not null, are signed with it. */
    fun find(pin: String?): List<String>

    /** A port for [pkg], which binds only when the package is signed with [pin]. */
    fun create(pkg: String, pin: String?): AnytypePort
}

/** A connect the bridge refused or could not answer; [code] is the reply code Rust reads. */
class AnytypeFailure(val code: Int) : Exception("Anytype bridge failed ($code)")

/**
 * A connect's answer. [apiKey] is handed to Rust and nowhere else: [toString] leaves it out,
 * so logging an endpoint leaks no key.
 */
class AnytypeEndpoint(val baseUrl: String, val apiKey: String) {
    override fun toString(): String = "AnytypeEndpoint(baseUrl=$baseUrl, apiKey=<redacted>)"
}
