package app.pidroid

/**
 * What the host channel accepts from outside (pure, so it is unit-tested). Any app can start
 * [MainActivity] with any extras, so an intent's route is only ever `inbox`; `export:<uri>`
 * comes only from this activity's own save picker ([HostChannel.onExportTarget]), and an export
 * only goes to the `content:` URI that picker returned.
 */
object Routes {
    const val INBOX = "inbox"
    const val EXPORT_PREFIX = "export:"

    /** An intent extra's route: `inbox`, or null for anything else (an `export:` route included). */
    fun fromIntent(raw: String?): String? = raw.takeIf { it == INBOX }

    /** Whether [uri] is the save target [picked] by this activity's save picker: equal, and `content:`. */
    fun isPickedTarget(uri: String?, picked: String?): Boolean =
        uri != null && picked != null && uri == picked && uri.startsWith("content://")
}
