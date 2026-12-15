package site.prism.downloadmanager

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.InterruptedIOException

class DownloadControlTest {
    @Test
    fun newControlAllowsDownload() {
        DownloadControl().awaitIfRunning()
    }

    @Test
    fun cancelledControlStopsDownload() {
        val control = DownloadControl()
        control.cancel()
        try {
            control.awaitIfRunning()
            throw AssertionError("Expected cancellation")
        } catch (_: InterruptedIOException) {
            assertTrue(true)
        }
    }

    @Test
    fun pauseAndResumeReturnsToRunningState() {
        val control = DownloadControl()
        control.pause()
        val thread = Thread {
            Thread.sleep(30)
            control.resume()
        }
        thread.start()
        control.awaitIfRunning()
        thread.join()
        assertEquals(false, thread.isAlive)
    }
}
