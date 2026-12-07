package app.pidroid.signin

/**
 * What [SignInService] does at each event, kept free of Android so a JVM test covers it (C4).
 * A timeout ends the service only: the Rust listener keeps waiting until its own 5-minute
 * deadline or `endSignIn`, and the app just loses the foreground exemption.
 */
class SignInServiceState {
    sealed interface Action {
        /** Go foreground with the notification `Signing in to <title>…`. */
        data class Foreground(val title: String) : Action

        /** Stop the service. */
        data object Stop : Action
    }

    /** True from [start] until [end] or [timeout]. */
    var running: Boolean = false
        private set

    fun start(title: String): Action {
        running = true
        return Action.Foreground(title)
    }

    /** `endSignIn`: [Action.Stop], or null when the service already stopped (a timeout). */
    fun end(): Action? = stopIfRunning()

    /** `onTimeout`: [Action.Stop], or null when the service already stopped. */
    fun timeout(): Action? = stopIfRunning()

    private fun stopIfRunning(): Action? {
        if (!running) return null
        running = false
        return Action.Stop
    }
}
