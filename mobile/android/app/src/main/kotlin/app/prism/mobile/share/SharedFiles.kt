package app.prism.mobile.share

import android.net.Uri
import app.prism.mobile.PrismApp
import app.prism.mobile.core.Problem
import app.prism.mobile.core.Torrents
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.PrismException
import app.prism.mobile.core.isBencoded
import app.prism.mobile.i18n.tk
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.withTimeoutOrNull

/** What a file another app shared is to Prism. */
sealed interface Given {
    data class Torrent(val uri: Uri) : Given
    data class Links(val text: String) : Given
}

/** Files shared to Prism. They are data from outside: of any size, and their names may lie. */
internal object SharedFiles {
    /** More at once is hardly meant. */
    const val MOST = 50

    /** Enough for as long a text as is taken, in any encoding. */
    private const val HEAD = 1 shl 20

    private val STRANGE = tk("This is neither a torrent nor a text with links.")

    /** Looks into the file, not at its name. Throws a `PrismException`. */
    suspend fun read(app: PrismApp, uri: Uri): Given {
        // Not tied to the caller: the other app may never answer, and a blocked read can't be ended.
        val reading = app.scope.async(Dispatchers.IO) {
            try {
                app.contentResolver.openInputStream(uri)?.use { it.readNBytes2(HEAD) }
            } catch (e: Exception) {
                // Also a SecurityException: the other app gave no right to read it, or took it back.
                throw PrismException.Failed(Problem.plain(Torrents.UNREADABLE), e.toString(), Fix.RETRY)
            }
        }
        val head = withTimeoutOrNull(20_000) { reading.await() } ?: throw PrismException.Failed(Problem.plain(Torrents.UNREADABLE), null, Fix.RETRY)
        if (head.isBencoded()) return Given.Torrent(uri)
        return textOf(head)?.takeIf { it.isNotBlank() }?.let { Given.Links(Shared.capped(it)) }
            ?: throw PrismException.Failed(Problem.plain(STRANGE), null, Fix.NONE)
    }

    private fun java.io.InputStream.readNBytes2(most: Int): ByteArray {
        // readNBytes() is a method of Android 13.
        val out = java.io.ByteArrayOutputStream()
        val part = ByteArray(64 shl 10)
        while (out.size() < most) {
            val n = read(part, 0, minOf(part.size, most - out.size()))
            if (n < 0) break
            out.write(part, 0, n)
        }
        return out.toByteArray()
    }
}

/** The text in a file, `null` when it is something else. Windows also saves lists as UTF-16. */
internal fun textOf(bytes: ByteArray): String? {
    fun begins(vararg mark: Int) = bytes.size >= mark.size && mark.indices.all { bytes[it] == mark[it].toByte() }
    return when {
        begins(0xFF, 0xFE) -> String(bytes, 2, bytes.size - 2, Charsets.UTF_16LE)
        begins(0xFE, 0xFF) -> String(bytes, 2, bytes.size - 2, Charsets.UTF_16BE)
        // No text has a zero in it, and every other file has one soon.
        bytes.any { it == 0.toByte() } -> null
        else -> String(bytes, Charsets.UTF_8).removePrefix("\uFEFF")
    }
}
