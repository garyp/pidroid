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
        assertNull(Routes.fromIntent("export:content://x"))
    }

    @Test
    fun tapRouteCarriesTaskKeyAndConversation() {
        val key = "0123456789abcdef"
        assertEquals("tap:42:$key:c1", Routes.tap("42", key, "c1"))
        assertEquals("tap:42:$key:c1", Routes.fromIntent("tap:42:$key:c1"))
        assertEquals("tap:7:${"A-_".repeat(21)}A:c_1", Routes.fromIntent("tap:7:${"A-_".repeat(21)}A:c_1"))
        // A malformed task, key or conversation is no route, from the builder or from an intent.
        assertNull(Routes.tap("x", key, "c1"))
        assertNull(Routes.tap("42", "short", "c1"))
        assertNull(Routes.tap("42", key, "c 1"))
        assertNull(Routes.tap("42", key, ""))
        assertNull(Routes.fromIntent("tap:x:$key:c1"))
        assertNull(Routes.fromIntent("tap:42:short:c1"))
        assertNull(Routes.fromIntent("tap:42:${"a".repeat(65)}:c1"))
        assertNull(Routes.fromIntent("tap:42:$key:"))
        assertNull(Routes.fromIntent("tap:42:$key:c1\n"))
        assertNull(Routes.fromIntent("tap:42:$key:../x"))
        assertNull(Routes.fromIntent("tap:42:$key"))
        assertNull(Routes.fromIntent("Tap:42:$key:c1"))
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
