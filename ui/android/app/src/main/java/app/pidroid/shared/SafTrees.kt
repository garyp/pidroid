package app.pidroid.shared

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.DocumentsContract
import android.util.Log

/**
 * The document trees the user picked for `/shared`, by name: SharedPreferences `saf`, name to
 * tree URI. A name is the tree's display name with characters outside `[A-Za-z0-9._ -]` made
 * `_`, trimmed, and made unique with `-2`, `-3`, ….
 *
 * Kotlin only keeps the map and the URI permissions; Rust authorizes every `/shared` operation
 * (picking a tree grants read on it through `Native.addSharedTree`).
 */
object SafTrees {
    private const val TAG = "Pidroid"
    private const val PREFS = "saf"
    private const val FLAGS = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION

    /** What [add] did: the tree's [name], and whether this registration is [fresh] (new). */
    data class Added(val name: String, val fresh: Boolean)

    /**
     * Registers [treeUri] (from `ACTION_OPEN_DOCUMENT_TREE`) and returns its name; a tree already
     * registered keeps its name (`fresh` false). Persists the URI permission every time (it is
     * idempotent, and a re-pick renews it), except for a tree of this app's own provider
     * (`<package>.testdocs`, debug only), which has no grant to persist (Q12).
     */
    @Synchronized
    fun add(ctx: Context, treeUri: Uri): Added {
        val app = ctx.applicationContext
        if (!isOwn(app, treeUri)) app.contentResolver.takePersistableUriPermission(treeUri, FLAGS)
        all(app).entries.firstOrNull { it.value == treeUri }?.let { return Added(it.key, false) }
        val base = sanitize(displayName(app, treeUri))
        val prefs = prefs(app)
        var name = base
        var n = 2
        while (prefs.contains(name)) name = "$base-${n++}"
        prefs.edit().putString(name, treeUri.toString()).commit()
        return Added(name, true)
    }

    /** Unregisters tree [name] and releases its URI permission (own provider excepted). */
    @Synchronized
    fun forget(ctx: Context, name: String) {
        val app = ctx.applicationContext
        val uri = prefs(app).getString(name, null)?.let(Uri::parse) ?: return
        prefs(app).edit().remove(name).commit()
        if (isOwn(app, uri)) return
        try {
            app.contentResolver.releasePersistableUriPermission(uri, FLAGS)
        } catch (e: SecurityException) {
            Log.w(TAG, "releasing $uri: $e")
        }
    }

    /** Every tree, by name. */
    fun all(ctx: Context): Map<String, Uri> = prefs(ctx.applicationContext).all
        .mapNotNull { (k, v) -> (v as? String)?.let { k to Uri.parse(it) } }
        .toMap(sortedMapOf())

    /** [raw] as a tree name: only `[A-Za-z0-9._ -]`, trimmed, never empty, `.` or `..`. */
    fun sanitize(raw: String): String {
        val s = raw.map { c ->
            if (c in 'A'..'Z' || c in 'a'..'z' || c in '0'..'9' || c in "._ -") c else '_'
        }.joinToString("").trim().take(100)
        return if (s.isEmpty() || s.all { it == '.' }) "tree" else s
    }

    private fun isOwn(app: Context, uri: Uri) = uri.authority == "${app.packageName}.testdocs"

    private fun displayName(app: Context, treeUri: Uri): String {
        val doc = DocumentsContract.buildDocumentUriUsingTree(treeUri, DocumentsContract.getTreeDocumentId(treeUri))
        app.contentResolver.query(doc, arrayOf(DocumentsContract.Document.COLUMN_DISPLAY_NAME), null, null, null)
            ?.use { c -> if (c.moveToFirst()) c.getString(0)?.let { return it } }
        return "tree"
    }

    private fun prefs(app: Context) = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
}
