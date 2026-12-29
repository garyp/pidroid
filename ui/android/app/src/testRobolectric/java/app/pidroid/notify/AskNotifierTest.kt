package app.pidroid.notify

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.os.Looper
import androidx.core.app.NotificationCompat
import androidx.test.core.app.ApplicationProvider
import app.pidroid.MainActivity
import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import java.time.Duration

/**
 * [AskNotifier] on the JVM. Robolectric's `ShadowNotificationManager` keeps the active notifications
 * (`getActiveNotifications`, `notify`, `cancel`) and `ShadowPendingIntent` the intents behind each
 * `PendingIntent` (robolectric.org "Shadows"; the javadoc of
 * `org.robolectric.shadows.ShadowNotificationManager` and `ShadowPendingIntent`).
 *
 * Android 16's `NotificationManagerService` rewrites the silent group when it posts
 * (`fixSilentGroup`); Robolectric does not, so the silent mark is read as `NotificationCompat.setSilent`
 * writes it: group [NotificationCompat.GROUP_KEY_SILENT] and `GROUP_ALERT_SUMMARY`.
 *
 * [AskNotifier] is one per process and keeps the tags that have alerted, so each test uses its own tags.
 */
@RunWith(RobolectricTestRunner::class)
class AskNotifierTest {
    private lateinit var ctx: Context
    private lateinit var nm: NotificationManager

    @Before
    fun setUp() {
        ctx = ApplicationProvider.getApplicationContext()
        nm = ctx.getSystemService(NotificationManager::class.java)
        post()
    }

    @After
    fun tearDown() {
        post()
    }

    /** An alert as Rust's `waker::Alert` serializes it. */
    private fun alert(
        tag: String,
        channel: String,
        title: String,
        text: String,
        route: String,
        publicTitle: String? = null,
        public: Boolean = false,
        actions: List<String> = emptyList(),
    ): JSONObject = JSONObject()
        .put("tag", tag)
        .put("channel", channel)
        .put("title", title)
        .put("text", text)
        .put("publicTitle", publicTitle ?: JSONObject.NULL)
        .put("public", public)
        .put("route", route)
        .put("actions", JSONArray(actions))

    private fun approval(id: String, actions: List<String> = listOf("allow-once", "deny")): JSONObject = alert(
        id, "approvals", "PiDroid asks: write", "Write files at /files/notes.md", "inbox",
        publicTitle = "PiDroid needs your approval", actions = actions,
    )

    private fun summary(more: Int): JSONObject = alert(
        AskNotifier.MORE_TAG, "approvals", "$more more approvals waiting", "Open the Inbox to answer them.", "inbox",
        public = true,
    )

    private fun dialog(tag: String, conversation: String, title: String = "Assistant has a question"): JSONObject =
        alert(tag, "questions", title, "Open PiDroid to answer.", "chat:$conversation")

    private fun review(tag: String): JSONObject = alert(
        tag, "reviews", "PiDroid asks for your review", "Extension plan-notes", "inbox",
        publicTitle = "PiDroid has something for you to review",
    )

    private fun json(vararg alerts: JSONObject): String = JSONArray(alerts.toList()).toString()

    private fun post(vararg alerts: JSONObject, foreground: Boolean = false) =
        AskNotifier.post(ctx, json(*alerts), foreground)

    /** The notifications showing now, by tag. */
    private fun shown(): Map<String, Notification> = nm.activeNotifications.associate { it.tag to it.notification }

    private fun isSilent(n: Notification): Boolean =
        n.group == NotificationCompat.GROUP_KEY_SILENT && n.groupAlertBehavior == Notification.GROUP_ALERT_SUMMARY

    private fun title(n: Notification?): String? = n?.extras?.getCharSequence(Notification.EXTRA_TITLE)?.toString()

    private fun text(n: Notification?): String? = n?.extras?.getCharSequence(Notification.EXTRA_TEXT)?.toString()

    private fun actionTitles(n: Notification): List<String> = n.actions.orEmpty().map { it.title.toString() }

    private fun posted(a: JSONObject): Notification {
        post(a)
        return shown().getValue(a.getString("tag"))
    }

    /** The route a tap on [n] opens the app with. */
    private fun route(n: Notification): String? {
        val open = n.contentIntent
        assertTrue("content intent $open", open != null && open.isImmutable && shadowOf(open).isActivityIntent)
        return shadowOf(open).savedIntent.getStringExtra(MainActivity.EXTRA_ROUTE)
    }

    /**
     * [action] answers approval [id] with [allow] (and [site]): unlock required, and an immutable
     * broadcast `PendingIntent` to the explicit [ApprovalReceiver] intent, the one the same request
     * code and intent look up again.
     */
    private fun checkAnswerAction(action: Notification.Action, id: String, allow: Boolean, site: Boolean = false) {
        val title = action.title.toString()
        assertTrue("$title does not require unlock", action.isAuthenticationRequired)
        val pi = action.actionIntent
        assertTrue("$title: the PendingIntent is mutable", pi.isImmutable)
        assertTrue("$title: the PendingIntent is not a broadcast", shadowOf(pi).isBroadcastIntent)
        val intent = AskNotifier.answerIntent(ctx, id, allow, site)
        assertEquals("$title: intent for ${intent.component}", ApprovalReceiver::class.java.name, intent.component?.className)
        val saved = shadowOf(pi).savedIntent
        assertEquals(ApprovalReceiver::class.java.name, saved.component?.className)
        assertEquals(intent.identifier, saved.identifier)
        assertEquals(id, saved.getStringExtra(AskNotifier.EXTRA_ID))
        assertEquals(allow, saved.getBooleanExtra(AskNotifier.EXTRA_ALLOW, !allow))
        assertEquals(site, saved.getBooleanExtra(AskNotifier.EXTRA_SITE, !site))
        assertEquals(AskNotifier.requestCode(id, allow, site), shadowOf(pi).requestCode)
        val same = PendingIntent.getBroadcast(
            ctx,
            AskNotifier.requestCode(id, allow, site),
            intent,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_NO_CREATE,
        )
        assertNotNull("$title: no PendingIntent for ($id, $allow, $site)", same)
        assertEquals("$title: not the PendingIntent for ($id, $allow, $site)", pi, same)
    }

    @Test
    fun approvalActionsRequireUnlock() {
        val n = posted(approval("apr_test"))
        assertEquals("approvals", n.channelId)
        assertEquals("PiDroid asks: write", title(n))
        // The whole sentence can be read before it is answered from the shade.
        assertEquals("Write files at /files/notes.md", n.extras.getCharSequence(Notification.EXTRA_BIG_TEXT)?.toString())
        val actions = n.actions.toList()
        assertEquals(listOf("Allow once", "Deny"), actionTitles(n))
        checkAnswerAction(actions[0], "apr_test", allow = true)
        checkAnswerAction(actions[1], "apr_test", allow = false)
        assertNotEquals(AskNotifier.requestCode("apr_test", true), AskNotifier.requestCode("apr_test", false))
        assertEquals("inbox", route(n))
        // The lock screen shows the public version only: no tool name or parameters.
        assertEquals(Notification.VISIBILITY_PRIVATE, n.visibility)
        assertEquals("PiDroid needs your approval", title(n.publicVersion))
        assertNull(text(n.publicVersion))

        val denyOnly = posted(approval("apr_grant", actions = listOf("deny")))
        assertEquals(listOf("Deny"), actionTitles(denyOnly))
        checkAnswerAction(denyOnly.actions[0], "apr_grant", allow = false)

        // A web page request: "Allow site for 1 hour" between the two, with its own request code.
        val page = posted(approval("apr_page", actions = listOf("allow-once", "allow-site", "deny")))
        val three = page.actions.toList()
        assertEquals(listOf("Allow once", "Allow site for 1 hour", "Deny"), actionTitles(page))
        checkAnswerAction(three[0], "apr_page", allow = true)
        checkAnswerAction(three[1], "apr_page", allow = true, site = true)
        checkAnswerAction(three[2], "apr_page", allow = false)
        val codes = listOf(
            AskNotifier.requestCode("apr_page", true),
            AskNotifier.requestCode("apr_page", true, site = true),
            AskNotifier.requestCode("apr_page", false),
        )
        assertEquals("request codes $codes", 3, codes.toSet().size)
        assertEquals("site-1h", ApprovalReceiver.scope(allow = true, site = true))
        assertEquals("once", ApprovalReceiver.scope(allow = true, site = false))
        assertEquals("once", ApprovalReceiver.scope(allow = false, site = false))
    }

    @Test
    fun aDialogOpensItsConversationAndOffersNoAction() {
        val n = posted(dialog("7:1", "2"))
        assertEquals("questions", n.channelId)
        assertEquals("Assistant has a question", title(n))
        assertEquals("Open PiDroid to answer.", text(n))
        assertTrue(n.actions.isNullOrEmpty())
        assertEquals("chat:2", route(n))
        // Without a public version Android writes the lock screen's.
        assertEquals(Notification.VISIBILITY_PRIVATE, n.visibility)
        assertNull(n.publicVersion)
    }

    /** The card must be read before Install, so the notification only leads to it. */
    @Test
    fun aReviewOpensTheInboxAndOffersNoAction() {
        val n = posted(review("review-a:0"))
        assertEquals("reviews", n.channelId)
        assertEquals("PiDroid asks for your review", title(n))
        assertEquals("Extension plan-notes", text(n))
        assertTrue(n.actions.isNullOrEmpty())
        assertEquals("inbox", route(n))
        // The lock screen does not name the extension.
        assertEquals(Notification.VISIBILITY_PRIVATE, n.visibility)
        assertEquals("PiDroid has something for you to review", title(n.publicVersion))
        assertNull(text(n.publicVersion))
    }

    /** Each attempt to install has its own tag: a failure sounds although the review did before. */
    @Test
    fun aFailedReviewAlertsAgain() {
        assertFalse("the first is silent", isSilent(posted(review("review-b:0"))))
        // Being applied: nothing is asked.
        post()
        assertTrue(shown().isEmpty())
        val failed = alert(
            "review-b:1", "reviews", "An extension wasn't installed", "Open PiDroid to see why: plan-notes", "inbox",
            publicTitle = "PiDroid has something for you to review",
        )
        assertFalse("the failure is silent", isSilent(posted(failed)))
        assertEquals(setOf("review-b:1"), shown().keys)
    }

    /** A review makes a sound and does not pop up: it holds nothing up. */
    @Test
    fun theReviewsChannelDoesNotPopUp() {
        post(review("review-c:0"))
        val c = nm.getNotificationChannel("reviews")
        assertEquals("Reviews", c.name.toString())
        assertEquals(NotificationManager.IMPORTANCE_DEFAULT, c.importance)
    }

    /** Alerts that open different places keep their own intents: Android compares them without extras. */
    @Test
    fun eachRouteHasItsOwnIntent() {
        post(dialog("20:1", "4"), dialog("21:1", "5"), approval("apr_route"))
        assertEquals("chat:4", route(shown().getValue("20:1")))
        assertEquals("chat:5", route(shown().getValue("21:1")))
        assertEquals("inbox", route(shown().getValue("apr_route")))
    }

    /** The user's settings hang on the ids and names. */
    @Test
    fun theChannelsKeepTheirIdsAndNames() {
        post(dialog("22:1", "4"), approval("apr_channel"))
        for ((id, name) in mapOf("approvals" to "Approvals", "questions" to "Questions")) {
            val c = nm.getNotificationChannel(id)
            assertEquals(name, c.name.toString())
            assertEquals(NotificationManager.IMPORTANCE_HIGH, c.importance)
        }
    }

    @Test
    fun shownOnlyInBackground() {
        val both = arrayOf(approval("apr_bg"), dialog("8:1", "3"))
        val tags = setOf("apr_bg", "8:1")
        post(*both, foreground = true)
        assertTrue("shown in the foreground: ${shown().keys}", shown().isEmpty())
        post(*both)
        assertEquals("one notification per alert in the background", tags, shown().keys)
        assertTrue("a first post is silent", shown().values.none { isSilent(it) })
        assertTrue("not marked as alerted", tags.all { AskNotifier.hasAlerted(it) })
        // Swiped away, then a background switch: shown again, silently.
        nm.cancel("apr_bg", 1)
        assertEquals(setOf("8:1"), shown().keys)
        post(*both, foreground = true)
        post(*both)
        assertEquals(tags, shown().keys)
        assertTrue("the re-post alerts again", isSilent(shown().getValue("apr_bg")))
        // One was answered: its notification goes, the other kind's stays.
        post(dialog("8:1", "3"))
        assertEquals(setOf("8:1"), shown().keys)
        post(*both, foreground = true)
        assertTrue("shown after a return to the foreground", shown().isEmpty())
        // An alert that left the list and came back has alerted before.
        post(*both)
        assertTrue("a returning alert sounds again", shown().values.all { isSilent(it) })
        // The agent stopped: nothing waits, whatever the channel.
        post()
        assertTrue("a notification after an empty list", shown().isEmpty())
    }

    @Test
    fun theSummaryFollowsItsCountAndAlertsOnceWhileItShows() {
        val a = approval("apr_sum")
        fun more(): Notification? = shown()[AskNotifier.MORE_TAG]
        post(a, summary(2))
        val first = more()!!
        assertEquals("2 more approvals waiting", title(first))
        assertFalse("the first summary is silent", isSilent(first))
        assertTrue("the summary has actions", first.actions.isNullOrEmpty())
        assertEquals("inbox", route(first))
        assertEquals(Notification.VISIBILITY_PUBLIC, first.visibility)
        // Its count changes: updated in place, silently.
        post(a, summary(3))
        assertEquals("3 more approvals waiting", title(more()))
        assertTrue("an updated summary alerts again", isSilent(more()!!))
        // Swiped away while some still wait: it comes back silently with the next count.
        nm.cancel(AskNotifier.MORE_TAG, 1)
        assertNull("the summary after the swipe", more())
        post(a, summary(4))
        assertTrue("the re-posted summary alerts again", isSilent(more()!!))
        // It left the list: the next one is about other approvals, so it alerts.
        post(a)
        assertNull("the summary with none past the oldest five", more())
        post(a, summary(2))
        assertFalse("a new summary is silent", isSilent(more()!!))
    }

    /** What shows already is left alone while its title is the same. */
    @Test
    fun onlyAChangedTitleIsPostedAgain() {
        val before = posted(dialog("30:1", "2"))
        post(dialog("30:1", "2"))
        assertTrue("posted again", shown().getValue("30:1") === before)
        post(dialog("30:1", "2", title = "plan-notes has a question"))
        assertEquals("plan-notes has a question", title(shown()["30:1"]))
    }

    /** A list that cannot be read, or an alert for a channel there is none of, breaks nothing. */
    @Test
    fun badInputIsSkipped() {
        post(dialog("31:1", "2"))
        AskNotifier.post(ctx, "not json", foreground = false)
        assertEquals(setOf("31:1"), shown().keys)
        post(dialog("31:1", "2"), alert("x", "unknown", "t", "x", "inbox"))
        assertEquals(setOf("31:1"), shown().keys)
    }

    /** `show` only stores the list: the work runs on the main thread, once for a burst of changes. */
    @Test
    fun aBurstOfChangesIsPostedOnce() {
        val main = shadowOf(Looper.getMainLooper())
        AskNotifier.show(ctx, json(dialog("32:1", "2")))
        AskNotifier.show(ctx, json(dialog("33:1", "2")))
        assertTrue("posted at once", shown().isEmpty())
        main.idleFor(Duration.ofMillis(300))
        assertEquals(setOf("33:1"), shown().keys)
        AskNotifier.show(ctx, json())
        main.idleFor(Duration.ofMillis(300))
        assertTrue(shown().isEmpty())
    }

    /** A swiped-away notification stays away while only another channel's alerts change. */
    @Test
    fun aSwipedNotificationReturnsOnlyWithItsOwnChannel() {
        post(approval("swiped"))
        AskNotifier.cancel(ctx, "swiped")

        post(approval("swiped"), dialog("swiped:1", "c1"))
        assertEquals(setOf("swiped:1"), shown().keys)

        post(approval("swiped"), approval("swiped-next"), dialog("swiped:1", "c1"))
        assertEquals(setOf("swiped", "swiped-next", "swiped:1"), shown().keys)
        assertTrue(isSilent(shown().getValue("swiped")))
    }

    @Test
    fun aSwipedNotificationReturnsAtTheNextBackgroundSwitch() {
        post(approval("back"))
        AskNotifier.cancel(ctx, "back")

        post(approval("back"), foreground = true)
        post(approval("back"))

        assertEquals(setOf("back"), shown().keys)
    }
}
