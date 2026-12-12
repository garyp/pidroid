package app.pidroid.signin

import org.junit.Assert.assertEquals
import org.junit.Test

class SignInServiceStateTest {
    @Test
    fun startGoesForeground() {
        val s = SignInServiceState()
        assertEquals(SignInServiceState.Action.Foreground("OpenRouter"), s.start("OpenRouter"))
        assertEquals(true, s.running)
    }

    @Test
    fun endStops() {
        val s = SignInServiceState()
        s.start("OpenRouter")
        assertEquals(SignInServiceState.Action.Stop, s.end())
        assertEquals(false, s.running)
    }

    @Test
    fun timeoutStops() {
        val s = SignInServiceState()
        s.start("ChatGPT")
        assertEquals(SignInServiceState.Action.Stop, s.timeout())
        assertEquals(false, s.running)
    }

    @Test
    fun endAfterTimeoutIsNoop() {
        val s = SignInServiceState()
        s.start("ChatGPT")
        s.timeout()
        assertEquals(null, s.end())
        assertEquals(null, s.timeout())
    }
}
