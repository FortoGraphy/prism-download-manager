package app.prism.mobile.core

import android.net.Uri
import app.prism.mobile.PrismApp
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.PrismException
import app.prism.mobile.i18n.tk
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.withTimeoutOrNull
import java.io.File
import java.io.IOException
import java.io.InputStream

/** Files with torrents that other apps open in Prism. They are data from outside, of any size. */
object Torrents {
    /** The core takes no bigger ones either. */
    internal const val MOST = 16 shl 20
    private const val DAY = 24 * 3600_000L

    internal val WRONG = tk("This isn't a torrent file.")
    internal val UNREADABLE = tk("The file can't be read. It may be damaged.")

    /** Copies what [uri] offers to the app's cache and gives its path. Throws a `PrismException`. */
    suspend fun copy(app: PrismApp, uri: String): String {
        // Not tied to the caller: the other app may never answer, and a blocked read can't be ended.
        val copying = app.scope.async(Dispatchers.IO) {
            val from = Uri.parse(uri)
            if (from.scheme != "content" || isOwn(from.authority, app.packageName)) throw failed(WRONG)
            val folder = app.cacheDir.resolve("torrents").apply { mkdirs() }
            // Left by a process that ended with the sheet open.
            folder.listFiles()?.forEach { if (System.currentTimeMillis() - it.lastModified() > DAY) it.delete() }
            val to = File.createTempFile("opened", ".torrent", folder)
            try {
                val stream = app.contentResolver.openInputStream(from) ?: throw IOException("nothing was offered")
                stream.use { if (!it.copyUpTo(to, MOST) || !to.looksLikeTorrent()) throw failed(WRONG) }
                to.path
            } catch (e: Exception) {
                to.delete()
                // Also a SecurityException: the other app gave no right to read it, or took it back.
                throw e as? PrismException ?: failed(UNREADABLE, e.toString())
            }
        }
        // As an error with words: the end of a wait would look like a sheet that was closed.
        return withTimeoutOrNull(20_000) { copying.await() } ?: throw failed(UNREADABLE)
    }

    fun forget(path: String) {
        File(path).delete()
    }

    private fun failed(key: String, detail: String? = null) = PrismException.Failed(Problem.plain(key), detail, Fix.RETRY)
}

/**
 * Whether a `content://` address leads to Prism's own data: another app must not make Prism read
 * it. A user's number may stand before the name (`0@app.prism…`), and it is still the same place.
 */
internal fun isOwn(authority: String?, app: String) = authority == null || authority.substringAfterLast('@').startsWith(app)

/** A torrent is one bencoded dictionary, `d4:info…e`. The rest is the core's to check. */
internal fun ByteArray.isBencoded(): Boolean = size > 2 && this[0] == 'd'.code.toByte() && this[1] in '1'.code.toByte()..'9'.code.toByte()

internal fun File.looksLikeTorrent(): Boolean = inputStream().use { i -> ByteArray(3).also { i.read(it) } }.isBencoded()

/** `false` when there is more than [most] bytes, or nothing at all. */
internal fun InputStream.copyUpTo(to: File, most: Int): Boolean {
    var all = 0
    to.outputStream().use { out ->
        val part = ByteArray(64 shl 10)
        var n = read(part)
        while (n >= 0) {
            all += n
            if (all > most) return false
            out.write(part, 0, n)
            n = read(part)
        }
    }
    return all > 0
}
