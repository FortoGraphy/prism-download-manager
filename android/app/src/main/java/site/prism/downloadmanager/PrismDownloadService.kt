package site.prism.downloadmanager

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.IBinder
import androidx.core.app.NotificationCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import java.io.File
import java.util.concurrent.ConcurrentHashMap

/**
 * Foreground owner for Prism's custom HTTP engine.
 *
 * Transfers are persisted in Room and processed by a single-worker FIFO queue. The
 * engine retains incomplete bytes in a sibling .part file for resume after process
 * death. Queue claims and state transitions are conditional to prevent stale actions
 * from restarting cancelled or paused work.
 */
class PrismDownloadService : Service() {
    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val notificationManager by lazy {
        getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
    }

    override fun onCreate() {
        super.onCreate()
        createNotificationChannel()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // Android may recreate a START_STICKY service with a null intent after process death.
        if (intent == null) {
            startForeground(
                NOTIFICATION_ID,
                buildNotification("Recovering interrupted downloads", 0, 0, false)
            )
            serviceScope.launch { recoverInterruptedTransfers(startId) }
            return START_STICKY
        }

        when (intent.action) {
            ACTION_RECOVER -> {
                startForeground(
                    NOTIFICATION_ID,
                    buildNotification("Checking saved downloads", 0, 0, false)
                )
                serviceScope.launch { recoverInterruptedTransfers(startId) }
            }
            ACTION_START -> {
                val id = intent.getLongExtra(EXTRA_ID, 0L)
                val url = intent.getStringExtra(EXTRA_URL).orEmpty()
                val fileName = sanitizeDownloadFileName(intent.getStringExtra(EXTRA_FILE_NAME).orEmpty())
                if (id <= 0L || validateDownloadUrl(url) == null) {
                    stopSelf(startId)
                    return START_NOT_STICKY
                }
                val directory = getExternalFilesDir(android.os.Environment.DIRECTORY_DOWNLOADS)
                if (directory == null) {
                    stopSelf(startId)
                    return START_NOT_STICKY
                }
                val destination = File(directory, fileName)
                startForeground(NOTIFICATION_ID, buildNotification("Preparing $fileName", 0, 0, true))
                enqueueTransfer(id, url, fileName, destination)
            }
            ACTION_PAUSE -> {
                val id = intent.getLongExtra(EXTRA_ID, 0L)
                controls[id]?.pause()
                serviceScope.launch {
                    database().engineTransferDao().updateActiveState(id, STATE_PAUSED)
                }
            }
            ACTION_RESUME -> {
                val id = intent.getLongExtra(EXTRA_ID, 0L)
                val activeControl = controls[id]
                activeControl?.resume()
                serviceScope.launch {
                    val dao = database().engineTransferDao()
                    val nextState = if (activeControl != null) STATE_DOWNLOADING else STATE_QUEUED
                    if (dao.updateActiveState(id, nextState) > 0 && nextState == STATE_QUEUED) {
                        ensureQueueWorker()
                    }
                }
            }
            ACTION_CANCEL -> {
                val id = intent.getLongExtra(EXTRA_ID, 0L)
                controls[id]?.cancel()
                serviceScope.launch {
                    database().engineTransferDao().updateActiveState(id, STATE_CANCELLED)
                }
            }
            else -> stopSelf(startId)
        }
        return START_STICKY
    }

    private suspend fun recoverInterruptedTransfers(startId: Int) {
        // Serialize recovery against queue startup. Without this gate, a worker could
        // claim a transfer after the initial active check while recovery is rewriting
        // its persisted state.
        synchronized(this) {
            if (queueWorkerActive || recoveryInProgress) return
            recoveryInProgress = true
        }

        val hasQueuedWork = try {
            // Acquire the database inside the guarded block too: initialization can
            // fail, and the recovery gate must still be released in that case.
            val dao = database().engineTransferDao()
            // The process has no surviving workers for records left Downloading.
            // Use a conditional update so a concurrent pause/cancel is never undone.
            dao.getAll()
                .filter { it.state == STATE_DOWNLOADING }
                .forEach { transfer -> dao.requeueInterrupted(transfer.id) }
            dao.getNextQueued() != null
        } finally {
            synchronized(this) { recoveryInProgress = false }
        }

        if (hasQueuedWork) {
            ensureQueueWorker()
        } else {
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf(startId)
        }
    }

    private var queueWorker: Job? = null
    @Volatile private var recoveryInProgress = false

    private fun enqueueTransfer(id: Long, url: String, fileName: String, destination: File) {
        serviceScope.launch {
            val dao = database().engineTransferDao()
            val previous = dao.findById(id)
            dao.upsert(
                EngineTransfer(
                    id = id,
                    sourceUrl = url,
                    fileName = fileName,
                    destinationPath = destination.absolutePath,
                    state = STATE_QUEUED,
                    downloadedBytes = previous?.downloadedBytes ?: 0L,
                    totalBytes = previous?.totalBytes,
                    createdAtEpochMs = previous?.createdAtEpochMs ?: System.currentTimeMillis(),
                    errorMessage = null
                )
            )
            ensureQueueWorker()
        }
    }

    @Synchronized
    private fun ensureQueueWorker() {
        if (recoveryInProgress || queueWorker?.isActive == true) return
        queueWorkerActive = true
        queueWorker = serviceScope.launch {
            try {
                val dao = database().engineTransferDao()
                while (true) {
                    val next = dao.claimNextQueued() ?: break
                    if (!runTransfer(next)) continue
                }
            } finally {
                queueWorkerActive = false
                synchronized(this@PrismDownloadService) { queueWorker = null }
                val hasMore = database().engineTransferDao().getNextQueued() != null
                if (hasMore) {
                    ensureQueueWorker()
                } else if (controls.isEmpty()) {
                    stopForeground(STOP_FOREGROUND_DETACH)
                    stopSelf()
                }
            }
        }
    }

    private suspend fun runTransfer(item: EngineTransfer): Boolean {
        val id = item.id
        val control = DownloadControl()
        if (controls.putIfAbsent(id, control) != null) return false
        val dao = database().engineTransferDao()
        // Cancellation or pause can land after the queue claim but before this
        // coroutine starts. Re-check persisted state before opening the socket.
        val claimed = dao.findById(id)
        if (claimed?.state != STATE_DOWNLOADING) {
            controls.remove(id, control)
            return false
        }
        val destination = File(item.destinationPath)
        currentNotificationTransferId = id
        val initial = claimed.copy(errorMessage = null)
        notificationManager.notify(
            NOTIFICATION_ID,
            buildNotification("Downloading ${item.fileName}", item.downloadedBytes, item.totalBytes ?: 0L, item.totalBytes != null)
        )
        try {
            val result = HttpDownloadEngine().download(item.sourceUrl, destination, control) { progress ->
                runBlocking {
                    val current = dao.findById(id) ?: initial
                    dao.upsert(current.copy(
                        downloadedBytes = progress.downloadedBytes,
                        totalBytes = progress.totalBytes
                    ))
                    notificationManager.notify(
                        NOTIFICATION_ID,
                        buildNotification(
                            item.fileName,
                            progress.downloadedBytes,
                            progress.totalBytes ?: 0L,
                            progress.totalBytes != null
                        )
                    )
                }
            }
            dao.findById(id)?.let {
                dao.upsert(it.copy(
                    state = STATE_COMPLETED,
                    downloadedBytes = result.downloadedBytes,
                    totalBytes = result.totalBytes
                ))
            }
            notificationManager.notify(
                NOTIFICATION_ID,
                buildNotification("${item.fileName} complete", result.downloadedBytes, result.totalBytes ?: result.downloadedBytes, true)
            )
        } catch (error: Exception) {
            val cancelled = error.message?.contains("cancelled", ignoreCase = true) == true
            dao.findById(id)?.let {
                dao.upsert(it.copy(
                    state = if (cancelled) STATE_CANCELLED else STATE_FAILED,
                    errorMessage = error.localizedMessage ?: "Download failed."
                ))
            }
            notificationManager.notify(
                NOTIFICATION_ID,
                buildNotification(
                    if (cancelled) "${item.fileName} cancelled" else "${item.fileName} failed",
                    item.downloadedBytes,
                    item.totalBytes ?: 0L,
                    false
                )
            )
        } finally {
            controls.remove(id)
        }
        return true
    }

    private fun buildNotification(title: String, downloaded: Long, total: Long, determinate: Boolean): Notification {
        val pauseIntent = servicePendingIntent(ACTION_PAUSE, 1)
        val resumeIntent = servicePendingIntent(ACTION_RESUME, 2)
        val cancelIntent = servicePendingIntent(ACTION_CANCEL, 3)
        val builder = NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(android.R.drawable.stat_sys_download)
            .setContentTitle("Prism Download Manager")
            .setContentText(title)
            .setOnlyAlertOnce(true)
            .setOngoing(determinate && total > 0 && downloaded < total)
            .setProgress(
                100,
                if (total > 0) ((downloaded * 100) / total).toInt().coerceIn(0, 100) else 0,
                !determinate
            )
            .addAction(0, "Pause", pauseIntent)
            .addAction(0, "Resume", resumeIntent)
            .addAction(0, "Cancel", cancelIntent)
        return builder.build()
    }

    private fun servicePendingIntent(action: String, requestCode: Int): PendingIntent {
        val intent = Intent(this, PrismDownloadService::class.java).apply {
            this.action = action
            putExtra(EXTRA_ID, currentNotificationTransferId)
        }
        return PendingIntent.getService(
            this,
            requestCode,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
    }

    private var currentNotificationTransferId: Long = 0L

    private fun createNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            notificationManager.createNotificationChannel(
                NotificationChannel(CHANNEL_ID, "Prism downloads", NotificationManager.IMPORTANCE_LOW)
            )
        }
    }

    private fun database() = PrismDatabase.getInstance(applicationContext)

    override fun onDestroy() {
        serviceScope.cancel()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    companion object {
        private const val CHANNEL_ID = "prism_downloads"
        private const val NOTIFICATION_ID = 2091
        private const val ACTION_START = "site.prism.downloadmanager.START"
        private const val ACTION_RECOVER = "site.prism.downloadmanager.RECOVER"
        private const val ACTION_PAUSE = "site.prism.downloadmanager.PAUSE"
        private const val ACTION_RESUME = "site.prism.downloadmanager.RESUME"
        private const val ACTION_CANCEL = "site.prism.downloadmanager.CANCEL"
        private const val EXTRA_ID = "transfer_id"
        private const val EXTRA_URL = "source_url"
        private const val EXTRA_FILE_NAME = "file_name"

        const val STATE_QUEUED = "Queued"
        const val STATE_DOWNLOADING = "Downloading"
        const val STATE_PAUSED = "Paused"
        const val STATE_COMPLETED = "Completed"
        const val STATE_FAILED = "Failed"
        const val STATE_CANCELLED = "Cancelled"

        private val controls = ConcurrentHashMap<Long, DownloadControl>()
        @Volatile private var queueWorkerActive = false

        fun isQueueActive(): Boolean = queueWorkerActive

        fun recover(context: Context) {
            val intent = Intent(context, PrismDownloadService::class.java).apply {
                action = ACTION_RECOVER
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                context.startForegroundService(intent)
            } else {
                context.startService(intent)
            }
        }

        fun start(context: Context, id: Long, url: String, fileName: String) {
            val intent = Intent(context, PrismDownloadService::class.java).apply {
                action = ACTION_START
                putExtra(EXTRA_ID, id)
                putExtra(EXTRA_URL, url)
                putExtra(EXTRA_FILE_NAME, fileName)
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                context.startForegroundService(intent)
            } else {
                context.startService(intent)
            }
        }

        fun isActive(id: Long): Boolean = controls.containsKey(id)

        fun pause(context: Context, id: Long) = sendControl(context, ACTION_PAUSE, id)
        fun resume(context: Context, id: Long) = sendControl(context, ACTION_RESUME, id)
        fun cancel(context: Context, id: Long) = sendControl(context, ACTION_CANCEL, id)

        private fun sendControl(context: Context, action: String, id: Long) {
            context.startService(Intent(context, PrismDownloadService::class.java).apply {
                this.action = action
                putExtra(EXTRA_ID, id)
            })
        }
    }
}
