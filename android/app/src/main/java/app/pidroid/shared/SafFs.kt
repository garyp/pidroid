package app.pidroid.shared

import android.content.ContentResolver
import android.content.Context
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.webkit.MimeTypeMap
import app.pidroid.core.SafResult
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.FileNotFoundException

/** The arguments of one [SafFs.call]: [rel] the path's segments below the tree. */
data class SafArgs(val rel: List<String>, val max: Long?, val recursive: Boolean) {
    companion object {
        /** `{"rel":[…],"max"?:n,"recursive"?:b}`. */
        fun parse(json: String): SafArgs {
            val o = JSONObject(json)
            val rel = o.optJSONArray("rel") ?: JSONArray()
            return SafArgs(
                (0 until rel.length()).map { rel.getString(it) },
                if (o.has("max")) o.getLong("max") else null,
                o.optBoolean("recursive", false),
            )
        }
    }
}

/**
 * `/shared` over the Storage Access Framework: walks from a tree's root through
 * `buildChildDocumentsUriUsingTree` queries, matching display names exactly. A name two children
 * share is `invalid` (`ambiguous name`), never the first match; a missing document is
 * `not_found`. Rust has authorized the operation before it gets here, and has validated [SafArgs.rel]
 * (no empty, `.` or `..` segment, no `/`).
 */
object SafFs {
    private class SafError(val code: String, message: String) : Exception(message)

    private class Doc(val id: String, val name: String, val mime: String, val size: Long, val mtime: Long) {
        val isDir get() = mime == Document.MIME_TYPE_DIR
    }

    private val PROJECTION = arrayOf(
        Document.COLUMN_DOCUMENT_ID,
        Document.COLUMN_DISPLAY_NAME,
        Document.COLUMN_MIME_TYPE,
        Document.COLUMN_SIZE,
        Document.COLUMN_LAST_MODIFIED,
    )

    /** [op]: `stat|list|read|write|mkdir|remove` on [tree] (a [SafTrees] name). Never throws. */
    fun call(ctx: Context, op: String, tree: String, args: SafArgs, data: ByteArray?): SafResult {
        val shown = "/shared/$tree" + args.rel.joinToString("") { "/$it" }
        return try {
            val treeUri = SafTrees.all(ctx)[tree] ?: throw SafError("not_found", "$shown: no such tree")
            val fs = Walk(ctx.contentResolver, treeUri, shown)
            when (op) {
                "stat" -> ok(stat(fs.walk(args.rel)))
                "list" -> ok(fs.list(args.rel))
                "read" -> SafResult(okJson(JSONObject.NULL), fs.read(args.rel, args.max ?: Long.MAX_VALUE))
                "write" -> ok(fs.write(args.rel, data ?: ByteArray(0)))
                "mkdir" -> ok(fs.mkdir(args.rel))
                "remove" -> ok(fs.remove(args.rel, args.recursive))
                else -> throw SafError("not_supported", "$shown: $op is not supported")
            }
        } catch (e: SafError) {
            err(e.code, e.message ?: e.code)
        } catch (e: FileNotFoundException) {
            err("not_found", "$shown: ${e.message}")
        } catch (e: SecurityException) {
            err("permission_denied", "$shown: $e")
        } catch (e: Exception) {
            err("unknown", "$shown: $e")
        }
    }

    private fun okJson(value: Any): String = JSONObject().put("ok", true).put("value", value).toString()

    private fun ok(value: Any): SafResult = SafResult(okJson(value), null)

    private fun err(code: String, message: String) =
        SafResult(JSONObject().put("ok", false).put("code", code).put("message", message).toString(), null)

    private fun stat(d: Doc): JSONObject = JSONObject()
        .put("kind", if (d.isDir) "directory" else "file")
        .put("size", if (d.isDir) 0 else maxOf(d.size, 0))
        .put("mtimeMs", maxOf(d.mtime, 0))

    /** One operation's view of tree [treeUri]; [shown] is the VFS path, for messages. */
    private class Walk(val r: ContentResolver, val treeUri: Uri, val shown: String) {
        fun uri(d: Doc): Uri = DocumentsContract.buildDocumentUriUsingTree(treeUri, d.id)

        fun root(): Doc {
            val uri = DocumentsContract.buildDocumentUriUsingTree(treeUri, DocumentsContract.getTreeDocumentId(treeUri))
            return rows(uri).firstOrNull() ?: throw SafError("not_found", "$shown: the tree is gone")
        }

        fun children(parent: Doc): List<Doc> =
            rows(DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, parent.id))

        /** The child of [parent] named [name] exactly; two of them are `invalid`. */
        fun child(parent: Doc, name: String): Doc? {
            val found = children(parent).filter { it.name == name }
            if (found.size > 1) throw SafError("invalid", "$shown: ambiguous name: $name")
            return found.firstOrNull()
        }

        /** The document at [rel]. */
        fun walk(rel: List<String>): Doc {
            var d = root()
            for (name in rel) {
                if (!d.isDir) throw SafError("not_directory", "$shown: not a directory")
                d = child(d, name) ?: throw SafError("not_found", "$shown: no such file or directory")
            }
            return d
        }

        fun list(rel: List<String>): JSONArray {
            val d = walk(rel)
            if (!d.isDir) throw SafError("not_directory", "$shown: not a directory")
            val out = JSONArray()
            for (c in children(d)) out.put(stat(c).put("name", c.name))
            return out
        }

        fun read(rel: List<String>, max: Long): ByteArray {
            val d = walk(rel)
            if (d.isDir) throw SafError("is_directory", "$shown: is a directory")
            val input = r.openInputStream(uri(d)) ?: throw SafError("unknown", "$shown: no input stream")
            return input.use {
                val out = ByteArrayOutputStream()
                val buf = ByteArray(64 * 1024)
                while (true) {
                    val n = it.read(buf)
                    if (n < 0) break
                    out.write(buf, 0, n)
                    if (out.size() > max) throw SafError("invalid", "LimitExceeded: $shown is larger than $max bytes")
                }
                out.toByteArray()
            }
        }

        /** The parent directory of [rel] (not the tree's root itself) and the last name. */
        private fun parent(rel: List<String>): Pair<Doc, String> {
            if (rel.isEmpty()) throw SafError("permission_denied", "$shown: trees are added and removed by the user")
            val p = walk(rel.dropLast(1))
            if (!p.isDir) throw SafError("not_directory", "$shown: not a directory")
            return p to rel.last()
        }

        /** Creates [name] in [parent]; a provider that names it otherwise is refused. */
        private fun create(parent: Doc, mime: String, name: String): Uri {
            val uri = DocumentsContract.createDocument(r, uri(parent), mime, name)
                ?: throw SafError("unknown", "$shown: the provider created nothing")
            val got = rows(uri).firstOrNull()?.name
            if (got != name) {
                DocumentsContract.deleteDocument(r, uri)
                throw SafError("invalid", "$shown: the provider named it ${JSONObject.quote(got)}")
            }
            return uri
        }

        /**
         * Create or replace. Not atomic: SAF has no rename-over, so a failure partway (provider
         * error, storage full) can leave a newly created empty file, or the old file truncated
         * (`"wt"`) and partly written. The caller sees the error; nothing is rolled back.
         */
        fun write(rel: List<String>, data: ByteArray): Any {
            val (p, name) = parent(rel)
            val existing = child(p, name)
            if (existing?.isDir == true) throw SafError("is_directory", "$shown: is a directory")
            val uri = existing?.let(::uri) ?: create(p, mimeFor(name), name)
            val out = r.openOutputStream(uri, "wt") ?: throw SafError("unknown", "$shown: no output stream")
            out.use { it.write(data) }
            return JSONObject.NULL
        }

        fun mkdir(rel: List<String>): Any {
            val (p, name) = parent(rel)
            if (child(p, name) != null) throw SafError("invalid", "$shown: already exists")
            create(p, Document.MIME_TYPE_DIR, name)
            return JSONObject.NULL
        }

        /** `deleteDocument` (recursive for providers); a non-empty directory needs [recursive]. */
        fun remove(rel: List<String>, recursive: Boolean): Any {
            parent(rel)
            val d = walk(rel)
            if (d.isDir && !recursive && children(d).isNotEmpty()) {
                throw SafError("invalid", "$shown: directory not empty (remove it with recursive)")
            }
            if (!DocumentsContract.deleteDocument(r, uri(d))) throw SafError("unknown", "$shown: not deleted")
            return JSONObject.NULL
        }

        /** The rows of a document or children query; a provider that answers nothing is `not_found`. */
        private fun rows(uri: Uri): List<Doc> {
            val c = r.query(uri, PROJECTION, null, null, null)
                ?: throw SafError("not_found", "$shown: the provider answered nothing")
            return c.use {
                val out = ArrayList<Doc>()
                while (it.moveToNext()) {
                    val id = it.getString(0) ?: continue
                    val name = it.getString(1) ?: continue
                    out += Doc(
                        id,
                        name,
                        it.getString(2) ?: "application/octet-stream",
                        if (it.isNull(3)) 0 else it.getLong(3),
                        if (it.isNull(4)) 0 else it.getLong(4),
                    )
                }
                out
            }
        }
    }

    /** The MIME type a provider keeps [name]'s extension for. */
    private fun mimeFor(name: String): String =
        MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase())
            ?: "application/octet-stream"
}
