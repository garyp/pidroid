package app.pidroid.anytype

import app.pidroid.core.Native
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull

/**
 * The Android side of the Anytype bridge, one per process (`HostBridge` holds it; `DESIGN`
 * "Kotlin host"). Rust drives it: [find], [connect] and [close] are its `AnytypeHost` upcalls,
 * each called on a blocking thread. Kotlin binds and reports; the pins, the state and every
 * decision are Rust's. Free of Android and library types (preflight F2): it sees the bridge only
 * through [AnytypePortFactory], so JUnit tests drive it with a fake.
 *
 * One port per package, kept (with its binding) from the first [connect] until [close]. After a
 * successful connect a death watch ([AnytypePort.watch], Decision 5) reports the binding's loss
 * to [onLost] (`Native.anytypeLost`), once per watch.
 *
 * Threading (preflight F7): the library runs on the main looper, and the watch reports there.
 * No lock here is held across a port call that may wait (a connect), so a loss reported on the
 * main thread never waits for a connect that waits for the main thread.
 *
 * The key: [connect] returns it to Rust in [AnytypeReply] and keeps no copy. Nothing here logs.
 */
class AnytypeHost(
    private val ports: AnytypePortFactory,
    private val onLost: (String) -> Unit = Native::anytypeLost,
) {
    /** A package's port, the pin it was made with, and its death watch while one runs. */
    private class Bound(val pin: String?, val port: AnytypePort) {
        var watch: WatchSlot? = null
    }

    /** One death watch; [handle] is the port's, set once its bind returned. */
    private class WatchSlot {
        var handle: AutoCloseable? = null
        var fired = false
    }

    private val lock = Any()
    private val bound = HashMap<String, Bound>()

    /** A find's answer: each trusted package with the pin that matched it, and the untrusted. */
    data class Found(val trusted: List<Trusted>, val untrusted: List<String>)

    /** [pkg] is signed with [pin]. */
    data class Trusted(val pkg: String, val pin: String)

    /**
     * The installed bridge apps for [pins] (the ones Rust passed; Kotlin keeps none): one
     * library lookup per pin and one without a pin. `untrusted` lists the packages that expose
     * the bridge but match no pin. A package two pins match is listed with the first. Each
     * list holds at most [MAX_FOUND] packages, as Rust accepts.
     */
    fun find(pins: List<String>): Found {
        val trusted = LinkedHashMap<String, String>()
        for (pin in pins) {
            for (pkg in ports.find(pin)) trusted.putIfAbsent(pkg, pin)
        }
        val untrusted = ports.find(null).distinct().filter { it !in trusted }
        return Found(
            trusted.entries.take(MAX_FOUND).map { Trusted(it.key, it.value) },
            untrusted.take(MAX_FOUND),
        )
    }

    /**
     * Binds [pkg] (checked against [pin]) and asks it for its endpoint, waiting at most
     * [timeoutMs]. Blocks: never call it on the main thread. The reply's code is 0 with the URL
     * and key, the bridge's failure code, or [INTERNAL] when the wait timed out. On success the
     * death watch starts, unless one already runs for this port.
     */
    fun connect(pkg: String, pin: String, timeoutMs: Long): AnytypeReply {
        val port = portFor(pkg, pin)
        val endpoint: AnytypeEndpoint? = try {
            runBlocking { withTimeoutOrNull(timeoutMs) { port.connect() } }
        } catch (e: AnytypeFailure) {
            return AnytypeReply(e.code, null, null)
        }
        if (endpoint == null) return AnytypeReply(INTERNAL, null, null)
        startWatch(pkg, port)
        return AnytypeReply(OK, endpoint.baseUrl, endpoint.apiKey)
    }

    /** Stops [pkg]'s death watch and unbinds its port (a no-op when none). */
    fun close(pkg: String) {
        val b = synchronized(lock) { bound.remove(pkg) } ?: return
        release(b)
    }

    /** [pkg]'s port for [pin]: the kept one, or a new one (a port made with another pin is closed). */
    private fun portFor(pkg: String, pin: String): AnytypePort {
        var old: Bound? = null
        val port = synchronized(lock) {
            val b = bound[pkg]
            if (b != null && b.pin == pin) return@synchronized b.port
            old = b
            ports.create(pkg, pin).also { bound[pkg] = Bound(pin, it) }
        }
        old?.let(::release)
        return port
    }

    /** Starts a watch on [port] while it is still [pkg]'s and none runs. */
    private fun startWatch(pkg: String, port: AnytypePort) {
        val slot = WatchSlot()
        synchronized(lock) {
            val b = bound[pkg]
            if (b == null || b.port !== port || b.watch != null) return
            b.watch = slot
        }
        val handle = port.watch { watchFired(pkg, slot) }
        val closeNow = synchronized(lock) {
            slot.handle = handle
            // Fired during the bind, or the port was closed meanwhile.
            slot.fired || bound[pkg]?.watch !== slot
        }
        if (closeNow) handle.close()
    }

    /** [slot]'s watch saw the binding go: it ends, and Rust hears of the loss once. */
    private fun watchFired(pkg: String, slot: WatchSlot) {
        val handle = synchronized(lock) {
            if (slot.fired) return
            slot.fired = true
            val b = bound[pkg]
            if (b?.watch !== slot) return
            b.watch = null
            slot.handle
        }
        handle?.close()
        onLost(pkg)
    }

    private fun release(b: Bound) {
        val handle = synchronized(lock) {
            val slot = b.watch
            b.watch = null
            slot?.fired = true
            slot?.handle
        }
        handle?.close()
        b.port.close()
    }

    companion object {
        /** The reply codes (Rust's `anytype::code`). */
        const val OK = 0

        /** Also this host's own timeout. */
        const val INTERNAL = 4
        const val APPROVAL_REQUIRED = 5
        const val NOT_INSTALLED = 100
        const val UNTRUSTED = 101

        /** Most packages in each list of a find answer (Rust's `MAX_FOUND`). */
        const val MAX_FOUND = 16
    }
}

/**
 * A connect's answer, read by Rust through its fields: [code], and on 0 [baseUrl] and [apiKey].
 * [toString] leaves the key out.
 */
class AnytypeReply(@JvmField val code: Int, @JvmField val baseUrl: String?, @JvmField val apiKey: String?) {
    override fun toString(): String =
        "AnytypeReply(code=$code, baseUrl=$baseUrl, apiKey=${if (apiKey == null) "null" else "<redacted>"})"
}
