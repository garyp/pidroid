package app.pidroid.device

/**
 * The dispatcher's decisions, pure so the JVM tests cover them (no `JSONObject`, no Android
 * classes): which handler a source names, whether its Android permission stops the call before
 * the handler runs, and how an exception reads. [DeviceSources.call] wraps the answers in JSON.
 */
object DeviceRouting {
    sealed interface Route {
        data class Run(val source: DeviceSource) : Route
        /** The handler's Android permission is off: the answer is `{"error":"permission"}`. */
        object PermissionOff : Route
        /** No handler serves the source: `{"error":"unsupported"}`. */
        object Unsupported : Route
    }

    /** What a [SecurityException] answers: `{"error":"permission"}` or `{"error": text}`. */
    sealed interface Reply {
        object Permission : Reply
        data class Error(val text: String) : Reply
    }

    const val MAX_ERROR_CHARS = 500

    /** The handler for [source] in [handlers], unless its permission is not [granted]. */
    fun route(source: String, handlers: List<DeviceSource>, granted: (String) -> Boolean): Route {
        val h = handlers.firstOrNull { it.path == source } ?: return Route.Unsupported
        val permission = h.permission
        return if (permission != null && !granted(permission)) Route.PermissionOff else Route.Run(h)
    }

    /**
     * A [SecurityException] from a source with a permission means that permission is off; from a
     * source without one (a `FileProvider` refusal) it is an ordinary error (preflight H16).
     */
    fun securityReply(permission: String?, e: SecurityException): Reply =
        if (permission != null) Reply.Permission else Reply.Error(errorText(e))

    /** [e]'s message (or its text), cut to [MAX_ERROR_CHARS]. */
    fun errorText(e: Throwable): String = (e.message ?: e.toString()).take(MAX_ERROR_CHARS)
}
