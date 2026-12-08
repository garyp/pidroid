package app.pidroid.signin

import java.net.URI

/**
 * Which URLs `HostChannel.openSignIn` opens: `https://` ones, and with [testHosts]
 * (`DebugHooks.signInTestHosts`: the debug build only) loopback `http://127.0.0.1:<port>/…`.
 */
object SignInUrl {
    fun allowed(url: String, testHosts: Boolean): Boolean {
        val u = try {
            URI(url)
        } catch (e: java.net.URISyntaxException) {
            return false
        }
        // No credentials in the authority: the host is what the browser shows.
        if (u.rawUserInfo != null || u.host.isNullOrEmpty()) return false
        return when (u.scheme) {
            "https" -> true
            "http" -> testHosts && u.host == "127.0.0.1" && u.port in 1..65535
            else -> false
        }
    }
}
