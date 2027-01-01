package app.prism.mobile.core

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.MediaScannerConnection
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.Settings
import android.webkit.MimeTypeMap
import java.io.File

/**
 * Where downloads live. The core needs real paths (to continue files, for torrents and archives)
 * and people need to find the files, so the answer is the public `Download/Prism`:
 *
 * - Android 11 and newer: an app may create and change its own files under `Download` through
 *   ordinary paths, without any permission. They are in the Files app, stay after an update and
 *   even after the app is removed.
 * - Android 10: the same place needs the old storage permission ([needsPermission]). Without it
 *   files go to the app's own folder on the shared storage.
 *
 * Other folders (picked by the user) need "All files access" ([hasAllFiles]).
 */
object Folders {
    val public: File
        @Suppress("DEPRECATION")
        get() = File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), "Prism")

    /** The app's own folder: always writable, but gone with the app. */
    fun private(context: Context): File =
        context.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS) ?: context.filesDir.resolve("Download")

    fun default(context: Context): File = if (needsPermission(context)) private(context) else public

    /** Only Android 10, until the user allows [PERMISSION]. */
    fun needsPermission(context: Context): Boolean =
        Build.VERSION.SDK_INT < Build.VERSION_CODES.R &&
            context.checkSelfPermission(PERMISSION) != PackageManager.PERMISSION_GRANTED

    /** Android 10 without access to the shared folders: what is saved in [dir] goes with the app. */
    fun goesWithApp(context: Context, dir: String?): Boolean = needsPermission(context) && dir == private(context).path

    const val PERMISSION = Manifest.permission.WRITE_EXTERNAL_STORAGE

    fun hasAllFiles(context: Context): Boolean =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) Environment.isExternalStorageManager() else !needsPermission(context)

    /** The system's screen where the user turns "All files access" on. */
    fun allFilesIntent(context: Context): Intent? =
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) null
        else Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:${context.packageName}"))

    /** Whether the app can really write there, by trying it. Not on the main thread. */
    fun canWrite(dir: File): Boolean = runCatching {
        dir.mkdirs()
        val probe = File.createTempFile(".prism", ".tmp", dir)
        probe.delete()
    }.getOrDefault(false)

    /** A path of a folder picked in the system's picker, when it has one. */
    fun ofTree(uri: Uri): File? {
        if (uri.authority != "com.android.externalstorage.documents") return null
        val id = android.provider.DocumentsContract.getTreeDocumentId(uri)
        val volume = id.substringBefore(':')
        val path = id.substringAfter(':', "")
        val root = if (volume == "primary") Environment.getExternalStorageDirectory() else File("/storage/$volume")
        return if (path.isEmpty()) root else File(root, path)
    }

    /** A folder as people know it: "Download/Prism/Videos" without the way to the phone's storage. */
    fun shown(path: String): String = path.removePrefix(Environment.getExternalStorageDirectory().path).trim('/').ifEmpty { path }

    /** Shows a finished file in the Files app, the gallery and music players right away. */
    fun announce(context: Context, vararg paths: String) {
        if (paths.isNotEmpty()) MediaScannerConnection.scanFile(context.applicationContext, paths, null, null)
    }

    /** A picture or a video by its name: what the gallery shows. */
    fun isForGallery(path: String): Boolean {
        val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(File(path).extension.lowercase()) ?: return false
        return mime.startsWith("image/") || mime.startsWith("video/")
    }
}
