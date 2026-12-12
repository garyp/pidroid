package app.pidroid

import java.io.File
import javax.xml.parsers.DocumentBuilderFactory
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.w3c.dom.Element

/**
 * Class D (local attackers on the device), the static half (F30, G20 3; Phase 4b Task 1): what the
 * shared manifest, the FileProvider paths and the shared sources let another app reach. The merged
 * release manifest is checked by `scripts/release-check.sh`; `adb shell am start` against each
 * component is Pixel checklist item 39 (Decision 20). Paths are relative to the module directory,
 * Gradle's working directory for unit tests.
 */
class ClassDStaticTest {
    private val android = "http://schemas.android.com/apk/res/android"

    private fun xml(path: String): Element =
        DocumentBuilderFactory.newInstance().apply { isNamespaceAware = true }
            .newDocumentBuilder().parse(File(path)).documentElement

    private fun Element.children(tag: String): List<Element> {
        val nodes = getElementsByTagName(tag)
        return (0 until nodes.length).map { nodes.item(it) as Element }
    }

    private fun Element.attr(name: String): String? =
        if (hasAttributeNS(android, name)) getAttributeNS(android, name) else null

    private val manifest by lazy { xml("src/main/AndroidManifest.xml") }

    /** A hostile app reaches no file outside the four FileProvider roots. */
    @Test
    fun file_paths_are_the_four_roots() {
        val paths = xml("src/main/res/xml/file_paths.xml")
        val roots = (0 until paths.childNodes.length).map { paths.childNodes.item(it) }
            .filterIsInstance<Element>()
            .map { Triple(it.tagName, it.getAttribute("name"), it.getAttribute("path")) }
        assertEquals(
            listOf(
                Triple("files-path", "files", "pidroid/vfs/files/"),
                Triple("files-path", "workspace", "pidroid/vfs/workspace/"),
                Triple("files-path", "inbox", "pidroid/vfs/inbox/"),
                Triple("cache-path", "export", "export/"),
            ),
            roots,
        )
    }

    /** The FileProvider is not exported: only a per-URI grant from a share intent opens a file. */
    @Test
    fun file_provider_not_exported() {
        val providers = manifest.children("provider")
        val fp = providers.single { it.attr("name") == "androidx.core.content.FileProvider" }
        assertEquals("false", fp.attr("exported"))
        assertEquals("true", fp.attr("grantUriPermissions"))
        // No other provider in the shared manifest (the debug build's test provider is debug-only).
        assertEquals(1, providers.size)
    }

    /**
     * Exactly the two exported components, with the task affinity and launch mode found today
     * (G20 3): no `taskAffinity` (the package's own, so no other task can claim them), MainActivity
     * `singleTop`, SignInReturnActivity the default (`standard`, no UI: it forwards to MainActivity
     * and finishes). A change here needs a fresh look at task hijacking (Pixel item 39).
     */
    @Test
    fun exported_components_and_their_task_attributes() {
        val app = manifest.children("application").single()
        val exported = listOf("activity", "activity-alias", "service", "receiver", "provider")
            .flatMap { app.children(it) }
            .filter { it.attr("exported") == "true" }
            .map { it.attr("name") }
        assertEquals(listOf(".MainActivity", ".signin.SignInReturnActivity"), exported)
        val activities = app.children("activity").associateBy { it.attr("name") }
        val main = activities.getValue(".MainActivity")
        assertEquals("singleTop", main.attr("launchMode"))
        assertEquals(null, main.attr("taskAffinity"))
        val signIn = activities.getValue(".signin.SignInReturnActivity")
        assertEquals(null, signIn.attr("launchMode"))
        assertEquals(null, signIn.attr("taskAffinity"))
        assertEquals("true", signIn.attr("excludeFromRecents"))
        // No activity anywhere sets a task affinity or allows reparenting.
        assertTrue(app.children("activity").all { it.attr("taskAffinity") == null && it.attr("allowTaskReparenting") == null })
    }

    /**
     * Every PendingIntent the shared sources make is immutable, so an app it reaches (a
     * notification listener, the launcher) cannot fill in its intent.
     */
    @Test
    fun pending_intents_immutable() {
        val sources = File("src/main/java").walkTopDown().filter { it.isFile && it.extension == "kt" }.toList()
        val call = Regex("""PendingIntent\.(getActivity|getActivities|getBroadcast|getService|getForegroundService)\(""")
        var found = 0
        for (file in sources) {
            val text = file.readText()
            assertTrue("${file.path} names FLAG_MUTABLE", !text.contains("FLAG_MUTABLE"))
            for (m in call.findAll(text)) {
                // The call's arguments, to its closing parenthesis.
                var depth = 1
                var i = m.range.last + 1
                while (depth > 0) {
                    when (text[i]) {
                        '(' -> depth++
                        ')' -> depth--
                    }
                    i++
                }
                val args = text.substring(m.range.last + 1, i - 1)
                assertTrue("${file.path}: ${m.value} without FLAG_IMMUTABLE: $args", args.contains("PendingIntent.FLAG_IMMUTABLE"))
                found++
            }
        }
        // The positive control: the scan reads the calls (ApprovalNotifier, AwakeNotifier,
        // DeviceProvider, AgentService, SignInService, Waker).
        assertTrue("only $found PendingIntent calls found", found >= 9)
    }
}
