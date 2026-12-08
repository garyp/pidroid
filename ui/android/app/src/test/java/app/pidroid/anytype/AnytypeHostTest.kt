package app.pidroid.anytype

import android.content.Intent
import androidx.core.app.ActivityOptionsCompat
import kotlinx.coroutines.awaitCancellation
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** [AnytypeHost] against a fake [AnytypePortFactory]: no Android framework call (preflight F2). */
class AnytypeHostTest {
    private val pin = "aa".repeat(32)

    /** A port whose connect runs [answer]; records closes and its watches. */
    private class FakePort(val pkg: String, val pin: String?, var answer: suspend () -> AnytypeEndpoint) : AnytypePort {
        var closes = 0
        val watches = mutableListOf<FakeWatch>()

        override suspend fun connect(): AnytypeEndpoint = answer()

        override fun close() {
            closes++
        }

        override fun watch(onLost: () -> Unit): AutoCloseable = FakeWatch(onLost).also { watches += it }

        override fun approvalIntent(): Intent = throw UnsupportedOperationException()

        override fun approvalOptions(): ActivityOptionsCompat = throw UnsupportedOperationException()
    }

    private class FakeWatch(val onLost: () -> Unit) : AutoCloseable {
        var closed = false

        /** The bridge service went away. */
        fun disconnect() {
            if (!closed) onLost()
        }

        override fun close() {
            closed = true
        }
    }

    private class FakeFactory(
        var installed: Map<String?, List<String>> = emptyMap(),
        var answer: suspend () -> AnytypeEndpoint = { AnytypeEndpoint("http://127.0.0.1:31009", "key-1") },
    ) : AnytypePortFactory {
        val finds = mutableListOf<String?>()
        val ports = mutableListOf<FakePort>()

        override fun find(pin: String?): List<String> {
            finds += pin
            return installed[pin].orEmpty()
        }

        override fun create(pkg: String, pin: String?): AnytypePort = FakePort(pkg, pin, answer).also { ports += it }
    }

    private fun host(factory: FakeFactory, lost: MutableList<String> = mutableListOf()) =
        AnytypeHost(factory, onLost = { lost += it })

    @Test
    fun codes_for_each_exception() {
        // ApprovalRequired, NotInstalled, Untrusted, then Failed(1..4), as LibraryAnytypePort.codeOf maps them.
        for (code in listOf(5, 100, 101, 1, 2, 3, 4)) {
            val factory = FakeFactory(answer = { throw AnytypeFailure(code) })
            val reply = host(factory).connect("io.anytype.app", pin, 1_000)
            assertEquals(code, reply.code)
            assertNull(reply.baseUrl)
            assertNull(reply.apiKey)
            assertTrue("no watch after a failure", factory.ports.single().watches.isEmpty())
        }
        val factory = FakeFactory()
        val ok = host(factory).connect("io.anytype.app", pin, 1_000)
        assertEquals(0, ok.code)
        assertEquals("http://127.0.0.1:31009", ok.baseUrl)
        assertEquals("key-1", ok.apiKey)
        val port = factory.ports.single()
        assertEquals("io.anytype.app", port.pkg)
        assertEquals(pin, port.pin)
    }

    @Test
    fun timeout_is_code_4() {
        val factory = FakeFactory(answer = { awaitCancellation() })
        val reply = host(factory).connect("io.anytype.app", pin, 50)
        assertEquals(4, reply.code)
        assertNull(reply.apiKey)
        assertTrue(factory.ports.single().watches.isEmpty())
    }

    @Test
    fun close_closes_port_and_watch() {
        val factory = FakeFactory()
        val host = host(factory)
        host.connect("io.anytype.app", pin, 1_000)
        // A second connect (the port check) keeps the port and its one watch.
        host.connect("io.anytype.app", pin, 1_000)
        val port = factory.ports.single()
        val watch = port.watches.single()
        assertFalse(watch.closed)
        host.close("io.anytype.app")
        assertEquals(1, port.closes)
        assertTrue(watch.closed)
        // Closing again is a no-op; the next connect binds a new port.
        host.close("io.anytype.app")
        assertEquals(1, port.closes)
        host.connect("io.anytype.app", pin, 1_000)
        assertEquals(2, factory.ports.size)
    }

    @Test
    fun lost_calls_the_seam() {
        val factory = FakeFactory()
        val lost = mutableListOf<String>()
        val host = host(factory, lost)
        host.connect("io.anytype.app", pin, 1_000)
        val watch = factory.ports.single().watches.single()
        watch.disconnect()
        assertEquals(listOf("io.anytype.app"), lost)
        assertTrue("a fired watch ends", watch.closed)
        // Reported once; the next good connect starts a new watch.
        watch.onLost()
        assertEquals(1, lost.size)
        host.connect("io.anytype.app", pin, 1_000)
        assertEquals(2, factory.ports.single().watches.size)
        // A closed host reports nothing.
        val second = factory.ports.single().watches.last()
        host.close("io.anytype.app")
        second.onLost()
        assertEquals(1, lost.size)
    }

    @Test
    fun only_rust_pins_checked() {
        val factory = FakeFactory(
            installed = mapOf(
                pin to listOf("io.anytype.app"),
                null to listOf("io.anytype.app", "com.example.fake"),
            ),
        )
        val found = host(factory).find(listOf(pin))
        assertEquals(listOf(pin, null), factory.finds)
        assertEquals(listOf(AnytypeHost.Trusted("io.anytype.app", pin)), found.trusted)
        assertEquals(listOf("com.example.fake"), found.untrusted)
        // No pin from Rust: every bridge app is untrusted.
        factory.finds.clear()
        val none = host(factory).find(emptyList())
        assertEquals(listOf<String?>(null), factory.finds)
        assertTrue(none.trusted.isEmpty())
        assertEquals(listOf("io.anytype.app", "com.example.fake"), none.untrusted)
    }

    @Test
    fun find_caps_each_list() {
        val many = (1..20).map { "com.example.a$it" }
        val factory = FakeFactory(installed = mapOf(pin to many, null to many + (1..20).map { "com.example.b$it" }))
        val found = host(factory).find(listOf(pin))
        assertEquals(AnytypeHost.MAX_FOUND, found.trusted.size)
        assertEquals(AnytypeHost.MAX_FOUND, found.untrusted.size)
        assertTrue(found.untrusted.all { it.startsWith("com.example.b") })
    }

    @Test
    fun new_pin_replaces_port() {
        val factory = FakeFactory()
        val host = host(factory)
        host.connect("io.anytype.app", pin, 1_000)
        host.connect("io.anytype.app", "bb".repeat(32), 1_000)
        assertEquals(2, factory.ports.size)
        assertEquals(1, factory.ports[0].closes)
        assertTrue(factory.ports[0].watches.single().closed)
    }

    @Test
    fun reply_to_string_redacts_key() {
        val reply = AnytypeReply(0, "http://127.0.0.1:31009", "secret-key-123")
        val text = reply.toString()
        assertFalse(text, text.contains("secret-key-123"))
        assertTrue(text, text.contains("<redacted>"))
        assertTrue(text, text.contains("http://127.0.0.1:31009"))
        val endpoint = AnytypeEndpoint("http://127.0.0.1:31009", "secret-key-123").toString()
        assertFalse(endpoint, endpoint.contains("secret-key-123"))
    }
}
