package site.prism.downloadmanager

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.IBinder
import androidx.core.app.NotificationCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import java.io.File
import java.util.concurrent.ConcurrentHashMap

/**
 * Foreground owner for Prism's custom HTTP engine.
 *
 * Transfers are persisted in Room and processed by a bounded FIFO worker pool. The
 * engine retains incomplete bytes in a sibling .part file for resume after process
 * death. Queue claims and state transitions are conditional to prevent stale actions
 * from restarting cancelled or paused work.
 */
internal fun resolveTransferNotificationState(
    persistedState: String?,
    cancellationObserved: Boolean
): String = when (persistedState) {
    PrismDownloadService.STATE_PAUSED -> PrismDownloadService.STATE_PAUSED
    PrismDownloadService.STATE_CANCELLED -> PrismDownloadService.STATE_CANCELLED
    PrismDownloadService.STATE_COMPLETED -> PrismDownloadService.STATE_COMPLETED
    PrismDownloadService.STATE_FAILED -> PrismDownloadService.STATE_FAILED
    else -> if (cancellationObserved) {
        PrismDownloadService.STATE_CANCELLED
    } else {
        PrismDownloadService.STATE_FAILED
    }
}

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
        synchronized(this) { lastStartId = startId }
        // Android may recreate a START_STICKY service with a null intent after process death.
        if (intent == null) {
            requestRecovery(startId, "Recovering interrupted downloads")
            return START_STICKY
        }

        when (intent.action) {
            ACTION_RECOVER -> {
                requestRecovery(startId, "Checking saved downloads")
            }
            ACTION_CONFIG_CHANGED -> {
                ensureQueueWorkers()
                if (synchronized(this) { queueWorkers.isEmpty() }) stopIfIdle(startId)
            }
            ACTION_START -> {
                val id = intent.getLongExtra(EXTRA_ID, 0L)
                val url = intent.getStringExtra(EXTRA_URL).orEmpty()
                val fileName = sanitizeDownloadFileName(intent.getStringExtra(EXTRA_FILE_NAME).orEmpty())
                if (id <= 0L || validateDownloadUrl(url) == null) {
                    stopIfIdle(startId)
                    return START_NOT_STICKY
                }
                val directory = getExternalFilesDir(android.os.Environment.DIRECTORY_DOWNLOADS)
                if (directory == null) {
                    stopIfIdle(startId)
                    return START_NOT_STICKY
                }
                val configuredFolder = getSharedPreferences(PREFERENCES_NAME, Context.MODE_PRIVATE)
                    .getString("download_subfolder", "").orEmpty()
                val safeFolder = sanitizeDownloadSubfolder(configuredFolder)
                if (safeFolder == null) {
                    stopIfIdle(startId)
                    return START_NOT_STICKY
                }
                val targetDirectory = if (safeFolder.isBlank()) directory else File(directory, safeFolder)
                if (!targetDirectory.exists() && !targetDirectory.mkdirs()) {
                    stopIfIdle(startId)
                    return START_NOT_STICKY
                }
                val destination = File(targetDirectory, fileName)
                startForeground(NOTIFICATION_ID, buildForegroundNotification("Preparing $fileName"))
                enqueueTransfer(id, url, fileName, destination)
            }
            ACTION_PAUSE -> {
                val id = intent.getLongExtra(EXTRA_ID, 0L)
                synchronized(this) { pendingOperations++ }
                serviceScope.launch {
                    try {
                        val dao = database().engineTransferDao()
                        if (dao.updateActiveState(id, STATE_PAUSED) > 0) {
                            controls[id]?.pause()
                            postTransferNotification(id, STATE_PAUSED)
                        }
                    } finally {
                        synchronized(this@PrismDownloadService) { pendingOperations-- }
                        stopIfIdle(startId)
                    }
                }
            }
            ACTION_RESUME -> {
                val id = intent.getLongExtra(EXTRA_ID, 0L)
                // Resume may be triggered by a notification while the app is backgrounded.
                startForeground(NOTIFICATION_ID, buildForegroundNotification("Resuming download"))
                val activeControl = controls[id]
                synchronized(this) { pendingOperations++ }
                serviceScope.launch {
                    try {
                        val dao = database().engineTransferDao()
                        val nextState = if (activeControl != null) STATE_DOWNLOADING else STATE_QUEUED
                        if (dao.updateActiveState(id, nextState) > 0) {
                            activeControl?.resume()
                            if (nextState == STATE_QUEUED) ensureQueueWorkers()
                            postTransferNotification(id, nextState)
                        }
                    } finally {
                        synchronized(this@PrismDownloadService) { pendingOperations-- }
                        stopIfIdle(startId)
                    }
                }
            }
            ACTION_CANCEL -> {
                val id = intent.getLongExtra(EXTRA_ID, 0L)
                synchronized(this) { pendingOperations++ }
                serviceScope.launch {
                    try {
                        val dao = database().engineTransferDao()
                        if (dao.updateActiveState(id, STATE_CANCELLED) > 0) {
                            controls[id]?.cancel()
                            postTransferNotification(id, STATE_CANCELLED)
                        }
                    } finally {
                        synchronized(this@PrismDownloadService) { pendingOperations-- }
                        stopIfIdle(startId)
                    }
                }
            }
            ACTION_SET_PRIORITY -> {
                val id = intent.getLongExtra(EXTRA_ID, 0L)
                val priority = intent.getIntExtra(EXTRA_PRIORITY, PRIORITY_NORMAL)
                    .coerceIn(PRIORITY_LOW, PRIORITY_HIGH)
                synchronized(this) { pendingOperations++ }
                serviceScope.launch {
                    try {
                        if (database().engineTransferDao().updatePriority(id, priority) > 0) {
                            ensureQueueWorkers()
                        }
                    } finally {
                        synchronized(this@PrismDownloadService) { pendingOperations-- }
                        stopIfIdle(startId)
                    }
                }
            }
            else -> stopIfIdle(startId)
        }
        return START_STICKY
    }

    @Synchronized
    private fun beginRecovery(): Boolean {
        if (serviceDestroyed || queueWorkerActive || recoveryInProgress) return false
        recoveryInProgress = true
        return true
    }

    private fun requestRecovery(startId: Int, title: String) {
        // Acquire the gate on the service's main thread before launching the coroutine.
        // Otherwise a queue worker could start in the gap before recovery begins.
        if (!beginRecovery()) return
        try {
            startForeground(
                NOTIFICATION_ID,
                buildForegroundNotification(title)
            )
        } catch (error: Throwable) {
            synchronized(this) { recoveryInProgress = false }
            throw error
        }
        serviceScope.launch { recoverInterruptedTransfers(startId) }
    }

    private suspend fun recoverInterruptedTransfers(startId: Int) {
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
            ensureQueueWorkers()
        } else {
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf(startId)
        }
    }

    private val queueWorkers = mutableSetOf<Job>()
    @Volatile private var recoveryInProgress = false
    @Volatile private var serviceDestroyed = false
    private var lastStartId = 0
    private var pendingOperations = 0

    /** Do not tear down a service that may already own unrelated active work. */
    private fun stopIfIdle(startId: Int) {
        val idle = synchronized(this) {
            !serviceDestroyed && queueWorkers.isEmpty() && controls.isEmpty() && pendingOperations == 0 && !recoveryInProgress
        }
        if (idle) stopSelfResult(startId)
    }

    private fun enqueueTransfer(id: Long, url: String, fileName: String, destination: File) {
        synchronized(this) { pendingOperations++ }
        serviceScope.launch {
            try {
                val dao = database().engineTransferDao()
                val previous = dao.findById(id)
                dao.upsert(
                    EngineTransfer(
                        id = id,
                        sourceUrl = url,
                        fileName = fileName,
                        destinationPath = previous?.destinationPath ?: destination.absolutePath,
                        state = STATE_QUEUED,
                        downloadedBytes = previous?.downloadedBytes ?: 0L,
                        totalBytes = previous?.totalBytes,
                        createdAtEpochMs = previous?.createdAtEpochMs ?: System.currentTimeMillis(),
                        priority = previous?.priority ?: PRIORITY_NORMAL,
                        errorMessage = null
                    )
                )
                ensureQueueWorkers()
            } finally {
                synchronized(this@PrismDownloadService) { pendingOperations-- }
            }
        }
    }

    @Synchronized
    private fun ensureQueueWorkers() {
        if (serviceDestroyed || recoveryInProgress) return
        val limit = configuredConcurrency()
        while (queueWorkers.size < limit) {
            lateinit var worker: Job
            worker = serviceScope.launch(start = CoroutineStart.LAZY) {
                try {
                    val dao = database().engineTransferDao()
                    while (true) {
                        // If the user lowers the limit, let already-running transfers
                        // finish but retire excess workers before claiming more work.
                        val shouldRetire = synchronized(this@PrismDownloadService) {
                            serviceDestroyed || queueWorkers.size > configuredConcurrency()
                        }
                        if (shouldRetire) break
                        val next = dao.claimNextQueued() ?: break
                        runTransfer(next)
                    }
                } finally {
                    synchronized(this@PrismDownloadService) {
                        queueWorkers.remove(worker)
                        if (!serviceDestroyed) queueWorkerActive = queueWorkers.isNotEmpty()
                    }
                    val hasMore = !serviceDestroyed && runCatching {
                        database().engineTransferDao().getNextQueued() != null
                    }.getOrDefault(false)
                    if (hasMore) {
                        ensureQueueWorkers()
                    } else {
                        // stopSelfResult protects a newly arrived start request: if a
                        // later onStartCommand has run, the older startId cannot stop
                        // the service underneath its newly enqueued work.
                        val idleStartId = synchronized(this@PrismDownloadService) {
                            if (!serviceDestroyed && queueWorkers.isEmpty() && controls.isEmpty() && pendingOperations == 0) lastStartId else 0
                        }
                        if (idleStartId > 0) {
                            if (stopSelfResult(idleStartId)) {
                                stopForeground(STOP_FOREGROUND_REMOVE)
                            } else {
                                ensureQueueWorkers()
                            }
                        }
                    }
                }
            }
            queueWorkers.add(worker)
            queueWorkerActive = true
            worker.start()
        }
    }

    private fun configuredConcurrency(): Int {
        val selected = getSharedPreferences(PREFERENCES_NAME, Context.MODE_PRIVATE)
            .getInt(KEY_MAX_CONCURRENT_DOWNLOADS, DEFAULT_CONCURRENCY)
        return DownloadSettings.normalizeConcurrency(selected)
    }

    private fun buildForegroundNotification(title: String): Notification =
        NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(android.R.drawable.stat_sys_download)
            .setContentTitle("Prism Download Manager")
            .setContentText(title)
            .setContentIntent(openAppPendingIntent())
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setShowWhen(false)
            .setOnlyAlertOnce(true)
            .setOngoing(true)
            .build()

    private suspend fun runTransfer(item: EngineTransfer): Boolean {
        val id = item.id
        val control = DownloadControl()
        if (controls.putIfAbsent(id, control) != null) return false

        try {
            val dao = database().engineTransferDao()
            // Cancellation or pause can land after the queue claim but before this
            // coroutine starts. Re-check persisted state before opening the socket.
            val claimed = dao.findById(id)
            if (claimed?.state != STATE_DOWNLOADING) return false

            val destination = File(item.destinationPath)
            notificationManager.notify(
                notificationId(id),
                buildNotification(
                    "Downloading ${item.fileName}",
                    item.downloadedBytes,
                    item.totalBytes ?: 0L,
                    item.totalBytes != null,
                    id
                )
            )

            val result = HttpDownloadEngine().download(item.sourceUrl, destination, control) { progress ->
                runBlocking {
                    dao.updateProgress(id, progress.downloadedBytes, progress.totalBytes)
                    notificationManager.notify(
                        notificationId(id),
                        buildNotification(
                            buildProgressNotificationText(item.fileName, progress),
                            progress.downloadedBytes,
                            progress.totalBytes ?: 0L,
                            progress.totalBytes != null,
                            id
                        )
                    )
                }
            }
            if (dao.completeTransfer(id, result.downloadedBytes, result.totalBytes) == 1) {
                notificationManager.notify(
                    notificationId(id),
                    buildNotification(
                        "${item.fileName} complete",
                        result.downloadedBytes,
                        result.totalBytes ?: result.downloadedBytes,
                        true,
                        id,
                        STATE_COMPLETED
                    )
                )
            }
            return true
        } catch (error: Exception) {
            val cancelled = error.message?.contains("cancelled", ignoreCase = true) == true
            // A pause (including Android 15's service timeout) is persisted before
            // the worker is cancelled. Respect that durable state when refreshing
            // the notification instead of incorrectly replacing it with "cancelled".
            val savedTransfer = runCatching {
                val dao = database().engineTransferDao()
                dao.finishTransferWithError(
                    id,
                    if (cancelled) STATE_CANCELLED else STATE_FAILED,
                    error.localizedMessage ?: "Download failed."
                )
                dao.findById(id)
            }.getOrNull()
            val notificationState = resolveTransferNotificationState(savedTransfer?.state, cancelled)
            val notificationTitle = when (notificationState) {
                STATE_PAUSED -> "${item.fileName} paused"
                STATE_CANCELLED -> "${item.fileName} cancelled"
                STATE_COMPLETED -> "${item.fileName} complete"
                else -> "${item.fileName} failed"
            }
            runCatching {
                notificationManager.notify(
                    notificationId(id),
                    buildNotification(
                        notificationTitle,
                        savedTransfer?.downloadedBytes ?: item.downloadedBytes,
                        savedTransfer?.totalBytes ?: item.totalBytes ?: 0L,
                        savedTransfer?.totalBytes != null || item.totalBytes != null,
                        id,
                        notificationState
                    )
                )
            }
            return false
        } finally {
            controls.remove(id, control)
        }
    }

    private fun buildProgressNotificationText(
        fileName: String,
        progress: HttpDownloadEngine.Progress
    ): String {
        val speed = if (progress.bytesPerSecond > 0L) {
            "${formatBytes(progress.bytesPerSecond)}/s"
        } else {
            "Calculating speed…"
        }
        val eta = progress.estimatedRemainingSeconds?.let { seconds ->
            val minutes = seconds / 60L
            val remainingSeconds = seconds % 60L
            if (minutes > 0L) "${minutes}m ${remainingSeconds}s left" else "${remainingSeconds}s left"
        }
        return listOfNotNull(fileName, speed, eta).joinToString(" • ")
    }

    private fun formatBytes(bytes: Long): String {
        if (bytes < 1024L) return "$bytes B"
        val units = listOf("KB", "MB", "GB", "TB")
        var value = bytes.toDouble()
        var unit = -1
        do {
            value /= 1024.0
            unit++
        } while (value >= 1024.0 && unit < units.lastIndex)
        return "%.1f %s".format(value, units[unit])
    }

    private fun buildNotification(
        title: String,
        downloaded: Long,
        total: Long,
        determinate: Boolean,
        transferId: Long,
        state: String = STATE_DOWNLOADING
    ): Notification {
        val active = state == STATE_DOWNLOADING
        val resumable = state == STATE_PAUSED || state == STATE_QUEUED
        val terminal = state == STATE_COMPLETED || state == STATE_FAILED || state == STATE_CANCELLED
        val resultAlert = state == STATE_COMPLETED || state == STATE_FAILED
        val progress = if (total > 0L) {
            ((downloaded.toDouble() / total.toDouble()) * 100.0).toInt().coerceIn(0, 100)
        } else {
            0
        }
        val builder = NotificationCompat.Builder(this, if (resultAlert) RESULT_CHANNEL_ID else CHANNEL_ID)
            .setSmallIcon(
                when (state) {
                    STATE_COMPLETED -> android.R.drawable.stat_sys_download_done
                    STATE_FAILED -> android.R.drawable.stat_notify_error
                    else -> android.R.drawable.stat_sys_download
                }
            )
            .setContentTitle("Prism Download Manager")
            .setContentText(title)
            .setContentIntent(openAppPendingIntent())
            .setCategory(if (state == STATE_FAILED) NotificationCompat.CATEGORY_ERROR else NotificationCompat.CATEGORY_PROGRESS)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setOnlyAlertOnce(true)
            .setSilent(state == STATE_CANCELLED)
            .setAutoCancel(terminal)
            .setOngoing(!terminal && (active || resumable))
            .setProgress(100, progress, !determinate && !terminal)
        if (active) {
            builder.addAction(android.R.drawable.ic_media_pause, "Pause", servicePendingIntent(ACTION_PAUSE, transferId))
        } else if (resumable) {
            builder.addAction(android.R.drawable.ic_media_play, "Resume", servicePendingIntent(ACTION_RESUME, transferId))
        }
        if (!terminal) {
            builder.addAction(android.R.drawable.ic_menu_close_clear_cancel, "Cancel", servicePendingIntent(ACTION_CANCEL, transferId))
        }
        return builder.build()
    }

    private fun openAppPendingIntent(): PendingIntent {
        val intent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP
        }
        return PendingIntent.getActivity(
            this,
            0,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
    }

    private suspend fun postTransferNotification(transferId: Long, state: String) {
        val transfer = database().engineTransferDao().findById(transferId) ?: return
        val title = when (state) {
            STATE_PAUSED -> "${transfer.fileName} paused"
            STATE_QUEUED -> "${transfer.fileName} queued"
            STATE_CANCELLED -> "${transfer.fileName} cancelled"
            STATE_COMPLETED -> "${transfer.fileName} complete"
            STATE_FAILED -> "${transfer.fileName} failed"
            else -> "Downloading ${transfer.fileName}"
        }
        notificationManager.notify(
            notificationId(transferId),
            buildNotification(
                title,
                transfer.downloadedBytes,
                transfer.totalBytes ?: 0L,
                transfer.totalBytes != null,
                transferId,
                state
            )
        )
    }

    private fun notificationId(transferId: Long): Int {
        val candidate = (transferId xor (transferId ushr 32)).toInt()
        return if (candidate == NOTIFICATION_ID) candidate + 1 else candidate
    }

    private fun servicePendingIntent(action: String, transferId: Long): PendingIntent {
        val intent = Intent(this, PrismDownloadService::class.java).apply {
            this.action = action
            data = Uri.parse("prism-download://transfer/$transferId/$action")
            putExtra(EXTRA_ID, transferId)
        }
        val requestCode = notificationId(transferId) xor action.hashCode()
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        return if (action == ACTION_RESUME && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            PendingIntent.getForegroundService(this, requestCode, intent, flags)
        } else {
            PendingIntent.getService(this, requestCode, intent, flags)
        }
    }

    private fun createNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            notificationManager.createNotificationChannels(
                listOf(
                    NotificationChannel(CHANNEL_ID, "Download progress", NotificationManager.IMPORTANCE_LOW).apply {
                        description = "Ongoing download progress and controls."
                        setShowBadge(false)
                    },
                    NotificationChannel(RESULT_CHANNEL_ID, "Download results", NotificationManager.IMPORTANCE_DEFAULT).apply {
                        description = "Notifications when downloads complete or fail."
                    }
                )
            )
        }
    }

    private fun database() = PrismDatabase.getInstance(applicationContext)

    override fun onDestroy() {
        synchronized(this) {
            serviceDestroyed = true
            recoveryInProgress = false
            queueWorkers.clear()
            pendingOperations = 0
            queueWorkerActive = false
            controls.clear()
        }
        serviceScope.cancel()
        super.onDestroy()
    }

    @androidx.annotation.RequiresApi(Build.VERSION_CODES.VANILLA_ICE_CREAM)
    override fun onTimeout(startId: Int, fgsType: Int) {
        // Android 15 limits dataSync foreground services to a six-hour budget.
        // Persist active transfers as paused before stopping so their .part files can
        // be resumed when the user next opens Prism. Marking state first prevents the
        // worker's cancellation handler from overwriting this intentional pause.
        synchronized(this) { serviceDestroyed = true }
        runCatching {
            runBlocking(Dispatchers.IO) {
                val dao = database().engineTransferDao()
                val activeTransfers = dao.getDownloading()
                dao.pauseAllDownloading()
                activeTransfers.forEach { transfer ->
                    notificationManager.notify(
                        notificationId(transfer.id),
                        buildNotification(
                            "${transfer.fileName} paused",
                            transfer.downloadedBytes,
                            transfer.totalBytes ?: 0L,
                            transfer.totalBytes != null,
                            transfer.id,
                            STATE_PAUSED
                        )
                    )
                }
            }
        }
        controls.values.forEach { it.cancel() }
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf(startId)
    }

    override fun onBind(intent: Intent?): IBinder? = null

    companion object {
        private const val CHANNEL_ID = "prism_downloads"
        private const val RESULT_CHANNEL_ID = "prism_download_results"
        private const val NOTIFICATION_ID = 2091
        private const val ACTION_START = "site.prism.downloadmanager.START"
        private const val ACTION_RECOVER = "site.prism.downloadmanager.RECOVER"
        private const val ACTION_CONFIG_CHANGED = "site.prism.downloadmanager.CONFIG_CHANGED"
        private const val ACTION_PAUSE = "site.prism.downloadmanager.PAUSE"
        private const val ACTION_RESUME = "site.prism.downloadmanager.RESUME"
        private const val ACTION_CANCEL = "site.prism.downloadmanager.CANCEL"
        private const val ACTION_SET_PRIORITY = "site.prism.downloadmanager.SET_PRIORITY"
        private const val EXTRA_PRIORITY = "transfer_priority"
        const val PRIORITY_LOW = 0
        const val PRIORITY_NORMAL = 1
        const val PRIORITY_HIGH = 2
        private const val EXTRA_ID = "transfer_id"
        private const val EXTRA_URL = "source_url"
        private const val EXTRA_FILE_NAME = "file_name"
        private const val PREFERENCES_NAME = "prism_download_preferences"
        private const val KEY_MAX_CONCURRENT_DOWNLOADS = "max_concurrent_downloads"
        private const val DEFAULT_CONCURRENCY = 1

        const val STATE_QUEUED = "Queued"
        const val STATE_DOWNLOADING = "Downloading"
        const val STATE_PAUSED = "Paused"
        const val STATE_COMPLETED = "Completed"
        const val STATE_FAILED = "Failed"
        const val STATE_CANCELLED = "Cancelled"

        private val controls = ConcurrentHashMap<Long, DownloadControl>()
        @Volatile private var queueWorkerActive = false

        fun isQueueActive(): Boolean = queueWorkerActive

        fun setMaxConcurrentDownloads(context: Context, count: Int) {
            require(count in DownloadSettings.allowedConcurrency) { "Concurrency must be one of 1, 2, 3 or 5." }
            context.getSharedPreferences(PREFERENCES_NAME, Context.MODE_PRIVATE)
                .edit()
                .putInt(KEY_MAX_CONCURRENT_DOWNLOADS, count)
                .apply()
            context.startService(Intent(context, PrismDownloadService::class.java).apply {
                action = ACTION_CONFIG_CHANGED
            })
        }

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

        fun setPriority(context: Context, id: Long, priority: Int) {
            require(priority in PRIORITY_LOW..PRIORITY_HIGH)
            context.startService(Intent(context, PrismDownloadService::class.java).apply {
                action = ACTION_SET_PRIORITY
                putExtra(EXTRA_ID, id)
                putExtra(EXTRA_PRIORITY, priority)
            })
        }

        private fun sendControl(context: Context, action: String, id: Long) {
            val intent = Intent(context, PrismDownloadService::class.java).apply {
                this.action = action
                putExtra(EXTRA_ID, id)
            }
            if (action == ACTION_RESUME && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                context.startForegroundService(intent)
            } else {
                context.startService(intent)
            }
        }
    }
}
