package app.prism.mobile.feature.send

import android.content.ContentResolver
import android.content.Context
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.MediaStore
import android.provider.OpenableColumns
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.PrismException
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.tk
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import java.io.File
import java.io.IOException

/** A file picked in another app. Its name comes from there, so it is only a name and never a path. */
internal class Picked(val name: String, val size: Long?, private val open: () -> java.io.InputStream, /** Where it lies, when Prism may read it there. */ val file: File?) {
    fun read() = open()
}

internal fun describe(context: Context, uri: Uri): Picked {
    val from = context.contentResolver
    var name: String? = null
    var size: Long? = null
    var data: String? = null
    runCatching {
        from.query(uri, null, null, null, null)?.use { c ->
            if (!c.moveToFirst()) return@use
            fun text(column: String) = c.getColumnIndex(column).takeIf { it >= 0 && !c.isNull(it) }?.let(c::getString)
            name = text(OpenableColumns.DISPLAY_NAME)
            size = text(OpenableColumns.SIZE)?.toLongOrNull()?.takeIf { it >= 0 }
            @Suppress("DEPRECATION")
            data = text(MediaStore.MediaColumns.DATA)
        }
    }
    val file = (data ?: place(uri))?.let(::File)?.takeIf { it.isFile && it.canRead() && (size == null || it.length() == size) }
    return Picked(plainName(file?.name ?: name ?: uri.lastPathSegment ?: "file"), file?.length() ?: size, { open(from, uri) }, file)
}

/** The path of a file picked in the phone's own storage: "primary:Download/film.mp4". */
private fun place(uri: Uri): String? {
    if (uri.authority != "com.android.externalstorage.documents") return null
    val id = runCatching { DocumentsContract.getDocumentId(uri) }.getOrNull() ?: return null
    val inside = id.substringAfter("primary:", "").takeIf { it.isNotEmpty() && ".." !in it.split('/') } ?: return null
    return "/storage/emulated/0/$inside"
}

private fun open(from: ContentResolver, uri: Uri) = from.openInputStream(uri) ?: throw IOException("nothing to read")

internal fun plainName(name: String): String =
    shown(name.substringAfterLast('/').substringAfterLast('\\')).filter { it >= ' ' && it != '\u007f' }.trim('.', ' ').take(120).ifEmpty { "file" }

/** "photo.jpg", then "photo (2).jpg". */
internal fun freeName(name: String, taken: Set<String>): String {
    if (name.lowercase() !in taken) return name
    val dot = name.lastIndexOf('.').takeIf { it > 0 } ?: name.length
    return generateSequence(2) { it + 1 }.map { "${name.take(dot)} ($it)${name.drop(dot)}" }.first { it.lowercase() !in taken }
}

private val FULL = tk("There isn't enough space on this device.")
private val UNREADABLE = tk("A file to send couldn’t be read.")

/**
 * The files as the core can send them. What Prism may read where it lies stays there; the rest is
 * copied to [dir], because other apps only lend their files.
 */
internal suspend fun bring(files: List<Picked>, dir: File, report: (Long) -> Unit): List<File> {
    val need = files.filter { it.file == null }.sumOf { it.size ?: 0 }
    if (need > 0) {
        dir.mkdirs()
        // Some room stays for the phone itself.
        if (dir.usableSpace < need + 50_000_000) throw PrismException.Failed(Problem.plain(FULL), null, Fix.FREE_SPACE)
    }
    var done = 0L
    var told = 0L
    val taken = HashSet<String>()
    val buffer = ByteArray(256 * 1024)
    return files.map { f ->
        f.file?.let { done += it.length(); report(done); return@map it }
        dir.mkdirs()
        val to = File(dir, freeName(f.name, taken).also { taken += it.lowercase() })
        try {
            f.read().use { from ->
                to.outputStream().use { out ->
                    while (true) {
                        currentCoroutineContext().ensureActive()
                        val n = from.read(buffer)
                        if (n < 0) break
                        out.write(buffer, 0, n)
                        done += n
                        if (System.nanoTime() - told > 100_000_000) {
                            told = System.nanoTime()
                            report(done)
                        }
                    }
                }
            }
        } catch (e: IOException) {
            throw PrismException.Failed(Problem.plain(if (dir.usableSpace < 1_000_000) FULL else UNREADABLE), e.toString(), if (dir.usableSpace < 1_000_000) Fix.FREE_SPACE else Fix.NONE)
        } catch (e: SecurityException) {
            throw PrismException.Failed(Problem.plain(UNREADABLE), e.toString(), Fix.NONE)
        }
        to
    }
}
