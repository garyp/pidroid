package app.pidroid.debug

import android.content.Context
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.CancellationSignal
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.provider.DocumentsContract.Root
import android.provider.DocumentsProvider
import java.io.File
import java.io.FileNotFoundException
import java.util.concurrent.atomic.AtomicInteger

/**
 * Debug build only: a documents provider over `filesDir/testdocs`, authority
 * `<package>.testdocs`, for the `saf` self-tests (and the picker, by hand). Document ids are
 * `root` and `root/<relative path>`. The app reaches its own tree URIs without a grant (same
 * uid), so the self-tests persist no permission (Q12).
 *
 * Test hooks: [duplicate] lists one document twice in its parent's children (two children with
 * one display name, Review Focus 5); [calls] counts every document query and open.
 */
class TestDocumentsProvider : DocumentsProvider() {
    companion object {
        const val ROOT_DOC = "root"
        const val TITLE = "testdocs"

        /** A document id listed twice among its parent's children, or null. */
        @Volatile
        var duplicate: String? = null

        /** Document queries and opens served so far. */
        val calls = AtomicInteger()

        fun base(ctx: Context): File = File(ctx.filesDir, "testdocs")

        fun treeUri(ctx: Context): Uri =
            DocumentsContract.buildTreeDocumentUri("${ctx.packageName}.testdocs", ROOT_DOC)

        private val ROOT_PROJECTION = arrayOf(
            Root.COLUMN_ROOT_ID, Root.COLUMN_DOCUMENT_ID, Root.COLUMN_TITLE, Root.COLUMN_FLAGS, Root.COLUMN_ICON,
        )
        private val DOC_PROJECTION = arrayOf(
            Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE,
            Document.COLUMN_SIZE, Document.COLUMN_LAST_MODIFIED, Document.COLUMN_FLAGS,
        )
    }

    private fun base(): File = base(context!!).also { it.mkdirs() }

    /** The file of document [id]; ids with an empty, `.` or `..` segment are refused. */
    private fun file(id: String): File {
        if (id == ROOT_DOC) return base()
        val rel = id.removePrefix("$ROOT_DOC/")
        if (rel == id || rel.split('/').any { it.isEmpty() || it == "." || it == ".." }) {
            throw FileNotFoundException("bad document id $id")
        }
        return File(base(), rel)
    }

    private fun row(c: MatrixCursor, id: String, f: File) {
        val dir = f.isDirectory
        c.newRow()
            .add(Document.COLUMN_DOCUMENT_ID, id)
            .add(Document.COLUMN_DISPLAY_NAME, if (id == ROOT_DOC) TITLE else f.name)
            .add(Document.COLUMN_MIME_TYPE, if (dir) Document.MIME_TYPE_DIR else "application/octet-stream")
            .add(Document.COLUMN_SIZE, if (dir) null else f.length())
            .add(Document.COLUMN_LAST_MODIFIED, f.lastModified())
            .add(
                Document.COLUMN_FLAGS,
                Document.FLAG_SUPPORTS_DELETE or
                    if (dir) Document.FLAG_DIR_SUPPORTS_CREATE else Document.FLAG_SUPPORTS_WRITE,
            )
    }

    override fun onCreate(): Boolean = true

    override fun queryRoots(projection: Array<out String>?): Cursor =
        MatrixCursor(projection ?: ROOT_PROJECTION).apply {
            newRow()
                .add(Root.COLUMN_ROOT_ID, TITLE)
                .add(Root.COLUMN_DOCUMENT_ID, ROOT_DOC)
                .add(Root.COLUMN_TITLE, "PiDroid test docs")
                .add(Root.COLUMN_FLAGS, Root.FLAG_SUPPORTS_CREATE or Root.FLAG_SUPPORTS_IS_CHILD)
                .add(Root.COLUMN_ICON, android.R.drawable.ic_menu_save)
        }

    override fun queryDocument(documentId: String, projection: Array<out String>?): Cursor {
        calls.incrementAndGet()
        val f = file(documentId)
        if (!f.exists()) throw FileNotFoundException("no document $documentId")
        return MatrixCursor(projection ?: DOC_PROJECTION).also { row(it, documentId, f) }
    }

    override fun queryChildDocuments(parentDocumentId: String, projection: Array<out String>?, sortOrder: String?): Cursor {
        calls.incrementAndGet()
        val dir = file(parentDocumentId)
        if (!dir.isDirectory) throw FileNotFoundException("not a directory: $parentDocumentId")
        val c = MatrixCursor(projection ?: DOC_PROJECTION)
        for (f in dir.listFiles().orEmpty().sortedBy { it.name }) {
            val id = "$parentDocumentId/${f.name}"
            row(c, id, f)
            if (id == duplicate) row(c, id, f)
        }
        return c
    }

    override fun openDocument(documentId: String, mode: String, signal: CancellationSignal?): ParcelFileDescriptor {
        calls.incrementAndGet()
        val f = file(documentId)
        if (f.isDirectory) throw FileNotFoundException("is a directory: $documentId")
        return ParcelFileDescriptor.open(f, ParcelFileDescriptor.parseMode(mode))
    }

    override fun createDocument(parentDocumentId: String, mimeType: String, displayName: String): String {
        calls.incrementAndGet()
        if (displayName.isEmpty() || displayName == "." || displayName == ".." || '/' in displayName) {
            throw FileNotFoundException("bad name $displayName")
        }
        val f = File(file(parentDocumentId), displayName)
        val created = if (mimeType == Document.MIME_TYPE_DIR) f.mkdir() else f.createNewFile()
        if (!created) throw FileNotFoundException("cannot create $parentDocumentId/$displayName")
        return "$parentDocumentId/$displayName"
    }

    override fun deleteDocument(documentId: String) {
        calls.incrementAndGet()
        if (documentId == ROOT_DOC) throw FileNotFoundException("the root cannot be deleted")
        val f = file(documentId)
        if (!f.exists() || !f.deleteRecursively()) throw FileNotFoundException("cannot delete $documentId")
    }

    override fun isChildDocument(parentDocumentId: String, documentId: String): Boolean =
        documentId.startsWith("$parentDocumentId/")
}
