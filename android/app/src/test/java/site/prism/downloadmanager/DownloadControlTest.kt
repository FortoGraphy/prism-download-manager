package site.prism.downloadmanager

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.InterruptedIOException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

class DownloadControlTest {
    @Test
    fun newControlAllowsDownload() {
        DownloadControl().awaitIfRunning()
    }

    @Test
    fun pausedDownloadWaitsUntilResumed() {
        val control = DownloadControl()
        val resumed = CountDownLatch(1)
        control.pause()

        val worker = thread {
            control.awaitIfRunning()
            resumed.countDown()
        }

        try {
            assertFalse("A paused transfer must not pass the control gate", resumed.await(150, TimeUnit.MILLISECONDS))
            control.resume()
            assertTrue("Resuming should release the waiting transfer", resumed.await(2, TimeUnit.SECONDS))
        } finally {
            control.cancel()
            worker.join(2_000)
        }
        assertFalse("Control worker should exit", worker.isAlive)
    }

    @Test
    fun cancellingPausedDownloadWakesWorkerWithException() {
        val control = DownloadControl()
        val cancelled = CountDownLatch(1)
        control.pause()

        val worker = thread {
            try {
                control.awaitIfRunning()
            } catch (_: InterruptedIOException) {
                cancelled.countDown()
            }
        }

        try {
            control.cancel()
            assertTrue("Cancel should wake a paused transfer", cancelled.await(2, TimeUnit.SECONDS))
        } finally {
            worker.join(2_000)
        }
        assertFalse("Cancelled worker should exit", worker.isAlive)
    }

    @Test
    fun cancellingRunningDownloadIsRejectedAtNextControlCheck() {
        val control = DownloadControl()
        control.cancel()
        try {
            control.awaitIfRunning()
            throw AssertionError("Expected cancellation to interrupt the transfer")
        } catch (_: InterruptedIOException) {
            // Expected.
        }
    }
}
