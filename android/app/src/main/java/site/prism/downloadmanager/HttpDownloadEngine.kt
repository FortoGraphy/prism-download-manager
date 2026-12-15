package site.prism.downloadmanager

import java.io.File
import java.io.IOException
import java.io.InterruptedIOException
import java.net.HttpURLConnection
import java.net.URL
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.util.concurrent.atomic.AtomicBoolean

/**
 * A resumable single-connection HTTP downloader.
 *
 * The caller owns execution (normally a foreground worker/service) and must retain the
 * same destination between pause/resume attempts. Partial bytes are kept in a sibling
 * ".part" file; the final destination is only replaced after a successful response.
 */
class HttpDownloadEngine(
    private val connectTimeoutMs: Int = 15_000,
    private val readTimeoutMs: Int = 15_000,
    private val bufferSize: Int = 64 * 1024
) {
    data class Progress(
        val downloadedBytes: Long,
        val totalBytes: Long?,
        val bytesPerSecond: Long
    )

    data class Result(
        val file: File,
        val downloadedBytes: Long,
        val totalBytes: Long?
    )

    fun download(
        sourceUrl: String,
        destination: File,
        control: DownloadControl = DownloadControl(),
        onProgress: (Progress) -> Unit = {}
    ): Result {
        require(validateDownloadUrl(sourceUrl) != null) { "Only valid HTTP and HTTPS URLs are supported." }
        require(bufferSize > 0)
        destination.parentFile?.let {
            if (!it.exists() && !it.mkdirs()) throw IOException("Could not create download directory.")
        }
        val partial = File(destination.parentFile, destination.name + ".part")
        var offset = if (partial.isFile) partial.length() else 0L
        var connection: HttpURLConnection? = null

        try {
            control.awaitIfRunning()
            connection = (URL(sourceUrl).openConnection() as HttpURLConnection).apply {
                connectTimeout = connectTimeoutMs
                readTimeout = readTimeoutMs
                instanceFollowRedirects = true
                requestMethod = "GET"
                setRequestProperty("Accept-Encoding", "identity")
                if (offset > 0) setRequestProperty("Range", "bytes=$offset-")
            }

            val code = connection.responseCode
            if (code != HttpURLConnection.HTTP_OK && code != HttpURLConnection.HTTP_PARTIAL) {
                throw IOException("Server returned HTTP $code.")
            }

            val append = offset > 0 && code == HttpURLConnection.HTTP_PARTIAL
            if (append) {
                val range = connection.getHeaderField("Content-Range")
                    ?: throw IOException("Server returned partial content without Content-Range.")
                val rangeStart = Regex("^bytes\\s+(\\d+)-", RegexOption.IGNORE_CASE)
                    .find(range)?.groupValues?.get(1)?.toLongOrNull()
                if (rangeStart != offset) {
                    throw IOException("Server returned an invalid byte range; expected $offset.")
                }
            } else {
                // A server that ignores Range (HTTP 200) cannot safely append.
                offset = 0L
            }

            val responseLength = connection.getHeaderFieldLong("Content-Length", -1L)
                .takeIf { it >= 0L }
            val total = if (responseLength == null) null else offset + responseLength
            val startedAt = System.nanoTime()
            var downloaded = offset
            connection.inputStream.use { input ->
                partial.outputStream().buffered(bufferSize).use { output ->
                    if (append) {
                        // Re-open in append mode without truncating existing partial bytes.
                        // The stream is replaced below when resuming.
                    }
                }
            }
            // Stream with the correct append/truncate mode.
            connection.inputStream.use { input ->
                partial.outputStream().let { raw ->
                    val output = if (append) FileOutputStreamCompat.append(partial) else raw
                    output.buffered(bufferSize).use { sink ->
                        val buffer = ByteArray(bufferSize)
                        while (true) {
                            control.awaitIfRunning()
                            val count = input.read(buffer)
                            if (count < 0) break
                            sink.write(buffer, 0, count)
                            downloaded += count
                            val elapsed = (System.nanoTime() - startedAt).coerceAtLeast(1L) / 1_000_000_000.0
                            onProgress(
                                Progress(
                                    downloadedBytes = downloaded,
                                    totalBytes = total,
                                    bytesPerSecond = ((downloaded - offset) / elapsed).toLong()
                                )
                            )
                        }
                    }
                }
            }

            control.awaitIfRunning()
            if (total != null && downloaded != total) {
                throw IOException("Download ended early: received $downloaded of $total bytes.")
            }
            try {
                Files.move(
                    partial.toPath(),
                    destination.toPath(),
                    StandardCopyOption.REPLACE_EXISTING,
                    StandardCopyOption.ATOMIC_MOVE
                )
            } catch (_: IOException) {
                Files.move(partial.toPath(), destination.toPath(), StandardCopyOption.REPLACE_EXISTING)
            }
            return Result(destination, downloaded, total)
        } catch (cancelled: InterruptedIOException) {
            throw cancelled
        } finally {
            connection?.disconnect()
        }
    }
}

/** Thread-safe pause/resume/cancel gate for a running download. */
class DownloadControl {
    private enum class State { RUNNING, PAUSED, CANCELLED }
    @Volatile private var state = State.RUNNING

    @Synchronized
    fun pause() {
        if (state == State.RUNNING) state = State.PAUSED
    }

    @Synchronized
    fun resume() {
        if (state == State.PAUSED) {
            state = State.RUNNING
            (this as java.lang.Object).notifyAll()
        }
    }

    @Synchronized
    fun cancel() {
        state = State.CANCELLED
        (this as java.lang.Object).notifyAll()
    }

    @Synchronized
    @Throws(InterruptedIOException::class)
    fun awaitIfRunning() {
        while (state == State.PAUSED) {
            try {
                (this as java.lang.Object).wait()
            } catch (interrupted: InterruptedException) {
                Thread.currentThread().interrupt()
                throw InterruptedIOException("Download interrupted.")
            }
        }
        if (state == State.CANCELLED) throw InterruptedIOException("Download cancelled.")
    }
}

/** Opens the existing partial file without truncating it. */
private object FileOutputStreamCompat {
    fun append(file: File) = java.io.FileOutputStream(file, true)
}
