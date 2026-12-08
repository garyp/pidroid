package app.pidroid.signin

import app.pidroid.DebugHooks
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SignInUrlTest {
    @Test
    fun httpsAlways() {
        assertTrue(SignInUrl.allowed("https://openrouter.ai/auth?x=1", false))
    }

    @Test
    fun loopbackOnlyInDebug() {
        assertTrue(SignInUrl.allowed("http://127.0.0.1:8080/authorize", true))
        assertFalse(SignInUrl.allowed("http://127.0.0.1:8080/authorize", false))
        assertFalse(SignInUrl.allowed("http://127.0.0.1/authorize", true))
        assertFalse(SignInUrl.allowed("http://localhost:8080/", true))
    }

    @Test
    fun otherSchemesAndTricksRefused() {
        assertFalse(SignInUrl.allowed("http://example.com/", true))
        assertFalse(SignInUrl.allowed("intent://x#Intent;end", true))
        assertFalse(SignInUrl.allowed("file:///etc/passwd", true))
        assertFalse(SignInUrl.allowed("https://127.0.0.1@evil.com/", true))
        assertFalse(SignInUrl.allowed("not a url", true))
    }

    /**
     * W9 (FT#15): `openSignIn` takes its loopback allowance from `DebugHooks.signInTestHosts`, not
     * `FLAG_DEBUGGABLE`. The debug build's is true; the release source set's (not compiled into
     * this debug unit test) is read from its source and must be the literal `false`, which
     * refuses the mock's loopback sign-in host.
     */
    @Test
    fun release_hooks_refuse_test_hosts() {
        assertTrue(DebugHooks.signInTestHosts)
        val release = File("src/release/java/app/pidroid/DebugHooks.kt").readText()
        val values = Regex("""const val signInTestHosts: Boolean = (\w+)""").findAll(release).map { it.groupValues[1] }.toList()
        assertEquals(listOf("false"), values)
        assertFalse(SignInUrl.allowed("http://127.0.0.1:1455/oauth/authorize", values.single().toBooleanStrict()))
        assertTrue(SignInUrl.allowed("https://auth.openai.com/oauth/authorize", values.single().toBooleanStrict()))
        // The FLAG_DEBUGGABLE proxy is gone from the shared sources.
        assertFalse(File("src/main/java/app/pidroid/HostChannel.kt").readText().contains("FLAG_DEBUGGABLE"))
    }
}
