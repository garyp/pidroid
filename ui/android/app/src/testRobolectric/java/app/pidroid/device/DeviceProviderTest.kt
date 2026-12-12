package app.pidroid.device

import android.Manifest
import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import androidx.core.content.FileProvider
import androidx.test.core.app.ApplicationProvider
import app.pidroid.MainActivity
import app.pidroid.ResumedActivity
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import java.io.File

/**
 * [DeviceProvider]'s share, notify and open on the JVM: what the device self-tests
 * `share_builds_chooser`, `background_posts_notification`, `notify_opens_conversation`,
 * `open_builds_view_intent` and `distinct_pending_intents` checked.
 *
 * Robolectric's `ShadowNotificationManager` keeps the posted notifications, `ShadowPendingIntent`
 * (`savedIntent`, `isActivityIntent`, `requestCode`) the intents behind each `PendingIntent`, and
 * `ShadowApplication.grantPermissions` grants `POST_NOTIFICATIONS` (robolectric.org "Shadows").
 * The `FileProvider` is the manifest's own, so a share URI has the real authority.
 */
@RunWith(RobolectricTestRunner::class)
class DeviceProviderTest {
    private lateinit var ctx: Context
    private lateinit var nm: NotificationManager
    private val files = mutableListOf<File>()

    @Before
    fun setUp() {
        ctx = ApplicationProvider.getApplicationContext()
        shadowOf(ctx as android.app.Application).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        nm = ctx.getSystemService(NotificationManager::class.java)
        clearFileProviderCache()
    }

    /**
     * FileProvider caches its roots per authority in a static map, and each Robolectric test has
     * its own files directory: drop the cache so a test sees its own roots, and leaves none behind.
     */
    private fun clearFileProviderCache() {
        FileProvider::class.java.getDeclaredField("sCache").apply { isAccessible = true }
            .get(null).let { (it as MutableMap<*, *>).clear() }
    }

    @After
    fun tearDown() {
        clearFileProviderCache()
        files.forEach { it.delete() }
        nm.cancelAll()
    }

    /** A file in the VFS `/files` mount (`<filesDir>/pidroid/vfs/files`), for the share tests. */
    private fun shareFile(name: String): File =
        File(ctx.filesDir, "pidroid/vfs/files/$name").also {
            it.parentFile?.mkdirs()
            it.writeText("selftest share")
            files += it
        }

    private fun shareArgs(file: File): JSONObject =
        JSONObject().put("realPath", file.path).put("mime", "text/plain").put("name", file.name)

    /** The agent notifications showing now, by tag. */
    private fun agentNotifications(): Map<String, Notification> = nm.activeNotifications
        .filter { it.notification.channelId == DeviceProvider.CHANNEL }
        .associate { it.tag to it.notification }

    /** Runs [op] in the background path and returns the one agent notification it posted (tag, notification). */
    private fun postedBy(source: String, op: String, args: JSONObject, foreground: Boolean = false): Pair<String, Notification> {
        val before = agentNotifications().keys
        val out = DeviceSources.call(ctx, source, op, args, foreground)
        assertEquals("$source $op: $out", "notification", out.optString("shown"))
        val added = agentNotifications().filterKeys { it !in before }
        assertEquals("exactly one new notification of $op: ${agentNotifications().keys}", 1, added.size)
        return added.entries.single().toPair()
    }

    /** The PendingIntent a share notification tagged [tag] would carry: the chooser identified [tag]. */
    private fun chooserPending(tag: String): PendingIntent? = PendingIntent.getActivity(
        ctx,
        DeviceProvider.REQUEST,
        Intent(Intent.ACTION_CHOOSER).setIdentifier(tag),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_NO_CREATE,
    )

    /** The PendingIntent an agent notification opening [route] carries. */
    private fun routePending(route: String): PendingIntent? = PendingIntent.getActivity(
        ctx,
        DeviceProvider.REQUEST,
        DeviceProvider.openIntent(ctx, route),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_NO_CREATE,
    )

    /**
     * `buildShareIntent` gives a chooser whose inner ACTION_SEND carries the file as a
     * `FileProvider` URI (authority `<package>.files`) in its `ClipData`, with the read grant.
     */
    @Test
    fun shareBuildsChooser() {
        val file = shareFile("a.txt")
        val chooser = DeviceProvider.buildShareIntent(ctx, shareArgs(file))
        assertEquals(Intent.ACTION_CHOOSER, chooser.action)
        val inner = chooser.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)
        assertTrue("inner $inner", inner != null && inner.action == Intent.ACTION_SEND)
        assertEquals("text/plain", inner!!.type)
        val uri = inner.clipData?.getItemAt(0)?.uri
        assertEquals("ClipData URI $uri", "${ctx.packageName}.files", uri?.authority)
        assertEquals("app.pidroid.debug", ctx.packageName)
        assertTrue("no read grant: flags ${inner.flags}", inner.flags and Intent.FLAG_GRANT_READ_URI_PERMISSION != 0)
        // Text goes in EXTRA_TEXT; a file outside the provider's roots is refused.
        val text = DeviceProvider.buildShareIntent(ctx, JSONObject().put("text", "hello"))
            .getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)
        assertEquals("text extra ${text?.extras}", "hello", text?.getStringExtra(Intent.EXTRA_TEXT))
        val outside = File(ctx.filesDir, "pidroid/db/x.db")
        val refused = DeviceSources.call(ctx, "/device/share", "share", shareArgs(outside), foreground = false)
        assertTrue("shared a file outside the roots: $refused", refused.has("error"))
    }

    /** A bug report's share sets the chooser's subject; a share without one sets none. */
    @Test
    fun shareSubject() {
        val file = shareFile("s.txt")
        val with = DeviceProvider.buildShareIntent(ctx, shareArgs(file).put("subject", "PiDroid bug report: Trip"))
            .getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)
        assertEquals("PiDroid bug report: Trip", with?.getStringExtra(Intent.EXTRA_SUBJECT))
        val without = DeviceProvider.buildShareIntent(ctx, shareArgs(file))
            .getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)
        assertEquals(null, without?.getStringExtra(Intent.EXTRA_SUBJECT))
    }

    /** In the background, `share` posts one agent notification whose content intent is the chooser. */
    @Test
    fun backgroundPostsNotification() {
        val file = shareFile("b.txt")
        val (tag, n) = postedBy("/device/share", "share", shareArgs(file))
        assertTrue("tag $tag", tag.startsWith(DeviceProvider.SHARE_PREFIX) && tag.length == 6 + 16)
        assertEquals(DeviceProvider.CHANNEL, n.channelId)
        val open = n.contentIntent
        assertTrue("content intent $open", open != null && shadowOf(open).isActivityIntent && open.isImmutable)
        assertEquals(tag, shadowOf(open).savedIntent.identifier)
        assertEquals(Intent.ACTION_CHOOSER, shadowOf(open).savedIntent.action)
        assertEquals(
            "the content intent $open is not the chooser for $tag (${chooserPending(tag)}); showing: ${agentNotifications().keys}",
            chooserPending(tag),
            open,
        )
        // "Foreground" by the hint, but no app activity is resumed: nothing is started blind;
        // the share falls back to its notification.
        assertFalse("an app activity is resumed", ResumedActivity.any())
        val (fallback, _) = postedBy("/device/share", "share", shareArgs(file), foreground = true)
        assertTrue("fallback tag $fallback", fallback.startsWith(DeviceProvider.SHARE_PREFIX))
    }

    /**
     * `notify.post` posts on `agent_messages` (not the service's `agent`), at default importance,
     * marked "From the agent", and its tap opens route `chat:c1`.
     */
    @Test
    fun notifyOpensConversation() {
        val args = JSONObject().put("title", "Done").put("text", "All\nset").put("conversationId", "c1")
        val (_, n) = postedBy("/device/notify", "post", args)
        assertEquals("agent_messages", n.channelId)
        val channel = nm.getNotificationChannel("agent_messages")
        assertEquals(NotificationManager.IMPORTANCE_DEFAULT, channel?.importance)
        assertEquals("From the agent", n.extras.getCharSequence(Notification.EXTRA_SUB_TEXT)?.toString())
        assertEquals("Done", n.extras.getCharSequence(Notification.EXTRA_TITLE)?.toString())
        assertEquals("the content intent does not open chat:c1", routePending("chat:c1"), n.contentIntent)
        val saved = shadowOf(n.contentIntent).savedIntent
        assertEquals("chat:c1", saved.getStringExtra(MainActivity.EXTRA_ROUTE))
        assertEquals(MainActivity::class.java.name, saved.component?.className)
        assertEquals("chat:c1", DeviceProvider.openIntent(ctx, "chat:c1").getStringExtra(MainActivity.EXTRA_ROUTE))
        // F10 in Kotlin too: a title posing as PiDroid is refused.
        val posing = DeviceSources.call(ctx, "/device/notify", "post", JSONObject().put("title", "PiDroid asks: write").put("text", "x"), false)
        assertTrue("posted a PiDroid title: $posing", posing.has("error"))
    }

    /**
     * Task 15 (G2): a link of any scheme is `ACTION_VIEW` on its exact URI with only
     * `FLAG_ACTIVITY_NEW_TASK` (no grant flags, no component, no category; an `intent:` URI is
     * never parsed into one), and a scheme no app handles is the no-app error. Nothing is
     * launched: the one start tried has no app to go to.
     */
    @Test
    fun openBuildsViewIntent() {
        for (url in listOf("https://example.com/a?b=1", "tel:123", "intent://x#Intent;component=com.evil/.X;end")) {
            val i = DeviceProvider.viewIntent(url)
            assertEquals("$url: action (never ACTION_CALL)", Intent.ACTION_VIEW, i.action)
            assertEquals("$url: data", url, i.dataString)
            assertEquals("$url: flags ${Integer.toHexString(i.flags)}", Intent.FLAG_ACTIVITY_NEW_TASK, i.flags)
            assertTrue("$url: component ${i.component} package ${i.`package`}", i.component == null && i.`package` == null)
            assertNull("$url: categories", i.categories)
            assertNull("$url: extras", i.extras)
        }
        val url = "pidroid-nothing:x"
        val error = try {
            DeviceProvider.openWith(url) { throw ActivityNotFoundException("no activity") }
        } catch (e: ActivityNotFoundException) {
            e.message
        }
        assertEquals("No app on this device can open pidroid-nothing: links.", error)
        // `file:` is refused before any start.
        val file = try {
            DeviceProvider.openWith("file:///sdcard/x") { error("started a file: URI") }
            null
        } catch (e: ActivityNotFoundException) {
            e.message
        }
        assertEquals("No app on this device can open file: links.", file)
        // A handler that exists: the start gets exactly the VIEW intent.
        var started: Intent? = null
        assertTrue(DeviceProvider.openWith("https://example.com/") { started = it; true })
        assertEquals("https://example.com/", started?.dataString)
    }

    /** P0-2: each conversation's notification, and each background share, has its own PendingIntent. */
    @Test
    fun distinctPendingIntents() {
        val file = shareFile("c.txt")
        val (_, n1) = postedBy("/device/notify", "post", JSONObject().put("title", "One").put("text", "x").put("conversationId", "c1"))
        val (_, n2) = postedBy("/device/notify", "post", JSONObject().put("title", "Two").put("text", "x").put("conversationId", "c2"))
        assertNotEquals("c1 and c2 share a PendingIntent", n1.contentIntent, n2.contentIntent)
        assertEquals("c1's intent does not carry chat:c1", routePending("chat:c1"), n1.contentIntent)
        assertEquals("c2's intent does not carry chat:c2", routePending("chat:c2"), n2.contentIntent)
        assertEquals("chat:c1", shadowOf(n1.contentIntent).savedIntent.getStringExtra(MainActivity.EXTRA_ROUTE))
        assertEquals("chat:c2", shadowOf(n2.contentIntent).savedIntent.getStringExtra(MainActivity.EXTRA_ROUTE))
        val (t1, s1) = postedBy("/device/share", "share", shareArgs(file))
        val (t2, s2) = postedBy("/device/share", "share", shareArgs(file))
        assertNotEquals("two shares, one tag $t1", t1, t2)
        assertNotEquals("two shares share a PendingIntent", s1.contentIntent, s2.contentIntent)
        assertEquals("$t1's intent is not its chooser", chooserPending(t1), s1.contentIntent)
        assertEquals("$t2's intent is not its chooser", chooserPending(t2), s2.contentIntent)
        assertNotNull(chooserPending(t1))
    }
}
