package app.pidroid

/**
 * What the host channel accepts from outside (pure, so it is unit-tested). Any app can start
 * [MainActivity] with any extras, so an intent's route is only ever `inbox` or `chat:<id>`
 * (F9, option a: `<id>` matches `^[A-Za-z0-9_-]{1,64}$`, and the route only selects a
 * conversation; an unknown id is ignored). Agent notifications send `chat:<id>`, or
 * `tap:<task>:<key>:<id>` when they also signal a task (`DeviceProvider`): `<task>` is a decimal task
 * id, `<key>` the 16-64 characters `[A-Za-z0-9_-]` nonce the task signals under, and the route still
 * only selects conversation `<id>`. Any app can send either; a `tap:` route wakes a task only with its
 * nonce, which only the task and its notification know. Everything else is built inside the app, never read from an extra:
 * `export:<uri>` comes only from this activity's own save picker ([HostChannel.onExportTarget]),
 * and an export only goes to the `content:` URI that picker returned.
 */
object Routes {
    const val INBOX = "inbox"
    const val CHAT_PREFIX = "chat:"
    const val TAP_PREFIX = "tap:"
    const val EXPORT_PREFIX = "export:"

    private val CONVERSATION_ID = Regex("[A-Za-z0-9_-]{1,64}")
    private val TAP = Regex("tap:[0-9]{1,19}:[A-Za-z0-9_-]{16,64}:[A-Za-z0-9_-]{1,64}")
    private val TAP_TASK = Regex("[0-9]{1,19}")
    private val TAP_KEY = Regex("[A-Za-z0-9_-]{16,64}")

    /** The route that opens conversation [id], or null when [id] is not a conversation id. */
    fun chat(id: String): String? = if (CONVERSATION_ID.matches(id)) CHAT_PREFIX + id else null

    /**
     * The route that opens conversation [conversation] and signals task [taskId] under [key], or null when
     * any of the three is malformed.
     */
    fun tap(taskId: String, key: String, conversation: String): String? =
        if (TAP_TASK.matches(taskId) && TAP_KEY.matches(key) && CONVERSATION_ID.matches(conversation)) {
            "$TAP_PREFIX$taskId:$key:$conversation"
        } else {
            null
        }

    /** An intent extra's route: `inbox`, `chat:<id>` or `tap:<task>:<key>:<id>`, or null for anything else (`export:` included). */
    fun fromIntent(raw: String?): String? = when {
        raw == INBOX -> raw
        raw != null && TAP.matches(raw) -> raw
        raw != null && raw.startsWith(CHAT_PREFIX) -> chat(raw.substring(CHAT_PREFIX.length))
        else -> null
    }

    /** Whether [uri] is the save target [picked] by this activity's save picker: equal, and `content:`. */
    fun isPickedTarget(uri: String?, picked: String?): Boolean =
        uri != null && picked != null && uri == picked && uri.startsWith("content://")
}
