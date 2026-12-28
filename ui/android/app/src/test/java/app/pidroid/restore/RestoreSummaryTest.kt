package app.pidroid.restore

import org.junit.Assert.assertEquals
import org.junit.Test

/** The restore screen's line for each part of a backup. */
class RestoreSummaryTest {
    private val empty = BackupContents()

    private fun lines(c: BackupContents) = partLines(c).associate { it.id to it.detail }

    @Test
    fun linesForEveryPart() {
        val full = BackupContents(
            conversations = true,
            attachments = 2,
            files = 1,
            extensions = listOf(
                RestoredExtension("greeter", "1.0.0", active = false),
                RestoredExtension("greeter", "1.0.1", active = true),
            ),
            overlay = true,
            skills = listOf("recipes", "trips"),
            instructions = true,
            providers = 1,
            mcpServers = 2,
            defaultModel = "anthropic/m",
            permissions = listOf("allow Read example.com"),
            keys = listOf("mcp-notes", "provider-openai"),
        )
        assertEquals(
            listOf("conversations", "files", "extensions", "skills", "settings", "permissions", "keys"),
            partLines(full).map { it.id },
        )
        val l = lines(full)
        assertEquals("included, 2 attachments", l["conversations"])
        assertEquals("1 file", l["files"])
        assertEquals(
            "greeter 1.0.0 (off)\ngreeter 1.0.1 (on)\nyour changes to PiDroid\nTheir code runs again if on.",
            l["extensions"],
        )
        assertEquals("recipes, trips", l["skills"])
        assertEquals("instructions, 1 provider, 2 MCP servers, default model anthropic/m", l["settings"])
        assertEquals("allow Read example.com", l["permissions"])
        assertEquals("mcp-notes, provider-openai\nKeys already on this device are kept.", l["keys"])
    }

    @Test
    fun emptyPartsSayNone() {
        val l = lines(empty)
        for (id in listOf("conversations", "files", "extensions", "skills", "settings", "permissions")) {
            assertEquals(id, "none in this backup", l[id])
        }
    }

    @Test
    fun noKeysNoKeyLine() {
        assertEquals(null, lines(empty)["keys"])
    }

    @Test
    fun limitsAreShown() {
        fun settings(requests: Long?, bytes: Long?) =
            lines(empty.copy(limits = RestoredLimits(requests, bytes)))["settings"]
        assertEquals("daily limit 500 requests, daily limit 1000 bytes", settings(500, 1000))
        assertEquals("daily limit 300 requests, daily limit 100 MB", settings(300, 100L shl 20))
        assertEquals("no daily limits", settings(null, null))
    }

    @Test
    fun oneOfConversationsAndPermissionsSaysSomePermissionsAreDropped() {
        val line = partLines(BackupContents(permissions = listOf("Allow a"))).single { it.id == "permissions" }
        val note = "\nRestoring only one of Conversations and Permissions removes some " +
            "extension permissions. PiDroid will ask again when they are needed."
        for (ticked in listOf(setOf("conversations"), setOf("permissions"), setOf("permissions", "files"))) {
            assertEquals("Allow a$note", shownDetail(line, ticked))
        }
        for (ticked in listOf(setOf("conversations", "permissions"), setOf("files"), emptySet())) {
            assertEquals("Allow a", shownDetail(line, ticked))
        }
        val files = PartLine("files", "Files", "1 file")
        assertEquals("1 file", shownDetail(files, setOf("conversations")))
    }
}
