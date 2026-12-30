package app.pidroid.shared

import android.content.ContentResolver
import android.content.Context
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.system.Os
import android.system.OsConstants
import android.webkit.MimeTypeMap
import app.pidroid.core.SafResult
import app.pidroid.core.SafResult.Companion.NO_FD
import org.json.JSONArray
import org.json.JSONObject
import java.io.FileNotFoundException
import java.io.FileOutputStream

/** The arguments of one [SafFs.call]: [rel] the path's segments below the tree. */
data class SafArgs(val rel: List<String>, val recursive: Boolean) {
    companion object {
        /** `{"rel":[…],"recursive"?:b}`. */
        fun parse(json: String): SafArgs {
            val o = JSONObject(json)
            val rel = o.optJSONArray("rel") ?: JSONArray()
            return SafArgs(
                (0 until rel.length()).map { rel.getString(it) },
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

    /** The provider of the phone's own storage and of memory cards. */
    private const val LOCAL_STORAGE = "com.android.externalstorage.documents"

    /**
     * [op]: `stat|list|open|prepare|fill|mkdir|remove` on [tree] (a [SafTrees] name). [fd] is a `fill`'s content, which
     * stays Rust's. The reply of `open` carries a descriptor to read the document, and that of `prepare` one of the
     * storage it is on if that is known; Rust owns them. Never throws.
     */
    fun call(ctx: Context, op: String, tree: String, args: SafArgs, fd: Int): SafResult {
        val shown = "/shared/$tree" + args.rel.joinToString("") { "/$it" }
        return try {
            val treeUri = SafTrees.all(ctx)[tree] ?: throw SafError("not_found", "$shown: no such tree")
            val fs = Walk(ctx.contentResolver, treeUri, shown)
            when (op) {
                "stat" -> ok(stat(fs.walk(args.rel)))
                "list" -> ok(fs.list(args.rel))
                "open" -> SafResult(okJson(JSONObject.NULL), fs.open(args.rel).detachFd())
                "prepare" -> fs.prepare(args.rel).let { (value, storage) ->
                    SafResult(okJson(value), storage?.detachFd() ?: NO_FD)
                }
                "fill" -> ok(fs.fill(args.rel, fd))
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

    private fun ok(value: Any): SafResult = SafResult(okJson(value), NO_FD)

    private fun err(code: String, message: String) =
        SafResult(JSONObject().put("ok", false).put("code", code).put("message", message).toString(), NO_FD)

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

        /** The document, open for reading. A cloud provider's descriptor can be a pipe. */
        fun open(rel: List<String>): ParcelFileDescriptor {
            val d = walk(rel)
            if (d.isDir) throw SafError("is_directory", "$shown: is a directory")
            return read(uri(d))
        }

        private fun read(uri: Uri): ParcelFileDescriptor =
            r.openFileDescriptor(uri, "r") ?: throw SafError("unknown", "$shown: no descriptor")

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
         * Finds the document that [fill] overwrites, or creates it empty: `{"created":b,"size":n}`, and a descriptor on
         * its storage. It is opened for reading, which changes nothing, and only on the phone's own provider: a cloud
         * one would fetch the whole document for it.
         */
        fun prepare(rel: List<String>): Pair<JSONObject, ParcelFileDescriptor?> {
            val (p, name) = parent(rel)
            val existing = child(p, name)
            if (existing?.isDir == true) throw SafError("is_directory", "$shown: is a directory")
            val uri = existing?.let(::uri) ?: create(p, mimeFor(name), name)
            val storage = if (treeUri.authority == LOCAL_STORAGE) runCatching { read(uri) }.getOrNull() else null
            val value = JSONObject().put("created", existing == null).put("size", maxOf(existing?.size ?: 0, 0))
            return value to storage
        }

        /**
         * Replaces the document's content with that of descriptor [fd], from its position on. Not atomic: SAF has no
         * rename-over, so a failure partway leaves the document cut short. Rust keeps the content for that case until
         * this returns, so what is written is on storage by then, unless the provider gives a pipe.
         */
        fun fill(rel: List<String>, fd: Int): Any {
            val out = r.openOutputStream(uri(walk(rel)), "wt") ?: throw SafError("unknown", "$shown: no output stream")
            out.use {
                ParcelFileDescriptor.AutoCloseInputStream(ParcelFileDescriptor.fromFd(fd)).use { from ->
                    from.copyTo(it, 1 shl 16)
                }
                it.flush()
                val file = (it as? FileOutputStream)?.fd
                if (file != null && OsConstants.S_ISREG(Os.fstat(file).st_mode)) Os.fsync(file)
            }
            return JSONObject.NULL
        }

        fun mkdir(rel: List<String>): Any {
            val (p, name) = parent(rel)
            if (child(p, name) != null) throw SafError("invalid", "$shown: already exists")
            create(p, Document.MIME_TYPE_DIR, name)
            return JSONObject.NULL
        }

        /** `deleteDocument` (recursive for providers); a directory needs [recursive]. */
        fun remove(rel: List<String>, recursive: Boolean): Any {
            parent(rel)
            val d = walk(rel)
            if (d.isDir && !recursive) {
                throw SafError("is_directory", "$shown: is a directory (remove it with recursive)")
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
