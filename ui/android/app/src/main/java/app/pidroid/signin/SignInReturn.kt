package app.pidroid.signin

import android.content.Context
import android.content.Intent

/**
 * The intent [SignInReturnActivity] sends when the browser opens `pidroid://sign-in-done`
 * (C18). Any app can open that link, so nothing from the incoming intent is used: this takes
 * no `Intent`, and the result is an explicit intent to `MainActivity` with no data and no extras.
 */
object SignInReturn {
    fun intent(ctx: Context): Intent =
        Intent().setClassName(ctx.packageName, targetClassName()).addFlags(flags())

    /** `NEW_TASK`: the link is exported, so a caller's task must never host a `MainActivity`. */
    fun flags(): Int =
        Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP

    fun targetClassName(): String = "app.pidroid.MainActivity"
}
