package site.prism.downloadmanager

import org.junit.Assert.assertEquals
import org.junit.Test
import java.io.BufferedReader
import java.io.File
import java.io.InputStreamReader
import java.net.ServerSocket
import java.util.concurrent.atomic.AtomicReference
import kotlin.concurrent.thread

class HttpDownloadEngineTest {

    @Test
    fun speedTrackerUsesElapsedWindowAndSmoothsSamples() {
        val tracker = DownloadSpeedTracker(initialBytes = 100L, sampleIntervalNanos = 1_000_000_000L)
        assertEquals(0L, tracker.update(100L, 1_000_000_000L))
        assertEquals(0L, tracker.update(600L, 1_500_000_000L))
        assertEquals(1_000L, tracker.update(1_100L, 2_000_000_000L))
        // A faster second interval is blended with the previous rate, not reported
        // as a single noisy instantaneous spike.
        assertEquals(1_350L, tracker.update(3_100L, 3_000_000_000L))
    }

    @Test
    fun speedTrackerDoesNotProduceNegativeRatesForRegressingByteCounts() {
        val tracker = DownloadSpeedTracker(sampleIntervalNanos = 1L, smoothing = 1.0)
        assertEquals(0L, tracker.update(100L, 1L))
        assertEquals(0L, tracker.update(50L, 2L))
    }


    @Test
    fun rejectsContentLengthThatWouldOverflowSupportedFileSize() {
        val server = ServerSocket(0)
        val serverThread = thread {
            server.use { listener ->
                listener.accept().use { socket ->
                    val reader = BufferedReader(InputStreamReader(socket.getInputStream()))
                    while (true) {
                        val line = reader.readLine() ?: break
                        if (line.isEmpty()) break
                    }
                    val response = "HTTP/1.1 206 Partial Content\\r\\n" +
                        "Content-Length: 9223372036854775807\\r\\n" +
                        "Content-Range: bytes 1-9223372036854775807/*\\r\\n" +
                        "Connection: close\\r\\n\\r\\n"
                    socket.getOutputStream().write(response.toByteArray())
                    socket.getOutputStream().flush()
                }
            }
        }

        val directory = createTempDir(prefix = "prism-file-size-overflow")
        try {
            val destination = File(directory, "payload.bin")
            val partial = File(directory, "payload.bin.part")
            partial.writeText("x")
            try {
                HttpDownloadEngine().download(
                    "http://127.0.0.1:${server.localPort}/payload.bin",
                    destination
                )
                throw AssertionError("Expected oversized file arithmetic to be rejected")
            } catch (error: java.io.IOException) {
                assertEquals("Download size exceeds the supported file size.", error.message)
            }
            assertEquals("x", partial.readText())
            assertEquals(false, destination.exists())
            serverThread.join(2_000)
            assertEquals(false, serverThread.isAlive)
        } finally {
            directory.deleteRecursively()
            server.close()
        }
    }

    @Test
    fun rejectsPartialResponseWhenNoResumeWasRequested() {
        val server = ServerSocket(0)
        val serverThread = thread {
            server.use { listener ->
                listener.accept().use { socket ->
                    val reader = BufferedReader(InputStreamReader(socket.getInputStream()))
                    while (true) {
                        val line = reader.readLine() ?: break
                        if (line.isEmpty()) break
                    }
                    val response = "HTTP/1.1 206 Partial Content\r\n" +
                        "Content-Length: 5\r\n" +
                        "Content-Range: bytes 0-4/10\r\n" +
                        "Connection: close\r\n\r\nhello"
                    socket.getOutputStream().write(response.toByteArray())
                    socket.getOutputStream().flush()
                }
            }
        }

        val directory = createTempDir(prefix = "prism-unsolicited-range")
        try {
            val destination = File(directory, "payload.txt")
            try {
                HttpDownloadEngine(maxRetries = 0).download(
                    "http://127.0.0.1:${server.localPort}/payload.txt",
                    destination
                )
                throw AssertionError("Expected unsolicited partial content to be rejected")
            } catch (error: java.io.IOException) {
                assertEquals(
                    "Server returned partial content without a resume request.",
                    error.message
                )
            }
            assertEquals(false, destination.exists())
            assertEquals(false, File(directory, "payload.txt.part").exists())
            serverThread.join(2_000)
            assertEquals(false, serverThread.isAlive)
        } finally {
            directory.deleteRecursively()
            server.close()
        }
    }

    @Test
    fun resumesPartialFileUsingRangeRequest() {
        val server = ServerSocket(0)
        val receivedRange = AtomicReference<String?>()
        val serverThread = thread {
            server.use { listener ->
                listener.accept().use { socket ->
                    val reader = BufferedReader(InputStreamReader(socket.getInputStream()))
                    var range: String? = null
                    while (true) {
                        val line = reader.readLine() ?: break
                        if (line.isEmpty()) break
                        if (line.startsWith("Range:", ignoreCase = true)) {
                            range = line.substringAfter(':').trim()
                        }
                    }
                    val body = "world"
                    val response = buildString {
                        append("HTTP/1.1 206 Partial Content\r\n")
                        append("Content-Length: ${body.toByteArray().size}\r\n")
                        append("Content-Range: bytes 6-10/11\r\n")
                        append("Connection: close\r\n\r\n")
                        append(body)
                    }
                    socket.getOutputStream().write(response.toByteArray())
                    socket.getOutputStream().flush()
                    receivedRange.set(range)
                }
            }
        }

        val directory = createTempDir(prefix = "prism-range-test")
        try {
            val destination = File(directory, "payload.txt")
            File(destination.parentFile, destination.name + ".part").writeText("hello ")
            val result = HttpDownloadEngine().download(
                "http://127.0.0.1:${server.localPort}/payload.txt",
                destination
            )
            assertEquals("hello world", destination.readText())
            assertEquals(11L, result.downloadedBytes)
            serverThread.join(2_000)
            assertEquals("bytes=6-", receivedRange.get())
            assertEquals(false, serverThread.isAlive)
        } finally {
            directory.deleteRecursively()
            server.close()
        }
    }


    @Test
    fun restartsFromZeroWhenServerIgnoresRange() {
        val server = ServerSocket(0)
        val receivedRange = AtomicReference<String?>()
        val serverThread = thread {
            server.use { listener ->
                listener.accept().use { socket ->
                    val reader = BufferedReader(InputStreamReader(socket.getInputStream()))
                    var range: String? = null
                    while (true) {
                        val line = reader.readLine() ?: break
                        if (line.isEmpty()) break
                        if (line.startsWith("Range:", ignoreCase = true)) {
                            range = line.substringAfter(':').trim()
                        }
                    }
                    val body = "fresh"
                    val response = buildString {
                        append("HTTP/1.1 200 OK\r\n")
                        append("Content-Length: ${body.toByteArray().size}\r\n")
                        append("Connection: close\r\n\r\n")
                        append(body)
                    }
                    socket.getOutputStream().write(response.toByteArray())
                    socket.getOutputStream().flush()
                    receivedRange.set(range)
                }
            }
        }

        val directory = createTempDir(prefix = "prism-range-fallback")
        try {
            val destination = File(directory, "payload.txt")
            File(destination.parentFile, destination.name + ".part").writeText("stale")
            val result = HttpDownloadEngine().download(
                "http://127.0.0.1:${server.localPort}/payload.txt",
                destination
            )
            assertEquals("fresh", destination.readText())
            assertEquals(5L, result.downloadedBytes)
            serverThread.join(2_000)
            assertEquals("bytes=5-", receivedRange.get())
            assertEquals(false, serverThread.isAlive)
        } finally {
            directory.deleteRecursively()
            server.close()
        }
    }


    @Test
    fun rejectsPartialResponseWithWrongRangeStartAndPreservesExistingPartialFile() {
        val server = ServerSocket(0)
        val serverThread = thread {
            server.use { listener ->
                listener.accept().use { socket ->
                    val reader = BufferedReader(InputStreamReader(socket.getInputStream()))
                    while (true) {
                        val line = reader.readLine() ?: break
                        if (line.isEmpty()) break
                    }
                    val body = "wrong"
                    val response = buildString {
                        append("HTTP/1.1 206 Partial Content\r\n")
                        append("Content-Length: ${body.toByteArray().size}\r\n")
                        append("Content-Range: bytes 0-4/11\r\n")
                        append("Connection: close\r\n\r\n")
                        append(body)
                    }
                    socket.getOutputStream().write(response.toByteArray())
                    socket.getOutputStream().flush()
                }
            }
        }

        val directory = createTempDir(prefix = "prism-invalid-range")
        try {
            val destination = File(directory, "payload.txt")
            val partial = File(directory, "payload.txt.part")
            partial.writeText("hello ")
            try {
                HttpDownloadEngine().download(
                    "http://127.0.0.1:${server.localPort}/payload.txt",
                    destination
                )
                throw AssertionError("Expected an invalid Content-Range to be rejected")
            } catch (error: java.io.IOException) {
                assertEquals("Server returned an invalid byte range; expected 6.", error.message)
            }
            assertEquals("hello ", partial.readText())
            assertEquals(false, destination.exists())
            serverThread.join(2_000)
            assertEquals(false, serverThread.isAlive)
        } finally {
            directory.deleteRecursively()
            server.close()
        }
    }

    @Test
    fun rejectsPartialResponseWhenContentLengthDisagreesWithContentRange() {
        val server = ServerSocket(0)
        val serverThread = thread {
            server.use { listener ->
                listener.accept().use { socket ->
                    val reader = BufferedReader(InputStreamReader(socket.getInputStream()))
                    while (true) {
                        val line = reader.readLine() ?: break
                        if (line.isEmpty()) break
                    }
                    val body = "worl"
                    val response = buildString {
                        append("HTTP/1.1 206 Partial Content\r\n")
                        append("Content-Length: 4\r\n")
                        append("Content-Range: bytes 6-10/11\r\n")
                        append("Connection: close\r\n\r\n")
                        append(body)
                    }
                    socket.getOutputStream().write(response.toByteArray())
                    socket.getOutputStream().flush()
                }
            }
        }

        val directory = createTempDir(prefix = "prism-range-length")
        try {
            val destination = File(directory, "payload.txt")
            val partial = File(directory, "payload.txt.part")
            partial.writeText("hello ")
            try {
                HttpDownloadEngine(maxRetries = 0).download(
                    "http://127.0.0.1:${server.localPort}/payload.txt",
                    destination
                )
                throw AssertionError("Expected inconsistent range metadata to be rejected")
            } catch (error: java.io.IOException) {
                assertEquals("Content-Length does not match Content-Range.", error.message)
            }
            assertEquals("hello ", partial.readText())
            assertEquals(false, destination.exists())
            serverThread.join(2_000)
            assertEquals(false, serverThread.isAlive)
        } finally {
            directory.deleteRecursively()
            server.close()
        }
    }

    @Test
    fun rejectsTruncatedPartialResponseAndKeepsResumableBytes() {
        val server = ServerSocket(0)
        val serverThread = thread {
            server.use { listener ->
                listener.accept().use { socket ->
                    val reader = BufferedReader(InputStreamReader(socket.getInputStream()))
                    while (true) {
                        val line = reader.readLine() ?: break
                        if (line.isEmpty()) break
                    }
                    val body = "world"
                    val response = buildString {
                        append("HTTP/1.1 206 Partial Content\r\n")
                        append("Content-Length: ${body.toByteArray().size}\r\n")
                        append("Content-Range: bytes 6-10/12\r\n")
                        append("Connection: close\r\n\r\n")
                        append(body)
                    }
                    socket.getOutputStream().write(response.toByteArray())
                    socket.getOutputStream().flush()
                }
            }
        }

        val directory = createTempDir(prefix = "prism-truncated-range")
        try {
            val destination = File(directory, "payload.txt")
            val partial = File(directory, "payload.txt.part")
            partial.writeText("hello ")
            try {
                HttpDownloadEngine(maxRetries = 0).download(
                    "http://127.0.0.1:${server.localPort}/payload.txt",
                    destination
                )
                throw AssertionError("Expected truncated response to be rejected")
            } catch (error: java.io.IOException) {
                assertEquals("Download ended early: received 11 of 12 bytes.", error.message)
            }
            assertEquals("hello world", partial.readText())
            assertEquals(false, destination.exists())
            serverThread.join(2_000)
            assertEquals(false, serverThread.isAlive)
        } finally {
            directory.deleteRecursively()
            server.close()
        }
    }

    @Test
    fun retriesTransientServerErrorAndCompletesDownload() {
        val server = ServerSocket(0)
        val requests = java.util.concurrent.atomic.AtomicInteger()
        val serverThread = thread {
            server.use { listener ->
                repeat(2) { attempt ->
                    listener.accept().use { socket ->
                        val reader = BufferedReader(InputStreamReader(socket.getInputStream()))
                        while (true) {
                            val line = reader.readLine() ?: break
                            if (line.isEmpty()) break
                        }
                        requests.incrementAndGet()
                        val response = if (attempt == 0) {
                            "HTTP/1.1 503 Service Unavailable\r\nRetry-After: Wed, 21 Oct 2015 07:28:00 GMT\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        } else {
                            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nfresh"
                        }
                        socket.getOutputStream().write(response.toByteArray())
                        socket.getOutputStream().flush()
                    }
                }
            }
        }

        val directory = createTempDir(prefix = "prism-retry-test")
        try {
            val destination = File(directory, "payload.txt")
            val result = HttpDownloadEngine(maxRetries = 1, retryDelayMs = 1L).download(
                "http://127.0.0.1:${server.localPort}/payload.txt",
                destination
            )
            serverThread.join(2_000)
            assertEquals("fresh", destination.readText())
            assertEquals(5L, result.downloadedBytes)
            assertEquals(2, requests.get())
            assertEquals(false, serverThread.isAlive)
        } finally {
            directory.deleteRecursively()
            server.close()
        }
    }

    @Test
    fun cancellationInterruptsRetryBackoffPromptly() {
        val control = DownloadControl()
        val started = java.util.concurrent.CountDownLatch(1)
        val failure = AtomicReference<Throwable?>()
        val worker = thread {
            started.countDown()
            try {
                control.awaitRetryDelay(10_000L)
            } catch (error: Throwable) {
                failure.set(error)
            }
        }
        try {
            assertEquals(true, started.await(1, java.util.concurrent.TimeUnit.SECONDS))
            Thread.sleep(50L)
            control.cancel()
            worker.join(1_000L)
            assertEquals(false, worker.isAlive)
            assertEquals(true, failure.get() is java.io.InterruptedIOException)
        } finally {
            control.cancel()
            worker.join(1_000L)
        }
    }

    @Test
    fun pauseAndResumeAreRespectedDuringRetryBackoff() {
        val control = DownloadControl()
        control.pause()
        val started = java.util.concurrent.CountDownLatch(1)
        val completed = java.util.concurrent.CountDownLatch(1)
        val failure = AtomicReference<Throwable?>()
        val worker = thread {
            started.countDown()
            try {
                control.awaitRetryDelay(100L)
            } catch (error: Throwable) {
                failure.set(error)
            } finally {
                completed.countDown()
            }
        }
        try {
            assertEquals(true, started.await(1, java.util.concurrent.TimeUnit.SECONDS))
            Thread.sleep(150L)
            assertEquals(1L, completed.count)
            control.resume()
            assertEquals(true, completed.await(1, java.util.concurrent.TimeUnit.SECONDS))
            assertEquals(null, failure.get())
            worker.join(1_000L)
            assertEquals(false, worker.isAlive)
        } finally {
            control.cancel()
            worker.join(1_000L)
        }
    }

    @Test
    fun doesNotRetryNonTransientClientErrors() {
        val server = ServerSocket(0)
        val requests = java.util.concurrent.atomic.AtomicInteger()
        val serverThread = thread {
            server.use { listener ->
                listener.accept().use { socket ->
                    val reader = BufferedReader(InputStreamReader(socket.getInputStream()))
                    while (true) {
                        val line = reader.readLine() ?: break
                        if (line.isEmpty()) break
                    }
                    requests.incrementAndGet()
                    val response = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    socket.getOutputStream().write(response.toByteArray())
                    socket.getOutputStream().flush()
                }
            }
        }

        val directory = createTempDir(prefix = "prism-no-retry-test")
        try {
            val destination = File(directory, "missing.txt")
            try {
                HttpDownloadEngine(maxRetries = 3, retryDelayMs = 1L).download(
                    "http://127.0.0.1:${server.localPort}/missing.txt",
                    destination
                )
                throw AssertionError("Expected HTTP 404 to fail")
            } catch (error: java.io.IOException) {
                assertEquals("Server returned HTTP 404.", error.message)
            }
            serverThread.join(2_000)
            assertEquals(1, requests.get())
            assertEquals(false, destination.exists())
        } finally {
            directory.deleteRecursively()
            server.close()
        }
    }

}
