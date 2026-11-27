package app.pidroid

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class RoutesTest {
    @Test
    fun intentRouteAcceptsOnlyInbox() {
        assertEquals("inbox", Routes.fromIntent("inbox"))
        assertNull(Routes.fromIntent("export:content://evil/doc"))
        assertNull(Routes.fromIntent("export:file:///data/data/app.pidroid/files/x"))
        assertNull(Routes.fromIntent("Inbox"))
        assertNull(Routes.fromIntent(""))
        assertNull(Routes.fromIntent(null))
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
