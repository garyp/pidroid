package app.pidroid

/**
 * What the host channel accepts from outside (pure, so it is unit-tested). Any app can start
 * [MainActivity] with any extras, so an intent's route is only ever `inbox` or `chat:<id>`
 * (F9, option a: `<id>` matches `^[A-Za-z0-9_-]{1,64}$`, and the route only selects a
 * conversation; an unknown id is ignored). Agent notifications send `chat:<id>`
 * (`DeviceProvider`). Everything else is built inside the app, never read from an extra:
 * `export:<uri>` comes only from this activity's own save picker ([HostChannel.onExportTarget]),
 * and an export only goes to the `content:` URI that picker returned; `share:<json>` is built only
 * by [HostChannel.deliverShare] from a SEND intent's staged files ([share], Task 11), never read
 * from an extra.
 */
object Routes {
    const val INBOX = "inbox"
    const val CHAT_PREFIX = "chat:"
    const val EXPORT_PREFIX = "export:"
    const val SHARE_PREFIX = "share:"

    private val CONVERSATION_ID = Regex("[A-Za-z0-9_-]{1,64}")

    /** The route that opens conversation [id], or null when [id] is not a conversation id. */
    fun chat(id: String): String? = if (CONVERSATION_ID.matches(id)) CHAT_PREFIX + id else null

    /** The share route for [payload], `{"text"?, "files": [{name, path, mime}]}` as JSON (built by Kotlin only). */
    fun share(payload: String): String = SHARE_PREFIX + payload

    /** An intent extra's route: `inbox` or `chat:<id>`, or null for anything else (`export:` and `share:` included). */
    fun fromIntent(raw: String?): String? = when {
        raw == INBOX -> raw
        raw != null && raw.startsWith(CHAT_PREFIX) -> chat(raw.substring(CHAT_PREFIX.length))
        else -> null
    }

    /** Whether [uri] is the save target [picked] by this activity's save picker: equal, and `content:`. */
    fun isPickedTarget(uri: String?, picked: String?): Boolean =
        uri != null && picked != null && uri == picked && uri.startsWith("content://")
}
