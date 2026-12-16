package site.prism.downloadmanager

import java.io.File
import java.io.IOException
import java.io.InterruptedIOException
import java.net.HttpURLConnection
import java.net.URL
import java.time.Duration
import java.time.Instant
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter
import java.time.format.DateTimeParseException
import java.nio.file.Files
import java.nio.file.StandardCopyOption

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
    private val bufferSize: Int = 64 * 1024,
    private val maxRetries: Int = 2,
    private val retryDelayMs: Long = 1_000L
) {
    private companion object {
        const val PROGRESS_CALLBACK_INTERVAL_NANOS = 500_000_000L
    }

    data class Progress(
        val downloadedBytes: Long,
        val totalBytes: Long?,
        val bytesPerSecond: Long,
        val estimatedRemainingSeconds: Long?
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
        require(maxRetries >= 0) { "maxRetries cannot be negative." }
        require(retryDelayMs >= 0L) { "retryDelayMs cannot be negative." }
        var retries = 0
        while (true) {
            control.awaitIfRunning()
            try {
                return downloadOnce(sourceUrl, destination, control, onProgress)
            } catch (error: InterruptedIOException) {
                throw error
            } catch (error: IOException) {
                val retryable = when (error) {
                    is HttpResponseException -> error.retryable
                    is InvalidContentRangeException, is NonRetryableDownloadException -> false
                    else -> true
                }
                if (!retryable || retries >= maxRetries) throw error
                retries++
                val retryAfter = (error as? HttpResponseException)?.retryAfterMs
                val backoff = retryAfter ?: (retryDelayMs * (1L shl (retries - 1).coerceAtMost(10)))
                control.awaitRetryDelay(backoff.coerceIn(0L, 30_000L))
            }
        }
    }

    private fun downloadOnce(
        sourceUrl: String,
        destination: File,
        control: DownloadControl,
        onProgress: (Progress) -> Unit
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
                val retryable = code == 408 || code == 425 || code == 429 ||
                    code == 500 || code == 502 || code == 503 || code == 504
                val retryAfterMs = parseRetryAfter(connection.getHeaderField("Retry-After"))
                throw HttpResponseException(
                    "Server returned HTTP $code.",
                    retryable = retryable,
                    retryAfterMs = retryAfterMs
                )
            }

            if (code == HttpURLConnection.HTTP_PARTIAL && offset == 0L) {
                throw InvalidContentRangeException("Server returned partial content without a resume request.")
            }
            val append = offset > 0 && code == HttpURLConnection.HTTP_PARTIAL
            var rangeTotal: Long? = null
            if (append) {
                val range = connection.getHeaderField("Content-Range")
                    ?: throw InvalidContentRangeException("Server returned partial content without Content-Range.")
                val match = Regex("^bytes\\s+(\\d+)-(\\d+)/(\\d+|\\*)$", RegexOption.IGNORE_CASE)
                    .matchEntire(range.trim())
                    ?: throw InvalidContentRangeException("Server returned a malformed Content-Range.")
                val rangeStart = match.groupValues[1].toLongOrNull()
                val rangeEnd = match.groupValues[2].toLongOrNull()
                rangeTotal = match.groupValues[3].toLongOrNull()
                if (rangeStart != offset || rangeEnd == null || rangeEnd < offset ||
                    (rangeTotal != null && rangeEnd >= rangeTotal)
                ) {
                    throw InvalidContentRangeException("Server returned an invalid byte range; expected $offset.")
                }
                val responseLength = connection.getHeaderFieldLong("Content-Length", -1L)
                if (responseLength >= 0L && responseLength != rangeEnd - offset + 1L) {
                    throw InvalidContentRangeException("Content-Length does not match Content-Range.")
                }
            } else {
                // A server that ignores Range (HTTP 200) cannot safely append.
                offset = 0L
            }

            val responseLength = connection.getHeaderFieldLong("Content-Length", -1L)
                .takeIf { it >= 0L }
            if (responseLength != null && offset > Long.MAX_VALUE - responseLength) {
                throw NonRetryableDownloadException("Download size exceeds the supported file size.")
            }
            val total = rangeTotal ?: responseLength?.let { offset + it }
            val requiredRemainingBytes = total?.minus(offset)?.coerceAtLeast(0L) ?: responseLength
            val usableSpace = destination.parentFile?.usableSpace
                ?: destination.absoluteFile.parentFile?.usableSpace
            if (usableSpace != null && requiredRemainingBytes != null &&
                !hasSufficientDownloadSpace(usableSpace, requiredRemainingBytes)
            ) {
                throw NonRetryableDownloadException("Not enough free storage space to complete this download.")
            }
            var downloaded = offset
            val speedTracker = DownloadSpeedTracker(initialBytes = offset)
            var lastProgressCallbackNanos = 0L
            var lastReportedBytes = offset
            connection.inputStream.use { input ->
                java.io.FileOutputStream(partial, append).use { sink ->
                    val buffer = ByteArray(bufferSize)
                    while (true) {
                        control.awaitIfRunning()
                        val count = input.read(buffer)
                        if (count < 0) break
                        sink.write(buffer, 0, count)
                        downloaded += count
                        val nowNanos = System.nanoTime()
                        val bytesPerSecond = speedTracker.update(downloaded, nowNanos)
                        val remainingSeconds = total?.let { totalBytes ->
                            if (bytesPerSecond > 0L) {
                                ((totalBytes - downloaded).coerceAtLeast(0L) / bytesPerSecond.toDouble())
                                    .toLong()
                            } else {
                                null
                            }
                        }
                        // Avoid a database write and notification for every 64 KiB
                        // buffer. The partial file itself remains the resume source.
                        if (lastProgressCallbackNanos == 0L ||
                            nowNanos - lastProgressCallbackNanos >= PROGRESS_CALLBACK_INTERVAL_NANOS ||
                            (total != null && downloaded >= total)
                        ) {
                            onProgress(
                                Progress(
                                    downloadedBytes = downloaded,
                                    totalBytes = total,
                                    bytesPerSecond = bytesPerSecond,
                                    estimatedRemainingSeconds = remainingSeconds
                                )
                            )
                            lastProgressCallbackNanos = nowNanos
                            lastReportedBytes = downloaded
                        }
                    }
                }
            }

            control.awaitIfRunning()
            if (lastReportedBytes != downloaded) {
                val bytesPerSecond = speedTracker.update(downloaded, System.nanoTime())
                val remainingSeconds = total?.let { totalBytes ->
                    if (bytesPerSecond > 0L) {
                        ((totalBytes - downloaded).coerceAtLeast(0L) / bytesPerSecond.toDouble()).toLong()
                    } else null
                }
                onProgress(
                    Progress(
                        downloadedBytes = downloaded,
                        totalBytes = total,
                        bytesPerSecond = bytesPerSecond,
                        estimatedRemainingSeconds = remainingSeconds
                    )
                )
            }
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

    private fun parseRetryAfter(value: String?): Long? {
        if (value.isNullOrBlank()) return null
        value.trim().toLongOrNull()?.let { seconds ->
            if (seconds >= 0L) return seconds.coerceAtMost(30L) * 1_000L
        }
        return try {
            val retryAt = ZonedDateTime.parse(value, DateTimeFormatter.RFC_1123_DATE_TIME).toInstant()
            Duration.between(Instant.now(), retryAt).toMillis().coerceIn(0L, 30_000L)
        } catch (_: DateTimeParseException) {
            null
        }
    }

    private class HttpResponseException(
        message: String,
        val retryable: Boolean,
        val retryAfterMs: Long? = null
    ) : IOException(message)

    private class InvalidContentRangeException(message: String) : IOException(message)
    private class NonRetryableDownloadException(message: String) : IOException(message)
}

/** Thread-safe pause/resume/cancel gate for a running download. */
class DownloadControl {
    private enum class State { RUNNING, PAUSED, CANCELLED }
    @Volatile private var state = State.RUNNING

    @Synchronized
    fun pause() {
        if (state == State.RUNNING) {
            state = State.PAUSED
            (this as java.lang.Object).notifyAll()
        }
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

    /** Wait through retry backoff while still honoring pause and cancel immediately. */
    @Synchronized
    @Throws(InterruptedIOException::class)
    fun awaitRetryDelay(delayMs: Long) {
        val deadline = System.nanoTime() + delayMs.coerceAtLeast(0L) * 1_000_000L
        while (true) {
            while (state == State.PAUSED) {
                try {
                    (this as java.lang.Object).wait()
                } catch (interrupted: InterruptedException) {
                    Thread.currentThread().interrupt()
                    throw InterruptedIOException("Download retry interrupted.")
                }
            }
            if (state == State.CANCELLED) throw InterruptedIOException("Download cancelled.")
            val remainingNanos = deadline - System.nanoTime()
            if (remainingNanos <= 0L) return
            try {
                val waitMs = (remainingNanos / 1_000_000L).coerceAtLeast(1L).coerceAtMost(250L)
                (this as java.lang.Object).wait(waitMs)
            } catch (interrupted: InterruptedException) {
                Thread.currentThread().interrupt()
                throw InterruptedIOException("Download retry interrupted.")
            }
        }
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



/**
 * Samples transfer throughput over a rolling time window instead of averaging from
 * the beginning of the request. The first sample establishes a baseline; later
 * samples update a smoothed rate, avoiding noisy per-buffer speed/ETA estimates.
 */
internal class DownloadSpeedTracker(
    private val initialBytes: Long = 0L,
    private val sampleIntervalNanos: Long = 500_000_000L,
    private val smoothing: Double = 0.35
) {
    private var lastSampleBytes = initialBytes
    private var lastSampleNanos: Long? = null
    private var smoothedBytesPerSecond = 0.0

    init {
        require(sampleIntervalNanos > 0L)
        require(smoothing in 0.0..1.0)
    }

    fun update(downloadedBytes: Long, nowNanos: Long): Long {
        val previousTime = lastSampleNanos
        if (previousTime == null) {
            lastSampleNanos = nowNanos
            lastSampleBytes = downloadedBytes
            return 0L
        }
        val elapsedNanos = nowNanos - previousTime
        if (elapsedNanos < sampleIntervalNanos || elapsedNanos <= 0L) {
            return smoothedBytesPerSecond.toLong()
        }
        val byteDelta = (downloadedBytes - lastSampleBytes).coerceAtLeast(0L)
        val measuredRate = byteDelta.toDouble() * 1_000_000_000.0 / elapsedNanos.toDouble()
        smoothedBytesPerSecond = if (smoothedBytesPerSecond == 0.0) {
            measuredRate
        } else {
            smoothing * measuredRate + (1.0 - smoothing) * smoothedBytesPerSecond
        }
        lastSampleBytes = downloadedBytes
        lastSampleNanos = nowNanos
        return smoothedBytesPerSecond.toLong().coerceAtLeast(0L)
    }
}
