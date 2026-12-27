package app.pidroid.notify

import android.app.Notification
import android.app.NotificationManager
import android.content.Context
import androidx.test.core.app.ApplicationProvider
import app.pidroid.MainActivity
import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf

/** [QuestionNotifier] on the JVM, as [ApprovalNotifierTest] tests the approvals' notifier. */
@RunWith(RobolectricTestRunner::class)
class QuestionNotifierTest {
    private lateinit var ctx: Context
    private lateinit var nm: NotificationManager

    @Before
    fun setUp() {
        ctx = ApplicationProvider.getApplicationContext()
        nm = ctx.getSystemService(NotificationManager::class.java)
        QuestionNotifier.post(ctx, list(), foreground = false)
    }

    @After
    fun tearDown() {
        QuestionNotifier.post(ctx, list(), foreground = false)
    }

    private fun question(id: String, conversation: String): JSONObject = JSONObject()
        .put("id", id)
        .put("conversationId", conversation)
        .put("title", "Assistant has a question")

    /** `HostBridge.showQuestions`'s JSON. */
    private fun list(vararg questions: JSONObject): String =
        JSONObject().put("questions", JSONArray(questions.toList())).toString()

    private fun shown(): Map<String, Notification> = nm.activeNotifications
        .filter { it.notification.channelId == QuestionNotifier.CHANNEL }
        .associate { it.tag to it.notification }

    @Test
    fun shownOnlyInBackgroundAndCancelledWhenAnswered() {
        val two = list(question("7:1", "2"), question("8:1", "3"))
        QuestionNotifier.post(ctx, two, foreground = true)
        assertTrue(shown().isEmpty())
        QuestionNotifier.post(ctx, two, foreground = false)
        assertEquals(setOf("7:1", "8:1"), shown().keys)
        QuestionNotifier.post(ctx, list(question("8:1", "3")), foreground = false)
        assertEquals(setOf("8:1"), shown().keys)
        QuestionNotifier.post(ctx, two, foreground = true)
        assertTrue(shown().isEmpty())
    }

    @Test
    fun opensItsConversationAndOffersNoAction() {
        QuestionNotifier.post(ctx, list(question("7:1", "2")), foreground = false)
        val n = shown().getValue("7:1")
        assertEquals("Assistant has a question", n.extras.getString(Notification.EXTRA_TITLE))
        assertTrue(n.actions.isNullOrEmpty())
        val open = shadowOf(n.contentIntent).savedIntent
        assertEquals("chat:2", open.getStringExtra(MainActivity.EXTRA_ROUTE))
    }
}
