package app.pidroid.signin

import android.content.Intent
import org.junit.Assert.assertEquals
import org.junit.Test

class SignInReturnTest {
    @Test
    fun returnIntentShape() {
        assertEquals(
            Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP,
            SignInReturn.flags(),
        )
        assertEquals("app.pidroid.MainActivity", SignInReturn.targetClassName())
    }
}
