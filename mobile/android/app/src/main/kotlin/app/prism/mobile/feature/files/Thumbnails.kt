package app.prism.mobile.feature.files

import android.content.Context
import android.graphics.Bitmap
import android.media.MediaMetadataRetriever
import android.media.ThumbnailUtils
import android.os.CancellationSignal
import android.util.LruCache
import android.util.Size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import app.prism.mobile.core.ffi.LibraryFile
import app.prism.mobile.format.formatClock
import coil3.ImageLoader
import coil3.decode.DataSource
import coil3.decode.ImageSource
import coil3.fetch.FetchResult
import coil3.fetch.Fetcher
import coil3.fetch.SourceFetchResult
import coil3.request.ImageRequest
import coil3.request.Options
import java.io.File
import java.io.IOException
import java.security.MessageDigest
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext

/** A small picture of a file: a frame of a video, the cover of a song, a smaller picture. */
data class FilePicture(val path: String, val changed: Long)

/**
 * For Coil: the thumbnail of a file, made by the system away from the main thread, two at a time, and
 * kept on the disk. The same file with another time of its last change gets a new one.
 */
fun thumbnail(context: Context, path: String, changed: Long = 0): ImageRequest =
    ImageRequest.Builder(context).data(FilePicture(path, changed)).fetcherFactory(ThumbnailFetcher.Factory(context.applicationContext), FilePicture::class)
        .memoryCacheKey("file:$path:$changed").diskCacheKey(key(path, changed)).build()

private fun key(path: String, changed: Long): String =
    MessageDigest.getInstance("SHA-256").digest("$path\n$changed".toByteArray()).joinToString("") { "%02x".format(it) }

private class ThumbnailFetcher(private val picture: FilePicture, private val options: Options, private val loader: ImageLoader) : Fetcher {
    class Factory(@Suppress("unused") private val context: Context) : Fetcher.Factory<FilePicture> {
        override fun create(data: FilePicture, options: Options, imageLoader: ImageLoader): Fetcher = ThumbnailFetcher(data, options, imageLoader)
        override fun equals(other: Any?) = other is Factory
        override fun hashCode() = 1
    }

    override suspend fun fetch(): FetchResult {
        val disk = loader.diskCache ?: throw IOException("no disk cache")
        // Without the time in the question (a queue of songs) the file itself is looked at.
        val name = if (picture.changed != 0L) options.diskCacheKey ?: key(picture.path, picture.changed)
        else key(picture.path, withContext(Dispatchers.IO) { File(picture.path).lastModified() })
        disk.openSnapshot(name)?.let { return SourceFetchResult(ImageSource(it.data, disk.fileSystem, name, it), "image/webp", DataSource.DISK) }
        val made = turns.withPermit { make(File(picture.path)) }
        val editor = disk.openEditor(name) ?: throw IOException("the thumbnail is being written")
        try {
            withContext(Dispatchers.IO) { disk.fileSystem.write(editor.data) { made.compress(LOSSY, 82, outputStream()) } }
        } catch (e: Exception) {
            editor.abort()
            throw e
        }
        val done = editor.commitAndOpenSnapshot() ?: throw IOException("the thumbnail wasn't kept")
        return SourceFetchResult(ImageSource(done.data, disk.fileSystem, name, done), "image/webp", DataSource.DISK)
    }

    private suspend fun make(file: File): Bitmap = withContext(Dispatchers.IO) {
        val cancel = CancellationSignal()
        val size = Size(SIDE, SIDE)
        suspendCancellableCoroutine { go ->
            go.invokeOnCancellation { cancel.cancel() }
            go.resumeWith(
                runCatching {
                    when (kindOf(file.name)) {
                        FileKind.Video -> ThumbnailUtils.createVideoThumbnail(file, size, cancel)
                        FileKind.Music -> ThumbnailUtils.createAudioThumbnail(file, size, cancel)
                        FileKind.Picture -> ThumbnailUtils.createImageThumbnail(file, size, cancel)
                        else -> throw IOException("this file has no picture")
                    }
                }.recoverCatching { e -> throw if (e is IOException) e else IOException(e) },
            )
        }
    }

    private companion object {
        /** Enough for a grid of a tablet; a picture of the whole screen comes from the file itself. */
        const val SIDE = 512
        val turns = Semaphore(2)

        @Suppress("DEPRECATION")
        val LOSSY = if (android.os.Build.VERSION.SDK_INT >= 30) Bitmap.CompressFormat.WEBP_LOSSY else Bitmap.CompressFormat.WEBP
    }
}

/** How long videos are that the core has no length of (made here, from another device). */
private object Lengths {
    private val known = LruCache<String, Double>(2000)
    private val turns = Semaphore(2)

    fun now(f: LibraryFile): Double? = known["${f.path}:${f.changedAt}"]

    suspend fun of(f: LibraryFile): Double = now(f) ?: turns.withPermit {
        now(f) ?: withContext(Dispatchers.IO) {
            // 0 = asked and not known.
            val ms = runCatching {
                MediaMetadataRetriever().run {
                    try {
                        setDataSource(f.path)
                        extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION)?.toLongOrNull()
                    } finally {
                        release()
                    }
                }
            }.getOrNull() ?: 0
            (ms / 1000.0).also { known.put("${f.path}:${f.changedAt}", it) }
        }
    }
}

/** "4:05" of a video, read from the file when nobody knows it yet. */
@Composable
internal fun rememberLength(f: LibraryFile): String? {
    val asks = f.duration == null && f.kind == FileKind.Video && !f.isFolder
    val secs by produceState(f.duration ?: if (asks) Lengths.now(f) else null, f.path, f.changedAt) { if (asks && value == null) value = Lengths.of(f) }
    return secs?.takeIf { it > 0 }?.let(::formatClock)
}
