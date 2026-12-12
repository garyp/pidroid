package app.pidroid.notify

/**
 * The three answers an approval notification offers, and what each sends to the core: the one place
 * a button maps to `(allow, scope)`. The notification's action carries [allow] and [site] as intent
 * extras ([ApprovalNotifier.answerIntent]); [ApprovalReceiver] turns them back with [of].
 * Plain Kotlin, so a JVM test pins every mapping (`ApprovalActionTest`).
 */
enum class ApprovalAction(
    /** The button's label. */
    val title: String,
    /** Whether the answer allows. */
    val allow: Boolean,
    /** Whether it is "Allow site for 1 hour". */
    val site: Boolean,
    /** The scope string `Native.answerApproval` takes. */
    val scope: String,
) {
    ALLOW_ONCE("Allow once", allow = true, site = false, scope = "once"),
    ALLOW_SITE("Allow site for 1 hour", allow = true, site = true, scope = "site-1h"),
    DENY("Deny", allow = false, site = false, scope = "once");

    companion object {
        /** The action for an intent's extras. A deny never carries the site scope, whatever [site] says. */
        fun of(allow: Boolean, site: Boolean): ApprovalAction = when {
            !allow -> DENY
            site -> ALLOW_SITE
            else -> ALLOW_ONCE
        }
    }
}
