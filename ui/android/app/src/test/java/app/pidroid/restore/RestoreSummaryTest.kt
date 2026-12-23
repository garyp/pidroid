package app.pidroid.restore

import org.junit.Assert.assertEquals
import org.junit.Test

/** Plan 2a ruling M4: the restore confirmation lists the extension versions a backup brings back. */
class RestoreSummaryTest {
    @Test
    fun listsRestoredExtensionsWithState() {
        assertEquals(
            listOf(
                "Extensions restored (their code runs again if on):",
                "  greeter 1.0.0 (off)",
                "  greeter 1.0.1 (on)",
            ),
            extensionLines(
                listOf(
                    RestoredExtension("greeter", "1.0.0", active = false),
                    RestoredExtension("greeter", "1.0.1", active = true),
                ),
            ),
        )
    }

    @Test
    fun saysNoneWithoutExtensions() {
        assertEquals(listOf("Extensions restored: none"), extensionLines(emptyList()))
    }

    @Test
    fun namesTheKeysABackupHolds() {
        assertEquals(
            listOf("Keys in this backup (keys already on this device are kept):", "  mcp-notes", "  provider-openai"),
            keyLines(listOf("mcp-notes", "provider-openai")),
        )
        assertEquals(listOf("Keys in this backup: none"), keyLines(emptyList()))
    }
}
