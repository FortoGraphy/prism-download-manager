package site.prism.downloadmanager

internal data class NotificationDeliveryStatus(
    val message: String,
    val actionLabel: String
)

internal object NotificationPermissionPolicy {
    fun shouldPromptAfterDownload(
        apiLevel: Int,
        permissionGranted: Boolean,
        alreadyRequested: Boolean,
        promptDismissed: Boolean
    ): Boolean = apiLevel >= 33 && !permissionGranted && !alreadyRequested && !promptDismissed

    fun status(
        apiLevel: Int,
        permissionGranted: Boolean,
        appNotificationsEnabled: Boolean,
        progressChannelEnabled: Boolean,
        resultsChannelEnabled: Boolean
    ): NotificationDeliveryStatus {
        val permissionAvailable = apiLevel < 33 || permissionGranted
        val action = if (permissionAvailable) "Settings" else "Enable"
        val message = when {
            !permissionAvailable ->
                "Notification permission is off. Downloads continue, but Android may hide their notifications."
            !appNotificationsEnabled ->
                "Prism notifications are blocked in Android settings. Downloads continue without drawer alerts."
            !progressChannelEnabled && !resultsChannelEnabled ->
                "Both progress and results notifications are disabled in Android settings."
            !progressChannelEnabled ->
                "Download progress notifications are disabled. Completion alerts may still appear."
            !resultsChannelEnabled ->
                "Completion and failure alerts are disabled. Progress notifications remain available."
            else ->
                "Progress controls and completion alerts are enabled."
        }
        return NotificationDeliveryStatus(message, action)
    }
}
