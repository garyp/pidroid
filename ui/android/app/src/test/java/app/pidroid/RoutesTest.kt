package app.pidroid

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class RoutesTest {
    @Test
    fun intentRouteAcceptsOnlyInboxAndChat() {
        assertEquals("inbox", Routes.fromIntent("inbox"))
        assertEquals("chat:c1", Routes.fromIntent("chat:c1"))
        assertEquals("chat:A-b_9", Routes.fromIntent("chat:A-b_9"))
        val id64 = "a".repeat(64)
        assertEquals("chat:$id64", Routes.fromIntent("chat:$id64"))
        assertNull(Routes.fromIntent("export:content://evil/doc"))
        assertNull(Routes.fromIntent("export:file:///data/data/app.pidroid/files/x"))
        assertNull(Routes.fromIntent("Inbox"))
        assertNull(Routes.fromIntent(""))
        assertNull(Routes.fromIntent(null))
        // F9: only a conversation id, and nothing built inside the app.
        assertNull(Routes.fromIntent("chat:../x"))
        assertNull(Routes.fromIntent("chat:" + "a".repeat(65)))
        assertNull(Routes.fromIntent("chat:"))
        assertNull(Routes.fromIntent("chat:c1\n"))
        assertNull(Routes.fromIntent("chat:c 1"))
        assertNull(Routes.fromIntent("Chat:c1"))
        assertNull(Routes.fromIntent("share:{}"))
        // `share:` is built by Kotlin from a share intent's staged files, never taken from an extra.
        assertEquals("share:{\"files\":[]}", Routes.share("{\"files\":[]}"))
        assertNull(Routes.fromIntent(Routes.share("{\"files\":[]}")))
        assertNull(Routes.fromIntent("export:content://x"))
    }

    @Test
    fun exportGoesOnlyToThePickedContentUri() {
        val picked = "content://com.android.providers.downloads.documents/document/42"
        assertTrue(Routes.isPickedTarget(picked, picked))
        assertFalse(Routes.isPickedTarget("content://evil/document/42", picked))
        assertFalse(Routes.isPickedTarget(picked, null))
        assertFalse(Routes.isPickedTarget(null, picked))
        assertFalse(Routes.isPickedTarget("$picked/x", picked))
        val file = "file:///data/data/app.pidroid/files/x"
        assertFalse(Routes.isPickedTarget(file, file))
    }
}
