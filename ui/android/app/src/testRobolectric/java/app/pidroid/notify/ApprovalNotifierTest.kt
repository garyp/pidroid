package app.pidroid.notify

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import androidx.core.app.NotificationCompat
import androidx.test.core.app.ApplicationProvider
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

/**
 * [ApprovalNotifier] on the JVM: what the device self-tests `approval_actions_require_unlock`,
 * `shown_only_in_background` and `summary_repost_is_silent` checked. Robolectric's
 * `ShadowNotificationManager` keeps the active notifications (`getActiveNotifications`, `notify`,
 * `cancel`) and `ShadowPendingIntent` the intents behind each `PendingIntent`
 * (robolectric.org "Shadows"; the javadoc of `org.robolectric.shadows.ShadowNotificationManager`
 * and `ShadowPendingIntent`).
 *
 * Android 16's `NotificationManagerService` rewrites the silent group when it posts
 * (`fixSilentGroup`); Robolectric does not, so the silent mark is read as `NotificationCompat.setSilent`
 * writes it: group [NotificationCompat.GROUP_KEY_SILENT] and `GROUP_ALERT_SUMMARY`.
 */
@RunWith(RobolectricTestRunner::class)
class ApprovalNotifierTest {
    private lateinit var ctx: Context
    private lateinit var nm: NotificationManager

    @Before
    fun setUp() {
        ctx = ApplicationProvider.getApplicationContext()
        nm = ctx.getSystemService(NotificationManager::class.java)
        ApprovalNotifier.post(ctx, list(emptyList()), foreground = false)
    }

    @After
    fun tearDown() {
        ApprovalNotifier.post(ctx, list(emptyList()), foreground = false)
    }

    private fun approval(id: String, onceAllowed: Boolean = true, siteAllowed: Boolean = false): JSONObject = JSONObject()
        .put("id", id)
        .put("tool", "write")
        .put("title", "PiDroid asks: write")
        .put("text", "Write files at /files/notes.md")
        .put("onceAllowed", onceAllowed)
        .put("siteAllowed", siteAllowed)

    /** `HostBridge.showApprovals`'s JSON for [approvals] and [more] approvals past them. */
    private fun list(approvals: List<JSONObject>, more: Int = 0): String =
        JSONObject().put("approvals", JSONArray(approvals)).put("more", more).toString()

    /** The approval notifications showing now, by tag (approval ids and the summary's tag). */
    private fun shown(): Map<String, Notification> = nm.activeNotifications
        .filter { it.notification.channelId == ApprovalNotifier.CHANNEL }
        .associate { it.tag to it.notification }

    private fun isSilent(n: Notification): Boolean =
        n.group == NotificationCompat.GROUP_KEY_SILENT && n.groupAlertBehavior == Notification.GROUP_ALERT_SUMMARY

    private fun titles(n: Notification): List<String> = n.actions.orEmpty().map { it.title.toString() }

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
        val intent = ApprovalNotifier.answerIntent(ctx, id, allow, site)
        assertEquals("$title: intent for ${intent.component}", ApprovalReceiver::class.java.name, intent.component?.className)
        val saved = shadowOf(pi).savedIntent
        assertEquals(ApprovalReceiver::class.java.name, saved.component?.className)
        assertEquals(intent.identifier, saved.identifier)
        assertEquals(id, saved.getStringExtra(ApprovalNotifier.EXTRA_ID))
        assertEquals(allow, saved.getBooleanExtra(ApprovalNotifier.EXTRA_ALLOW, !allow))
        assertEquals(site, saved.getBooleanExtra(ApprovalNotifier.EXTRA_SITE, !site))
        assertEquals(ApprovalNotifier.requestCode(id, allow, site), shadowOf(pi).requestCode)
        val same = PendingIntent.getBroadcast(
            ctx,
            ApprovalNotifier.requestCode(id, allow, site),
            intent,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_NO_CREATE,
        )
        assertNotNull("$title: no PendingIntent for ($id, $allow, $site)", same)
        assertEquals("$title: not the PendingIntent for ($id, $allow, $site)", pi, same)
    }

    @Test
    fun approvalActionsRequireUnlock() {
        val n = ApprovalNotifier.build(ctx, approval("apr_test"))
        assertEquals(ApprovalNotifier.CHANNEL, n.channelId)
        assertEquals("PiDroid asks: write", n.extras.getCharSequence(Notification.EXTRA_TITLE)?.toString())
        val actions = n.actions.toList()
        assertEquals(listOf("Allow once", "Deny"), titles(n))
        checkAnswerAction(actions[0], "apr_test", allow = true)
        checkAnswerAction(actions[1], "apr_test", allow = false)
        assertNotEquals(ApprovalNotifier.requestCode("apr_test", true), ApprovalNotifier.requestCode("apr_test", false))
        val open = n.contentIntent
        assertTrue("content intent $open", open != null && open.isImmutable && shadowOf(open).isActivityIntent)
        // The lock screen shows the public version only: no tool name or parameters.
        assertEquals(Notification.VISIBILITY_PRIVATE, n.visibility)
        val public = n.publicVersion
        assertEquals("PiDroid needs your approval", public?.extras?.getCharSequence(Notification.EXTRA_TITLE)?.toString())
        assertNull(public?.extras?.getCharSequence(Notification.EXTRA_TEXT))

        val grant = ApprovalNotifier.build(ctx, approval("apr_grant", onceAllowed = false))
        assertEquals(listOf("Deny"), titles(grant))
        checkAnswerAction(grant.actions[0], "apr_grant", allow = false)

        // A web page request: "Allow site for 1 hour" between the two, with its own request code.
        val page = ApprovalNotifier.build(ctx, approval("apr_page", siteAllowed = true))
        val three = page.actions.toList()
        assertEquals(listOf("Allow once", "Allow site for 1 hour", "Deny"), titles(page))
        checkAnswerAction(three[0], "apr_page", allow = true)
        checkAnswerAction(three[1], "apr_page", allow = true, site = true)
        checkAnswerAction(three[2], "apr_page", allow = false)
        val codes = listOf(
            ApprovalNotifier.requestCode("apr_page", true),
            ApprovalNotifier.requestCode("apr_page", true, site = true),
            ApprovalNotifier.requestCode("apr_page", false),
        )
        assertEquals("request codes $codes", 3, codes.toSet().size)
        assertEquals("site-1h", ApprovalReceiver.scope(allow = true, site = true))
        assertEquals("once", ApprovalReceiver.scope(allow = true, site = false))
        assertEquals("once", ApprovalReceiver.scope(allow = false, site = false))
        // A `request_grant` card for a page takes no once at all, so no site action either.
        val grantPage = ApprovalNotifier.build(ctx, approval("apr_grant_page", onceAllowed = false, siteAllowed = true))
        assertEquals(listOf("Deny"), titles(grantPage))
    }

    @Test
    fun shownOnlyInBackground() {
        val ids = listOf("apr_bg_1", "apr_bg_2")
        val json = list(ids.map { approval(it) })
        ApprovalNotifier.post(ctx, json, foreground = true)
        assertTrue("shown in the foreground: ${shown().keys}", shown().isEmpty())
        ApprovalNotifier.post(ctx, json, foreground = false)
        assertEquals("one notification per approval in the background", ids.toSet(), shown().keys)
        assertTrue("not marked as alerted", ids.all { ApprovalNotifier.hasAlerted(it) })
        // Swiped away, then re-posted (say after a background switch): shown again, silently.
        nm.cancel("apr_bg_1", 1)
        assertEquals(setOf("apr_bg_2"), shown().keys)
        ApprovalNotifier.post(ctx, json, foreground = false)
        assertEquals(ids.toSet(), shown().keys)
        val reposted = shown().getValue("apr_bg_1")
        assertTrue("the re-post alerts again (group ${reposted.group}, alert ${reposted.groupAlertBehavior})", isSilent(reposted))
        val first = ApprovalNotifier.build(ctx, approval("apr_x"))
        assertTrue("a first post is silent", first.groupAlertBehavior == Notification.GROUP_ALERT_ALL && first.group == null)
        // One approval left the list: its notification goes, the other stays.
        ApprovalNotifier.post(ctx, list(listOf(approval("apr_bg_2"))), foreground = false)
        assertEquals(setOf("apr_bg_2"), shown().keys)
        assertTrue(
            "the alerted set was not pruned to the list",
            !ApprovalNotifier.hasAlerted("apr_bg_1") && ApprovalNotifier.hasAlerted("apr_bg_2"),
        )
        // Past the oldest five, one summary counts the rest; it goes when none are left.
        ApprovalNotifier.post(ctx, list(listOf(approval("apr_bg_2")), more = 3), foreground = false)
        assertEquals(setOf("apr_bg_2", ApprovalNotifier.MORE_TAG), shown().keys)
        val summary = shown().getValue(ApprovalNotifier.MORE_TAG)
        assertEquals("3 more approvals waiting", summary.extras.getCharSequence(Notification.EXTRA_TITLE)?.toString())
        assertTrue("the summary has actions", summary.actions.isNullOrEmpty())
        assertTrue("the summary does not open the app", summary.contentIntent != null && shadowOf(summary.contentIntent).isActivityIntent)
        ApprovalNotifier.post(ctx, list(listOf(approval("apr_bg_2"))), foreground = false)
        assertEquals(setOf("apr_bg_2"), shown().keys)
        ApprovalNotifier.post(ctx, list(emptyList()), foreground = false)
        assertTrue("an approval notification after an empty list", shown().isEmpty())
    }

    @Test
    fun summaryRepostIsSilent() {
        val approvals = listOf(approval("apr_sum_1"))
        fun summary(): Notification? = shown()[ApprovalNotifier.MORE_TAG]
        // `more` at 0 first: the summary has not alerted.
        ApprovalNotifier.post(ctx, list(approvals, more = 2), foreground = false)
        assertNotNull("the summary", summary())
        assertFalse("the first summary is silent", isSilent(summary()!!))
        nm.cancel(ApprovalNotifier.MORE_TAG, 1)
        assertNull("the summary after the swipe", summary())
        ApprovalNotifier.post(ctx, list(approvals, more = 2), foreground = false)
        assertNotNull("the summary re-posted", summary())
        assertTrue("the re-posted summary alerts again", isSilent(summary()!!))
        // `more` back at 0 clears the mark: the next summary alerts.
        ApprovalNotifier.post(ctx, list(approvals), foreground = false)
        assertNull("the summary at more = 0", summary())
        ApprovalNotifier.post(ctx, list(approvals, more = 1), foreground = false)
        assertNotNull("a new summary", summary())
        assertFalse("a summary after more = 0 is silent", isSilent(summary()!!))
    }
}
