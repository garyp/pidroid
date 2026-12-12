package app.pidroid.lifecycle

import android.app.AlarmManager
import android.content.Context
import android.content.Intent
import androidx.test.core.app.ApplicationProvider
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf

/**
 * [Waker] and [PlatformReceiver] on the JVM: what the device self-tests `boot_rearms_alarm` and
 * `alarm_without_core_disarms` checked. Robolectric's `ShadowAlarmManager` (`peekNextScheduledAlarm`),
 * `ShadowPendingIntent` (for the `FLAG_NO_CREATE`
 * lookup `Waker.isArmed` makes) and `ShadowService` / `ShadowApplication` stand in for the system
 * (robolectric.org "Shadows"). The service a real device would start is run by hand
 * (`Robolectric.buildService`), as Robolectric starts none on its own.
 */
@RunWith(RobolectricTestRunner::class)
class WakerReceiverTest {
    private lateinit var app: Context

    @Before
    fun setUp() {
        app = ApplicationProvider.getApplicationContext()
        Waker.apply(app, false, -1, -1)
    }

    @After
    fun tearDown() {
        Waker.apply(app, false, -1, -1)
    }

    private fun scheduledAt(): Long? =
        shadowOf(app.getSystemService(AlarmManager::class.java)).peekNextScheduledAlarm()?.triggerAtMs

    /**
     * Q13: an alarm stored in prefs `waker` is armed again by `BOOT_COMPLETED`, deterministic:
     * arm, cancel, put the time back in the prefs (as a reboot leaves them), deliver the boot.
     */
    @Test
    fun bootRearmsAlarm() {
        val at = System.currentTimeMillis() + 10 * 60_000
        Waker.apply(app, false, -1, at)
        assertEquals(at, Waker.armedAtMs(app))
        assertEquals(at, scheduledAt())
        Waker.apply(app, false, -1, -1)
        assertFalse("still armed after the cancel", Waker.isArmed(app))
        assertEquals("AlarmManager still holds it", null, scheduledAt())
        app.getSharedPreferences("waker", Context.MODE_PRIVATE).edit().putLong("alarmAtMs", at).commit()
        PlatformReceiver().onReceive(app, Intent(Intent.ACTION_BOOT_COMPLETED))
        assertTrue("BOOT_COMPLETED did not arm the alarm", Waker.isArmed(app))
        assertEquals(at, Waker.armedAtMs(app))
        assertEquals(at, scheduledAt())
    }

    /**
     * Review Focus 3, the alarm side: an alarm in a process whose core could not be installed
     * (its key file did not open) turns everything off and starts nothing, so no service, wakelock
     * or alarm is left on for good. Service, wakelock and alarm on, then the alarm delivered with
     * `coreReady = false`.
     */
    @Test
    fun alarmWithoutCoreDisarms() {
        Waker.apply(app, true, 60_000, System.currentTimeMillis() + 10 * 60_000)
        // The system would start the service the plan asked for; run it here.
        assertNotNull("the plan did not start the service", shadowOf(app as android.app.Application).peekNextStartedService())
        val service = Robolectric.buildService(AgentService::class.java).create().startCommand(0, 0)
        assertTrue("service, wakelock and alarm on", AgentService.running && Waker.wakelockHeld() && Waker.isArmed(app))
        PlatformReceiver.onAlarm(app, coreReady = false)
        assertFalse("the service still runs", AgentService.running)
        assertTrue("the service did not stop itself", shadowOf(service.get()).isStoppedBySelf)
        assertFalse("the wakelock is still held", Waker.wakelockHeld())
        assertFalse("the alarm is still armed", Waker.isArmed(app))
        assertEquals("AlarmManager still holds it", null, scheduledAt())
    }
}
