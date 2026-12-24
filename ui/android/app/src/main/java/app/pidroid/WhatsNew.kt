package app.pidroid

import android.content.Context

/**
 * Whether this launch opens What's new: once for each `versionName` that arrived by an update. The
 * last one seen is kept in SharedPreferences, outside the data directory, so restoring a backup does
 * not change it.
 */
object WhatsNew {
    private const val PREFS = "whats_new"
    private const val SEEN = "seen"

    /** True once per new version; records the installed one. */
    fun take(context: Context): Boolean {
        val info = context.packageManager.getPackageInfo(context.packageName, 0)
        val current = info.versionName ?: return false
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val seen = prefs.getString(SEEN, null)
        if (seen != current) prefs.edit().putString(SEEN, current).apply()
        return shouldShow(seen, current, info.firstInstallTime, info.lastUpdateTime)
    }

    /**
     * With no version [seen], only an install updated since it was first installed opens the page:
     * a fresh one has nothing to report.
     */
    fun shouldShow(seen: String?, current: String, firstInstall: Long, lastUpdate: Long): Boolean =
        if (seen == null) firstInstall != lastUpdate else seen != current
}
