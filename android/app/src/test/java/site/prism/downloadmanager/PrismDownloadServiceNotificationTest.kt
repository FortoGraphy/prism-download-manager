package site.prism.downloadmanager

import android.app.Notification
import androidx.core.app.NotificationCompat
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class PrismDownloadServiceNotificationTest {
    @Test
    fun downloadingNotificationOffersPauseAndCancelOnly() {
        val notification = buildNotification(PrismDownloadService.STATE_DOWNLOADING)
        assertEquals(listOf("Pause", "Cancel"), notificationActions(notification))
        assertNotNull(notification.contentIntent)
    }

    @Test
    fun pausedNotificationOffersResumeAndCancelOnly() {
        val notification = buildNotification(PrismDownloadService.STATE_PAUSED)
        assertEquals(listOf("Resume", "Cancel"), notificationActions(notification))
        assertNotNull(notification.contentIntent)
    }

    @Test
    fun queuedNotificationOffersResumeAndCancelOnly() {
        val notification = buildNotification(PrismDownloadService.STATE_QUEUED)
        assertEquals(listOf("Resume", "Cancel"), notificationActions(notification))
    }

    @Test
    fun terminalNotificationsDoNotOfferStaleControls() {
        listOf(
            PrismDownloadService.STATE_COMPLETED,
            PrismDownloadService.STATE_FAILED,
            PrismDownloadService.STATE_CANCELLED
        ).forEach { state ->
            val notification = buildNotification(state)
            assertEquals("$state must not expose actions", emptyList<String>(), notificationActions(notification))
            assertEquals("$state should be dismissible", true, (notification.flags and Notification.FLAG_AUTO_CANCEL) != 0)
        }
    }

    @Test
    fun terminalNotificationsKeepATapToOpenAppIntent() {
        listOf(
            PrismDownloadService.STATE_COMPLETED,
            PrismDownloadService.STATE_FAILED,
            PrismDownloadService.STATE_CANCELLED
        ).forEach { state ->
            assertNotNull(buildNotification(state).contentIntent)
        }
    }

    @Test
    fun workerCancellationPreservesPersistedPausedState() {
        assertEquals(
            PrismDownloadService.STATE_PAUSED,
            resolveTransferNotificationState(PrismDownloadService.STATE_PAUSED, cancellationObserved = true)
        )
        assertEquals(
            PrismDownloadService.STATE_CANCELLED,
            resolveTransferNotificationState(PrismDownloadService.STATE_CANCELLED, cancellationObserved = true)
        )
        assertEquals(
            PrismDownloadService.STATE_FAILED,
            resolveTransferNotificationState(null, cancellationObserved = false)
        )
    }

    @Test
    fun progressPercentageDoesNotOverflowForLargeFiles() {
        val notification = buildNotification(
            PrismDownloadService.STATE_DOWNLOADING,
            downloaded = Long.MAX_VALUE / 2L,
            total = Long.MAX_VALUE
        )
        assertEquals(50, notification.extras.getInt(Notification.EXTRA_PROGRESS))
    }

    private fun buildNotification(
        state: String,
        downloaded: Long = 100L,
        total: Long = 200L
    ): Notification {
        val controller = Robolectric.buildService(PrismDownloadService::class.java).create()
        try {
            val method = PrismDownloadService::class.java.getDeclaredMethod(
                "buildNotification",
                String::class.java,
                Long::class.javaPrimitiveType,
                Long::class.javaPrimitiveType,
                Boolean::class.javaPrimitiveType,
                Long::class.javaPrimitiveType,
                String::class.java
            )
            method.isAccessible = true
            return method.invoke(
                controller.get(),
                "sample.bin",
                downloaded,
                total,
                true,
                123L,
                state
            ) as Notification
        } finally {
            controller.destroy()
        }
    }

    private fun notificationActions(notification: Notification): List<String> =
        (0 until NotificationCompat.getActionCount(notification)).mapNotNull { index ->
            NotificationCompat.getAction(notification, index)?.title?.toString()
        }
}
