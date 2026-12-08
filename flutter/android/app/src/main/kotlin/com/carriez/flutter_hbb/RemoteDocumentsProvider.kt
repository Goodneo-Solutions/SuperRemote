package com.carriez.flutter_hbb

import android.content.Context
import android.database.Cursor
import android.database.MatrixCursor
import android.os.Build
import android.os.CancellationSignal
import android.os.Handler
import android.os.HandlerThread
import android.os.ParcelFileDescriptor
import android.os.ProxyFileDescriptorCallback
import android.os.storage.StorageManager
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.provider.DocumentsContract.Root
import android.provider.DocumentsProvider
import android.system.ErrnoException
import android.system.OsConstants
import ffi.FFI
import org.json.JSONArray
import org.json.JSONObject
import java.io.FileNotFoundException

/**
 * SuperRemote (SRM28): the files of other machines in the system's Files app. Android mounts no
 * disk for an app, so a device this phone reached as a controller, and a folder a controller
 * offers to this phone, are each a place here. Nothing is kept on the phone: every question is
 * asked of the machine while its session lasts, and a place is gone when its session ends.
 *
 * A document's ID is "<place>:<path>", the path absolute with "/" between names.
 */
class RemoteDocumentsProvider : DocumentsProvider() {
    private val rootColumns = arrayOf(Root.COLUMN_ROOT_ID, Root.COLUMN_FLAGS, Root.COLUMN_ICON,
        Root.COLUMN_TITLE, Root.COLUMN_SUMMARY, Root.COLUMN_DOCUMENT_ID)
    private val documentColumns = arrayOf(Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME,
        Document.COLUMN_MIME_TYPE, Document.COLUMN_FLAGS, Document.COLUMN_SIZE,
        Document.COLUMN_LAST_MODIFIED)
    private val reader by lazy { HandlerThread("remote-documents").apply { start() } }

    override fun onCreate(): Boolean = true

    /** Asks the core. An answer with an error is thrown as what the Files app understands. */
    private fun ask(request: JSONObject): Any? {
        val answer = JSONObject(FFI.driveAsk(request.toString()))
        if (answer.has("error")) {
            when (val error = answer.getString("error")) {
                "not_found", "gone" -> throw FileNotFoundException(error)
                else -> throw IllegalStateException(error)
            }
        }
        return answer.opt("value")
    }

    private fun place(documentId: String): Pair<String, String> {
        val at = documentId.indexOf(':')
        if (at <= 0) throw FileNotFoundException(documentId)
        val path = documentId.substring(at + 1)
        if (!path.startsWith("/") || path.split('/').any { it == ".." }) {
            throw FileNotFoundException(documentId)
        }
        return documentId.substring(0, at) to path
    }

    private fun request(op: String, documentId: String): JSONObject {
        val (id, path) = place(documentId)
        return JSONObject().put("op", op).put("id", id).put("path", path)
    }

    private fun child(parentDocumentId: String, name: String): String =
        if (parentDocumentId.endsWith("/")) parentDocumentId + name else "$parentDocumentId/$name"

    private fun checkName(name: String): String {
        require(name.isNotEmpty() && name != "." && name != ".." && !name.contains('/') &&
            !name.contains('\\')) { "Invalid name" }
        return name
    }

    private fun places(): JSONArray = ask(JSONObject().put("op", "places")) as? JSONArray ?: JSONArray()

    override fun queryRoots(projection: Array<out String>?): Cursor {
        val cursor = MatrixCursor(projection ?: rootColumns)
        val found = places()
        for (i in 0 until found.length()) {
            val place = found.getJSONObject(i)
            cursor.newRow()
                .add(Root.COLUMN_ROOT_ID, place.getString("id"))
                .add(Root.COLUMN_FLAGS, Root.FLAG_SUPPORTS_CREATE or Root.FLAG_SUPPORTS_IS_CHILD)
                .add(Root.COLUMN_ICON, R.mipmap.ic_launcher)
                .add(Root.COLUMN_TITLE, place.getString("name"))
                .add(Root.COLUMN_SUMMARY, "SuperRemote")
                .add(Root.COLUMN_DOCUMENT_ID, place.getString("id") + ":/")
        }
        cursor.setNotificationUri(context!!.contentResolver,
            DocumentsContract.buildRootsUri(authority(context!!)))
        return cursor
    }

    private fun addRow(cursor: MatrixCursor, documentId: String, entry: JSONObject, name: String) {
        val directory = entry.optBoolean("dir")
        val flags = if (directory) {
            Document.FLAG_DIR_SUPPORTS_CREATE or Document.FLAG_SUPPORTS_DELETE or
                Document.FLAG_SUPPORTS_RENAME
        } else {
            Document.FLAG_SUPPORTS_WRITE or Document.FLAG_SUPPORTS_DELETE or
                Document.FLAG_SUPPORTS_RENAME or Document.FLAG_SUPPORTS_MOVE
        }
        cursor.newRow()
            .add(Document.COLUMN_DOCUMENT_ID, documentId)
            .add(Document.COLUMN_DISPLAY_NAME, name)
            .add(Document.COLUMN_MIME_TYPE,
                if (directory) Document.MIME_TYPE_DIR else DocumentTree.mime(name))
            .add(Document.COLUMN_FLAGS, flags)
            .add(Document.COLUMN_SIZE, if (directory) null else entry.optLong("size"))
            .add(Document.COLUMN_LAST_MODIFIED, entry.optLong("modified") * 1000L)
    }

    override fun queryDocument(documentId: String, projection: Array<out String>?): Cursor {
        val cursor = MatrixCursor(projection ?: documentColumns)
        val (id, path) = place(documentId)
        if (path == "/") {
            // The place itself: named as the Files app lists it.
            var name = id
            val found = places()
            for (i in 0 until found.length()) {
                val place = found.getJSONObject(i)
                if (place.getString("id") == id) name = place.getString("name")
            }
            if (found.length() == 0) throw FileNotFoundException(documentId)
            cursor.newRow()
                .add(Document.COLUMN_DOCUMENT_ID, documentId)
                .add(Document.COLUMN_DISPLAY_NAME, name)
                .add(Document.COLUMN_MIME_TYPE, Document.MIME_TYPE_DIR)
                .add(Document.COLUMN_FLAGS, Document.FLAG_DIR_SUPPORTS_CREATE)
                .add(Document.COLUMN_SIZE, null)
                .add(Document.COLUMN_LAST_MODIFIED, null)
            return cursor
        }
        val entry = ask(request("stat", documentId)) as JSONObject
        addRow(cursor, documentId, entry, path.trimEnd('/').substringAfterLast('/'))
        return cursor
    }

    override fun queryChildDocuments(
        parentDocumentId: String, projection: Array<out String>?, sortOrder: String?
    ): Cursor {
        val cursor = MatrixCursor(projection ?: documentColumns)
        val listed = ask(request("list", parentDocumentId)) as JSONArray
        for (i in 0 until listed.length()) {
            val entry = listed.getJSONObject(i)
            val name = entry.getString("name")
            addRow(cursor, child(parentDocumentId, name), entry, name)
        }
        cursor.setNotificationUri(context!!.contentResolver, childrenUri(parentDocumentId))
        return cursor
    }

    private fun childrenUri(parentDocumentId: String) =
        DocumentsContract.buildChildDocumentsUri(authority(context!!), parentDocumentId)

    /** The Files app looks again at the folder a document is in. */
    private fun changedIn(documentId: String) {
        val (id, path) = place(documentId)
        val parent = path.trimEnd('/').substringBeforeLast('/').ifEmpty { "/" }
        context!!.contentResolver.notifyChange(childrenUri("$id:$parent"), null)
    }

    override fun isChildDocument(parentDocumentId: String, documentId: String): Boolean {
        val (parentPlace, parentPath) = place(parentDocumentId)
        val (documentPlace, path) = place(documentId)
        return parentPlace == documentPlace &&
            (path == parentPath || path.startsWith(parentPath.trimEnd('/') + "/"))
    }

    override fun createDocument(parentDocumentId: String, mimeType: String, displayName: String): String {
        val documentId = child(parentDocumentId, checkName(displayName))
        ask(request(if (mimeType == Document.MIME_TYPE_DIR) "mkdir" else "create", documentId))
        changedIn(documentId)
        return documentId
    }

    override fun deleteDocument(documentId: String) {
        ask(request("remove", documentId))
        changedIn(documentId)
    }

    override fun renameDocument(documentId: String, displayName: String): String {
        val (id, path) = place(documentId)
        val to = path.trimEnd('/').substringBeforeLast('/') + "/" + checkName(displayName)
        ask(request("rename", documentId).put("to", to))
        changedIn(documentId)
        return "$id:$to"
    }

    override fun moveDocument(
        sourceDocumentId: String, sourceParentDocumentId: String, targetParentDocumentId: String
    ): String {
        val (id, path) = place(sourceDocumentId)
        val (targetPlace, targetPath) = place(targetParentDocumentId)
        require(id == targetPlace) { "A document moves inside its own place" }
        val to = targetPath.trimEnd('/') + "/" + path.trimEnd('/').substringAfterLast('/')
        ask(request("rename", sourceDocumentId).put("to", to))
        changedIn(sourceDocumentId)
        changedIn("$id:$to")
        return "$id:$to"
    }

    /** The file is read and written where it is, part by part: nothing is copied to the phone. */
    override fun openDocument(
        documentId: String, mode: String, signal: CancellationSignal?
    ): ParcelFileDescriptor {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
            throw UnsupportedOperationException("Android 8 or newer is needed to open a remote file")
        }
        val (id, path) = place(documentId)
        if (mode.contains('t')) ask(request("truncate", documentId))
        val storage = context!!.getSystemService(Context.STORAGE_SERVICE) as StorageManager
        val callback = object : ProxyFileDescriptorCallback() {
            override fun onGetSize(): Long = try {
                (ask(request("stat", documentId)) as JSONObject).optLong("size")
            } catch (error: Exception) {
                throw ErrnoException("stat", OsConstants.EIO)
            }

            override fun onRead(offset: Long, size: Int, data: ByteArray): Int {
                val read = FFI.driveRead(id, path, offset, size)
                    ?: throw ErrnoException("read", OsConstants.EIO)
                System.arraycopy(read, 0, data, 0, read.size)
                return read.size
            }

            override fun onWrite(offset: Long, size: Int, data: ByteArray): Int {
                val part = if (size == data.size) data else data.copyOf(size)
                if (!FFI.driveWrite(id, path, offset, part)) {
                    throw ErrnoException("write", OsConstants.EIO)
                }
                return size
            }

            override fun onFsync() {}

            override fun onRelease() {}
        }
        return storage.openProxyFileDescriptor(
            ParcelFileDescriptor.parseMode(mode), callback, Handler(reader.looper))
    }

    companion object {
        fun authority(context: Context): String = context.packageName + ".remote.documents"

        /** The Files app looks again at which places there are. */
        fun placesChanged(context: Context) {
            context.contentResolver.notifyChange(
                DocumentsContract.buildRootsUri(authority(context)), null)
        }
    }
}
