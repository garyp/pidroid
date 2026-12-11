package app.pidroid.signin

import android.app.Application
import android.app.Notification
import android.content.Intent
import androidx.test.core.app.ApplicationProvider
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf

/**
 * Plan 2h Task 10 (C4), what the device self-test `signInService` checked: the sign-in service goes
 * foreground (its `sign-in` notification is posted) through the helper `HostChannel.openSignIn`
 * uses, and `endSignIn`'s stop ends it. `ShadowApplication` records the `startForegroundService`
 * and `stopService` calls and `ShadowService` the foreground notification (robolectric.org
 * "Shadows"); the service is run by hand (`Robolectric.buildService`).
 */
@RunWith(RobolectricTestRunner::class)
class SignInServiceTest {
    private val app: Application = ApplicationProvider.getApplicationContext()

    @After
    fun tearDown() {
        SignInService.stop(app)
    }

    @Test
    fun signInServiceGoesForegroundAndStops() {
        SignInService.start(app, "TestProvider")
        val started: Intent? = shadowOf(app).peekNextStartedService()
        assertNotNull("startForegroundService was not called", started)
        assertEquals(SignInService::class.java.name, started!!.component?.className)
        val controller = Robolectric.buildService(SignInService::class.java, started).create().startCommand(0, 0)
        assertTrue("the sign-in service is not running", SignInService.running)
        val n: Notification = shadowOf(controller.get()).lastForegroundNotification
        assertEquals(SignInService.CHANNEL, n.channelId)
        assertEquals("Signing in to TestProvider…", n.extras.getString(Notification.EXTRA_TITLE))
        SignInService.stop(app)
        assertFalse("the sign-in service still runs", SignInService.running)
        val stopped = shadowOf(app).nextStoppedService
        assertEquals("stopService was not called for the service", SignInService::class.java.name, stopped?.component?.className)
        controller.destroy()
        assertFalse(SignInService.running)
    }
}
