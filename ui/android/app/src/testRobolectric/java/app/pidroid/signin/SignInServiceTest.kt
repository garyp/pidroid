package app.pidroid.signin

import android.app.Application
import android.app.Notification
import android.app.NotificationManager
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
        // The service's statics outlive a test: put them back.
        val c = SignInService::class.java
        for ((name, value) in listOf("instance" to null, "stopRequested" to false, "starting" to false)) {
            c.getDeclaredField(name).apply { isAccessible = true }.set(null, value)
        }
    }

    private fun signInNotifications() = app.getSystemService(NotificationManager::class.java).activeNotifications
        .filter { it.notification.channelId == SignInService.CHANNEL }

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
        assertEquals("the foreground notification is not showing", 1, signInNotifications().size)
        SignInService.stop(app)
        assertFalse("the sign-in service still runs", SignInService.running)
        // A real service's stop removes its foreground notification; Robolectric does not, so
        // `destroy` below stands in and the shade must hold none then.
        val stopped = shadowOf(app).nextStoppedService
        assertEquals("stopService was not called for the service", SignInService::class.java.name, stopped?.component?.className)
        controller.destroy()
        assertFalse(SignInService.running)
        assertTrue("the sign-in notification is still posted: ${signInNotifications()}", signInNotifications().isEmpty())
    }
}
