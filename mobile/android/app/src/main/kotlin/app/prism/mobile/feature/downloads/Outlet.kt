package app.prism.mobile.feature.downloads

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.ComponentName
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.MediaScannerConnection
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.PersistableBundle
import android.provider.MediaStore
import android.util.Log
import android.webkit.MimeTypeMap
import androidx.core.content.FileProvider
import app.prism.mobile.core.Folders
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.format.Tone
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.prism
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import java.io.File
import java.io.IOException

/** Finished files on their way to other apps: open, share, show in the gallery, copy an address. */
object Outlet {
    /** More files than this don't fit into what the system passes from one app to another. */
    /** The clipboard keeps it with what Prism has copied, so Prism does not offer it back. */
    const val LABEL = "Prism"

    private const val MOST = 100
    private const val UNKNOWN = "application/octet-stream"

    fun mime(path: String): String =
        MimeTypeMap.getSingleton().getMimeTypeFromExtension(path.substringAfterLast('.', "").lowercase()) ?: UNKNOWN

    /**
     * An address other apps may read. The system's own index of files knows everything in the
     * public folders; the app's own folder goes through its `FileProvider`, when it has one.
     */
    private suspend fun uri(context: Context, file: File): Uri? {
        runCatching { FileProvider.getUriForFile(context, "${context.packageName}.files", file) }.getOrNull()?.let { return it }
        val found = CompletableDeferred<Uri?>()
        MediaScannerConnection.scanFile(context.applicationContext, arrayOf(file.path), null) { _, uri -> found.complete(uri) }
        return withTimeoutOrNull(6_000) { found.await() }
    }

    private fun Context.go(i: Intent) = startActivity(if (this is Activity) i else i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))

    private fun say(context: Context, key: String) = context.prism.messages.problem(Problem(Problem.plain(key), Fix.NONE))

    /** Opens a file in the app the user has for it. */
    fun open(context: Context, path: String) {
        context.prism.scope.launch {
            val file = File(path)
            if (!withContext(Dispatchers.IO) { file.exists() }) return@launch say(context, GONE)
            val uri = uri(context, file) ?: return@launch say(context, CLOSED)
            val i = Intent(Intent.ACTION_VIEW).setDataAndType(uri, mime(path)).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            try {
                context.go(real(context, i) ?: throw ActivityNotFoundException())
            } catch (e: RuntimeException) {
                // Nobody is there for it, or the one who is keeps its window from other apps.
                if (e !is ActivityNotFoundException && e !is SecurityException) throw e
                context.prism.messages.toast(t(NOBODY), "status-error", Tone.Warning, t("Share")) { share(context, listOf(path)) }
            }
        }
    }

    /**
     * Google Play services offer to take every file of an unknown kind for a ticket. When it is
     * none, their window closes at once and nothing was said. They don't count: `null` when nobody
     * else is there, a choice of the others when somebody is.
     */
    private fun real(context: Context, i: Intent): Intent? {
        if (i.type != UNKNOWN) return i
        val all = context.packageManager.queryIntentActivities(i, PackageManager.MATCH_DEFAULT_ONLY).map { it.activityInfo }
        val tickets = all.filter { it.packageName == "com.google.android.gms" }
        if (tickets.isEmpty()) return i
        if (tickets.size == all.size) return null
        return Intent.createChooser(i, null).putExtra(Intent.EXTRA_EXCLUDE_COMPONENTS, tickets.map { ComponentName(it.packageName, it.name) }.toTypedArray())
    }

    /** The system's sheet with the files. Folders (torrents) go file by file. */
    fun share(context: Context, paths: List<String>) {
        context.prism.scope.launch {
            val files = withContext(Dispatchers.IO) { paths.map(::File).flatMap { f -> if (f.isDirectory) f.walkTopDown().filter { it.isFile }.take(MOST + 1).toList() else listOf(f).filter { it.exists() } } }
            if (files.isEmpty()) return@launch say(context, GONE)
            if (files.size > MOST) return@launch say(context, MANY)
            val uris = files.mapNotNull { uri(context, it) }
            if (uris.isEmpty()) return@launch say(context, CLOSED)
            val types = files.map { mime(it.path) }.toSet()
            val type = types.singleOrNull() ?: types.map { it.substringBefore('/') }.toSet().singleOrNull()?.let { "$it/*" } ?: "*/*"
            val i = if (uris.size == 1) Intent(Intent.ACTION_SEND).putExtra(Intent.EXTRA_STREAM, uris[0])
            else Intent(Intent.ACTION_SEND_MULTIPLE).putParcelableArrayListExtra(Intent.EXTRA_STREAM, ArrayList(uris))
            i.setType(type).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            // The system's sheet draws its preview from here and gives the right to read with it.
            i.clipData = ClipData(null, arrayOf(type), ClipData.Item(uris[0])).apply { uris.drop(1).forEach { addItem(ClipData.Item(it)) } }
            context.go(Intent.createChooser(i, null))
        }
    }

    /** The system's sheet with an address. */
    fun shareLink(context: Context, link: String) = context.go(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, link), null))

    /** Whether the gallery can't see it where it is: only then a copy for it makes sense. */
    fun hiddenFromGallery(context: Context, path: String): Boolean {
        val type = mime(path).substringBefore('/')
        return (type == "image" || type == "video") && path.startsWith(Folders.private(context).path)
    }

    /** Puts a copy of pictures and videos where the gallery looks. */
    fun toGallery(context: Context, paths: List<String>) {
        val app = context.prism
        app.scope.launch {
            try {
                val done = withContext(Dispatchers.IO) { paths.count { copyToGallery(app, File(it)) } }
                if (done > 0) app.messages.toast(t("Saved to Gallery"), "images") else say(context, GONE)
            } catch (e: IOException) {
                app.messages.problem(Problem(Problem.plain(NO_COPY), Fix.FREE_SPACE, e.message)) { app.messages.dismiss() }
            }
        }
    }

    private fun copyToGallery(context: Context, file: File): Boolean {
        val type = mime(file.path)
        val video = type.startsWith("video/")
        if (!file.isFile || !video && !type.startsWith("image/")) return false
        val into = if (video) MediaStore.Video.Media.EXTERNAL_CONTENT_URI else MediaStore.Images.Media.EXTERNAL_CONTENT_URI
        val row = ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, file.name)
            put(MediaStore.MediaColumns.MIME_TYPE, type)
            put(MediaStore.MediaColumns.RELATIVE_PATH, (if (video) Environment.DIRECTORY_MOVIES else Environment.DIRECTORY_PICTURES) + "/Prism")
            put(MediaStore.MediaColumns.IS_PENDING, 1)
        }
        val resolver = context.contentResolver
        val uri = resolver.insert(into, row) ?: return false
        try {
            (resolver.openOutputStream(uri) ?: throw IOException("no place")).use { out -> file.inputStream().use { it.copyTo(out, 1 shl 18) } }
            resolver.update(uri, ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) }, null, null)
            return true
        } catch (e: IOException) {
            // Half a video in the gallery helps nobody.
            resolver.delete(uri, null, null)
            throw e
        }
    }

    /** The most that is surely taken: the parcel to the system has about a megabyte, two bytes a letter. */
    private const val MOST_COPIED = 200_000

    fun copy(context: Context, whole: String, said: String, secret: Boolean = false) {
        if (whole.length > MOST_COPIED) return context.prism.messages.toast(t("That's too much to copy at once. Choose fewer of them."), "status-error", Tone.Danger)
        val clip = ClipData.newPlainText(LABEL, whole)
        if (secret && Build.VERSION.SDK_INT >= 33) clip.description.extras = PersistableBundle().apply { putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true) }
        try {
            context.getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
        } catch (e: RuntimeException) {
            // The system takes only about a megabyte at once, on some phones less.
            Log.w("Prism", "nothing was copied", e)
            context.prism.messages.toast(t("That's too much to copy at once. Choose fewer of them."), "status-error", Tone.Danger)
            return
        }
        // Android 13 and newer shows by itself what was copied.
        if (Build.VERSION.SDK_INT < 33) context.prism.messages.toast(said, "copy")
    }

    private val GONE = tk("The file isn't there any more.")
    private val CLOSED = tk("Other apps can't read this folder. Move the file to Download/Prism first.")
    private val NOBODY = tk("No app on this device can open this file.")
    private val MANY = tk("That's too many files to share at once. Choose fewer of them.")
    private val NO_COPY = tk("There isn't enough space for a copy in the Gallery.")
}
