package site.prism.downloadmanager

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class NotificationPermissionPolicyTest {
    @Test
    fun firstDownloadPromptsOnlyOnAndroid13AndWhenNotPreviouslyHandled() {
        assertTrue(
            NotificationPermissionPolicy.shouldPromptAfterDownload(
                apiLevel = 33,
                permissionGranted = false,
                alreadyRequested = false,
                promptDismissed = false
            )
        )
        assertFalse(
            NotificationPermissionPolicy.shouldPromptAfterDownload(
                apiLevel = 32,
                permissionGranted = false,
                alreadyRequested = false,
                promptDismissed = false
            )
        )
        assertFalse(
            NotificationPermissionPolicy.shouldPromptAfterDownload(
                apiLevel = 35,
                permissionGranted = true,
                alreadyRequested = false,
                promptDismissed = false
            )
        )
        assertFalse(
            NotificationPermissionPolicy.shouldPromptAfterDownload(
                apiLevel = 35,
                permissionGranted = false,
                alreadyRequested = true,
                promptDismissed = false
            )
        )
        assertFalse(
            NotificationPermissionPolicy.shouldPromptAfterDownload(
                apiLevel = 35,
                permissionGranted = false,
                alreadyRequested = false,
                promptDismissed = true
            )
        )
    }

    @Test
    fun permissionDeniedShowsEnableActionAndExplainsDownloadsContinue() {
        val status = NotificationPermissionPolicy.status(
            apiLevel = 35,
            permissionGranted = false,
            appNotificationsEnabled = true,
            progressChannelEnabled = true,
            resultsChannelEnabled = true
        )
        assertEquals("Enable", status.actionLabel)
        assertTrue(status.message.contains("Downloads continue"))
    }

    @Test
    fun eachDisabledNotificationChannelIsReportedIndependently() {
        val progressOff = NotificationPermissionPolicy.status(
            35, true, true, false, true
        )
        assertTrue(progressOff.message.contains("Download progress notifications are disabled"))

        val resultsOff = NotificationPermissionPolicy.status(
            35, true, true, true, false
        )
        assertTrue(resultsOff.message.contains("Completion and failure alerts are disabled"))

        val bothOff = NotificationPermissionPolicy.status(
            35, true, true, false, false
        )
        assertTrue(bothOff.message.contains("Both progress and results"))
    }

    @Test
    fun appWideNotificationBlockIsDistinguishedFromChannelBlock() {
        val status = NotificationPermissionPolicy.status(
            35, true, false, true, true
        )
        assertEquals("Settings", status.actionLabel)
        assertTrue(status.message.contains("blocked in Android settings"))
    }

    @Test
    fun preAndroid13DoesNotRequireRuntimePermission() {
        val status = NotificationPermissionPolicy.status(
            32, false, true, true, true
        )
        assertEquals("Settings", status.actionLabel)
        assertEquals("Progress controls and completion alerts are enabled.", status.message)
    }
}
