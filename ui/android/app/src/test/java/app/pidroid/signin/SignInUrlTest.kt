package app.pidroid.signin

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
}
