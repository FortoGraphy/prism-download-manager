package site.prism.downloadmanager

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

/**
 * Android 15 does not allow starting a dataSync foreground service directly from
 * BOOT_COMPLETED. Instead, notify the user when persisted work needs attention;
 * opening Prism starts the normal foreground recovery flow from a visible Activity.
 */
class DownloadRecoveryReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent?) {
        if (intent?.action !in setOf(Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED)) return

        val pendingResult = goAsync()
        CoroutineScope(SupervisorJob() + Dispatchers.IO).launch {
            try {
                val hasInterruptedWork = PrismDatabase.getInstance(context.applicationContext)
                    .engineTransferDao()
                    .getAll()
                    .any {
                        it.state == PrismDownloadService.STATE_DOWNLOADING ||
                            it.state == PrismDownloadService.STATE_QUEUED
                    }
                if (!hasInterruptedWork) return@launch

                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
                    ContextCompat.checkSelfPermission(
                        context,
                        Manifest.permission.POST_NOTIFICATIONS
                    ) != PackageManager.PERMISSION_GRANTED
                ) return@launch

                val manager = context.getSystemService(NotificationManager::class.java)
                manager.createNotificationChannel(
                    NotificationChannel(
                        CHANNEL_ID,
                        "Download recovery",
                        NotificationManager.IMPORTANCE_DEFAULT
                    )
                )
                val openPrism = PendingIntent.getActivity(
                    context,
                    0,
                    Intent(context, MainActivity::class.java).addFlags(
                        Intent.FLAG_ACTIVITY_NEW_TASK or
                            Intent.FLAG_ACTIVITY_CLEAR_TOP or
                            Intent.FLAG_ACTIVITY_SINGLE_TOP
                    ),
                    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
                )
                val notification = NotificationCompat.Builder(context, CHANNEL_ID)
                    .setSmallIcon(android.R.drawable.stat_sys_download)
                    .setContentTitle("Prism downloads need attention")
                    .setContentText("Open Prism to resume downloads interrupted by the restart.")
                    .setStyle(
                        NotificationCompat.BigTextStyle().bigText(
                            "Some downloads were queued or interrupted before the restart. Open Prism to safely recover and resume them."
                        )
                    )
                    .setContentIntent(openPrism)
                    .setAutoCancel(true)
                    .setPriority(NotificationCompat.PRIORITY_DEFAULT)
                    .build()
                manager.notify(NOTIFICATION_ID, notification)
            } catch (_: Exception) {
                // Boot receivers must finish promptly; the Activity performs a
                // second recovery attempt whenever the user opens the app.
            } finally {
                pendingResult.finish()
            }
        }
    }

    private companion object {
        const val CHANNEL_ID = "prism_download_recovery"
        const val NOTIFICATION_ID = 2092
    }
}
