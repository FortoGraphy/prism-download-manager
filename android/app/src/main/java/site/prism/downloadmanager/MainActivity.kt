package site.prism.downloadmanager

import android.Manifest
import android.app.DownloadManager
import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.content.pm.PackageManager
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.StatFs
import android.provider.Settings
import android.webkit.MimeTypeMap
import android.webkit.URLUtil
import java.io.File
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.FileProvider
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.Image
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.graphics.Color
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.remember
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import androidx.compose.ui.Modifier
import androidx.compose.ui.Alignment
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.unit.dp
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics

data class DownloadItem(
    val id: Long,
    val fileName: String,
    val status: String,
    val downloadedBytes: Long,
    val totalBytes: Long,
    val canOpen: Boolean,
    val sourceUrl: String,
    val failureReason: String?
) {
    val progress: Int
        get() = if (totalBytes > 0) {
            ((downloadedBytes * 100) / totalBytes).toInt().coerceIn(0, 100)
        } else {
            0
        }
}

class MainActivity : ComponentActivity() {
    private val downloads = mutableStateListOf<DownloadItem>()
    private val metadataById = mutableStateMapOf<Long, DownloadMetadata>()
    private val engineTransfers = mutableStateListOf<EngineTransfer>()
    private val database by lazy { PrismDatabase.getInstance(this) }
    private var message by mutableStateOf("Paste a direct HTTP or HTTPS link to get started.")
    private var notificationStatusMessage by mutableStateOf("Checking notification settings…")
    private var notificationActionLabel by mutableStateOf("Settings")
    private var maxConcurrentDownloads by mutableStateOf(1)
    private var incomingUrl by mutableStateOf("")
    private val handler = Handler(Looper.getMainLooper())
    private var downloadsRefreshJob: Job? = null
    private var engineRefreshJob: Job? = null

    private val notificationPermissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { granted ->
        updateNotificationDeliveryState()
        message = if (granted) {
            "Notifications enabled. Download progress and controls will appear in the notification shade."
        } else {
            "Notification permission was not granted. Downloads will continue; you can enable alerts from Download notifications."
        }
    }

    private val refreshTask = object : Runnable {
        override fun run() {
            refreshDownloads()
            handler.postDelayed(this, REFRESH_INTERVAL_MS)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        acceptIncomingIntent(intent)
        maxConcurrentDownloads = DownloadSettings.normalizeConcurrency(
            getSharedPreferences("prism_download_preferences", Context.MODE_PRIVATE)
                .getInt("max_concurrent_downloads", 1)
        )
        val preferences = getSharedPreferences("prism_download_preferences", Context.MODE_PRIVATE)
        updateNotificationDeliveryState()
        setContent {
            var darkMode by remember { mutableStateOf(preferences.getBoolean("dark_mode", false)) }
            var wifiOnly by remember { mutableStateOf(preferences.getBoolean("wifi_only_download_manager", false)) }
            var downloadSubfolder by remember { mutableStateOf(preferences.getString("download_subfolder", "") ?: "") }
            MaterialTheme(
                colorScheme = if (darkMode) {
                    darkColorScheme(
                        primary = Color(0xFFB4A5FF),
                        secondary = Color(0xFF8DD8FF),
                        background = Color(0xFF0B0D14),
                        surface = Color(0xFF171A25),
                        surfaceVariant = Color(0xFF252938)
                    )
                } else {
                    lightColorScheme(
                        primary = Color(0xFF5B4BC4),
                        secondary = Color(0xFF176D91),
                        background = Color(0xFFF5F4FA),
                        surface = Color(0xFFFFFFFF),
                        surfaceVariant = Color(0xFFECEAF5)
                    )
                }
            ) {
                Surface(modifier = Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
                    var url by remember { mutableStateOf(incomingUrl) }
                    var searchQuery by remember { mutableStateOf("") }
                    var selectedFilter by remember { mutableStateOf(preferences.getString("history_filter", "All") ?: "All") }
                    var selectedSort by remember { mutableStateOf(preferences.getString("history_sort", "Newest") ?: "Newest") }
                    var deleteTarget by remember { mutableStateOf<DownloadItem?>(null) }
                    var engineDeleteTarget by remember { mutableStateOf<EngineTransfer?>(null) }
                    var showClearCompleted by remember { mutableStateOf(false) }
                    var showBulkDeleteConfirm by remember { mutableStateOf(false) }
                    val selectedDownloadKeys = remember { mutableStateListOf<String>() }
                    var detailsText by remember { mutableStateOf<String?>(null) }
                    var renameTarget by remember { mutableStateOf<EngineTransfer?>(null) }
                    var renameValue by remember { mutableStateOf("") }
                    LaunchedEffect(incomingUrl) {
                        if (incomingUrl.isNotBlank()) {
                            url = incomingUrl
                            message = "Link received. Review it, then tap Download."
                            incomingUrl = ""
                        }
                    }
                    BoxWithConstraints(modifier = Modifier.fillMaxSize()) {
                        val horizontalPadding = if (maxWidth < 600.dp) 18.dp else 28.dp
                                                val filteredEngineTransfers = engineTransfers.filter { transfer ->
                            val matchesSearch = transfer.fileName.contains(searchQuery, ignoreCase = true) ||
                                transfer.sourceUrl.contains(searchQuery, ignoreCase = true)
                            val matchesFilter = when (selectedFilter) {
                                "Active" -> transfer.state == PrismDownloadService.STATE_DOWNLOADING ||
                                    transfer.state == PrismDownloadService.STATE_QUEUED
                                "Completed" -> transfer.state == PrismDownloadService.STATE_COMPLETED
                                "Failed" -> transfer.state == PrismDownloadService.STATE_FAILED
                                "Paused" -> transfer.state == PrismDownloadService.STATE_PAUSED
                                else -> true
                            }
                            matchesSearch && matchesFilter
                        }
                        val visibleEngineTransfers = when (selectedSort) {
                            "Name" -> filteredEngineTransfers.sortedBy { it.fileName.lowercase() }
                            "Largest" -> filteredEngineTransfers.sortedByDescending { it.totalBytes ?: 0L }
                            else -> filteredEngineTransfers.sortedByDescending { it.createdAtEpochMs }
                        }
                        val filteredDownloads = downloads.filter { item ->
                            val matchesSearch = item.fileName.contains(searchQuery, ignoreCase = true) ||
                                item.sourceUrl.contains(searchQuery, ignoreCase = true)
                            val matchesFilter = when (selectedFilter) {
                                "Active" -> item.status == "Downloading" || item.status == "Waiting"
                                "Completed" -> item.status == "Completed"
                                "Failed" -> item.status == "Failed"
                                "Paused" -> item.status == "Paused"
                                else -> true
                            }
                            matchesSearch && matchesFilter
                        }
                        val visibleDownloads = when (selectedSort) {
                            "Name" -> filteredDownloads.sortedBy { it.fileName.lowercase() }
                            "Largest" -> filteredDownloads.sortedByDescending { it.totalBytes }
                            else -> filteredDownloads.sortedByDescending { it.id }
                        }
                        // Keep storage state at the screen level, not inside a lazy item.
                        // LazyColumn may dispose off-screen items; this lookup should run once
                        // for the screen composition rather than restarting on scroll.
                        var storageCapacity by remember { mutableStateOf<Pair<Long, Long>?>(null) }
                        LaunchedEffect(Unit) {
                            storageCapacity = withContext(Dispatchers.IO) {
                                getExternalFilesDir(android.os.Environment.DIRECTORY_DOWNLOADS)?.let { directory ->
                                    val stats = StatFs(directory.path)
                                    val freeBytes = stats.availableBlocksLong * stats.blockSizeLong
                                    val totalBytes = stats.blockCountLong * stats.blockSizeLong
                                    freeBytes to totalBytes
                                }
                            }
                        }
                        LazyColumn(
                            modifier = Modifier
                                .widthIn(max = 760.dp)
                                .fillMaxSize()
                                .align(Alignment.TopCenter)
                                .imePadding()
                                .padding(horizontal = horizontalPadding, vertical = 16.dp),
                            verticalArrangement = Arrangement.spacedBy(16.dp)
                        ) {
                            item(key = "dashboard") {
                                Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
                                    Card(
                                        modifier = Modifier.fillMaxWidth(),
                                        shape = RoundedCornerShape(24.dp),
                                        colors = CardDefaults.cardColors(
                                            containerColor = MaterialTheme.colorScheme.surface
                                        ),
                                        elevation = CardDefaults.cardElevation(defaultElevation = 2.dp)
                                    ) {
                                        Row(
                                            modifier = Modifier.fillMaxWidth().padding(18.dp),
                                            horizontalArrangement = Arrangement.SpaceBetween,
                                            verticalAlignment = Alignment.CenterVertically
                                        ) {
                                            Row(
                                                modifier = Modifier.weight(1f),
                                                horizontalArrangement = Arrangement.spacedBy(14.dp),
                                                verticalAlignment = Alignment.CenterVertically
                                            ) {
                                                Image(
                                                    painter = painterResource(id = R.drawable.prism_logo),
                                                    contentDescription = "Prism logo",
                                                    modifier = Modifier.size(58.dp),
                                                    contentScale = ContentScale.Fit
                                                )
                                                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                                    Text("Prism", style = MaterialTheme.typography.headlineMedium)
                                                    Text(
                                                        "DOWNLOAD MANAGER",
                                                        style = MaterialTheme.typography.labelMedium,
                                                        color = MaterialTheme.colorScheme.primary
                                                    )
                                                    Text(
                                                        "One beam. Many rays.",
                                                        style = MaterialTheme.typography.bodySmall,
                                                        color = MaterialTheme.colorScheme.onSurfaceVariant
                                                    )
                                                }
                                            }
                                            FilterChip(
                                                selected = darkMode,
                                                onClick = {
                                                    darkMode = !darkMode
                                                    preferences.edit().putBoolean("dark_mode", darkMode).apply()
                                                },
                                                label = { Text(if (darkMode) "Dark" else "Light") }
                                            )
                                        }
                                    }
                                    val completedCount = downloads.count { it.status == "Completed" } +
                                    engineTransfers.count { it.state == PrismDownloadService.STATE_COMPLETED }
                                    val activeCount = downloads.count { it.status == "Downloading" || it.status == "Waiting" } +
                                    engineTransfers.count { it.state == PrismDownloadService.STATE_DOWNLOADING || it.state == PrismDownloadService.STATE_QUEUED }
                                    val failedCount = downloads.count { it.status == "Failed" } +
                                    engineTransfers.count { it.state == PrismDownloadService.STATE_FAILED }
                                    Row(
                                        modifier = Modifier.fillMaxWidth(),
                                        horizontalArrangement = Arrangement.spacedBy(10.dp)
                                    ) {
                                        listOf(
                                            Triple("Active", activeCount, MaterialTheme.colorScheme.primary),
                                            Triple("Completed", completedCount, Color(0xFF23865A)),
                                            Triple("Failed", failedCount, MaterialTheme.colorScheme.error)
                                        ).forEach { (label, count, accent) ->
                                            Card(
                                                modifier = Modifier.weight(1f),
                                                shape = RoundedCornerShape(18.dp),
                                                colors = CardDefaults.cardColors(
                                                    containerColor = MaterialTheme.colorScheme.surface
                                                ),
                                                elevation = CardDefaults.cardElevation(defaultElevation = 1.dp)
                                            ) {
                                                Column(
                                                    modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 14.dp),
                                                    verticalArrangement = Arrangement.spacedBy(3.dp)
                                                ) {
                                                    Text(
                                                        count.toString(),
                                                        style = MaterialTheme.typography.headlineMedium,
                                                        color = accent
                                                    )
                                                    Text(
                                                        label,
                                                        style = MaterialTheme.typography.labelMedium,
                                                        color = MaterialTheme.colorScheme.onSurfaceVariant
                                                    )
                                                }
                                            }
                                        }
                                    }
                                    Card(
                                        modifier = Modifier.fillMaxWidth(),
                                        shape = RoundedCornerShape(22.dp),
                                        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface)
                                    ) {
                                        Column(
                                            modifier = Modifier.fillMaxWidth().padding(16.dp),
                                            verticalArrangement = Arrangement.spacedBy(12.dp)
                                        ) {
                                            Text("Download settings", style = MaterialTheme.typography.titleLarge)
                                            Text("Prism Engine parallel downloads", style = MaterialTheme.typography.titleSmall)
                                    Row(
                                    modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                                    ) {
                                    listOf(1, 2, 3, 5).forEach { count ->
                                    FilterChip(
                                        selected = maxConcurrentDownloads == count,
                                        onClick = {
                                            maxConcurrentDownloads = count
                                            PrismDownloadService.setMaxConcurrentDownloads(this@MainActivity, count)
                                            message = "Prism Engine concurrency set to $count."
                                        },
                                        label = { Text("$count") }
                                    )
                                    }
                                    }
                                    Text(
                                        "Applies to Prism Engine (beta) only. Android DownloadManager uses its own scheduling.",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant
                                    )
                                    storageCapacity?.let { (freeBytes, totalBytes) ->
                                    Card(modifier = Modifier.fillMaxWidth()) {
                                    Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                    Text("Download storage", style = MaterialTheme.typography.titleSmall)
                                    Text("${formatBytes(freeBytes)} available of ${formatBytes(totalBytes)}")
                                    LinearProgressIndicator(
                                    progress = { if (totalBytes > 0L) (1f - freeBytes.toFloat() / totalBytes.toFloat()).coerceIn(0f, 1f) else 0f },
                                    modifier = Modifier.fillMaxWidth()
                                    )
                                    Text("Files are stored in Prism's app-specific Downloads folder.", style = MaterialTheme.typography.bodySmall)
                                    }
                                    }
                                    }
                                    Text("Save location", style = MaterialTheme.typography.titleSmall)
                                    OutlinedTextField(
                                        value = downloadSubfolder,
                                        onValueChange = { downloadSubfolder = it },
                                        modifier = Modifier.fillMaxWidth(),
                                        label = { Text("Folder inside Prism Downloads") },
                                        placeholder = { Text("e.g. Movies or Documents/Work") },
                                        singleLine = true,
                                        supportingText = { Text("Leave blank for the default folder. Applies to new downloads.") }
                                    )
                                    androidx.compose.material3.OutlinedButton(
                                        onClick = {
                                            val safe = sanitizeDownloadSubfolder(downloadSubfolder)
                                            if (safe == null) {
                                                message = "Enter a relative folder path. '..' and absolute paths are not allowed."
                                            } else {
                                                downloadSubfolder = safe
                                                preferences.edit().putString("download_subfolder", safe).apply()
                                                message = if (safe.isBlank()) "Default Prism Downloads folder selected." else "New downloads will be saved in $safe."
                                            }
                                        },
                                        modifier = Modifier.fillMaxWidth()
                                    ) { Text("Save download location") }
                                    Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween
                                    ) {
                                    Column(modifier = Modifier.weight(1f)) {
                                    Text("Wi-Fi only", style = MaterialTheme.typography.titleSmall)
                                    Text(
                                    "Restrict Android DownloadManager transfers to unmetered networks.",
                                    style = MaterialTheme.typography.bodySmall
                                    )
                                    }
                                    Switch(
                                    modifier = Modifier.semantics {
                                    contentDescription = "Wi-Fi only for Android DownloadManager"
                                    },
                                    checked = wifiOnly,
                                    onCheckedChange = { enabled ->
                                    wifiOnly = enabled
                                    preferences.edit().putBoolean("wifi_only_download_manager", enabled).apply()
                                    message = if (enabled) {
                                    "Wi-Fi only enabled for Android DownloadManager. Prism Engine is unaffected."
                                    } else {
                                    "Wi-Fi only disabled."
                                    }
                                    }
                                    )
                                    }
                                    Row(
                                        modifier = Modifier.fillMaxWidth(),
                                        horizontalArrangement = Arrangement.SpaceBetween,
                                        verticalAlignment = Alignment.CenterVertically
                                    ) {
                                        Column(modifier = Modifier.weight(1f)) {
                                            Text("Download notifications", style = MaterialTheme.typography.titleSmall)
                                            Text(
                                                notificationStatusMessage,
                                                style = MaterialTheme.typography.bodySmall,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant
                                            )
                                        }
                                        androidx.compose.material3.OutlinedButton(
                                            onClick = { handleNotificationPermissionAction() }
                                        ) {
                                            Text(notificationActionLabel)
                                        }
                                    }
                                        }
                                    }
                                    Card(
                                        modifier = Modifier.fillMaxWidth(),
                                        shape = RoundedCornerShape(22.dp),
                                        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
                                        elevation = CardDefaults.cardElevation(defaultElevation = 1.dp)
                                    ) {
                                        Column(
                                            modifier = Modifier.fillMaxWidth().padding(16.dp),
                                            verticalArrangement = Arrangement.spacedBy(12.dp)
                                        ) {
                                            Column(verticalArrangement = Arrangement.spacedBy(3.dp)) {
                                                Text("Start a download", style = MaterialTheme.typography.titleLarge)
                                                Text(
                                                    "Paste a direct HTTP or HTTPS link.",
                                                    style = MaterialTheme.typography.bodySmall,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant
                                                )
                                            }
                                            OutlinedTextField(
                                                value = url,
                                                onValueChange = { url = it },
                                                modifier = Modifier.fillMaxWidth(),
                                                label = { Text("Download URL") },
                                                placeholder = { Text("https://example.com/file.zip") },
                                                singleLine = true,
                                                keyboardOptions = KeyboardOptions(
                                                    keyboardType = KeyboardType.Uri,
                                                    imeAction = ImeAction.Done
                                                ),
                                                shape = RoundedCornerShape(14.dp)
                                            )
                                            Row(
                                                modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                                                horizontalArrangement = Arrangement.spacedBy(8.dp)
                                            ) {
                                                Button(onClick = {
                                                    message = enqueueDownload(url)
                                                    if (message.startsWith("Download added")) {
                                                        url = ""
                                                        maybePromptForNotificationPermissionAfterDownload()
                                                    }
                                                    refreshDownloads()
                                                }) { Text("Download") }
                                                androidx.compose.material3.FilledTonalButton(onClick = {
                                                    message = startEngineDownload(url)
                                                    if (message.startsWith("Prism engine started")) {
                                                        url = ""
                                                        maybePromptForNotificationPermissionAfterDownload()
                                                    }
                                                    refreshEngineTransfers()
                                                }) { Text("Prism Engine · beta") }
                                                androidx.compose.material3.OutlinedButton(onClick = {
                                                    updateNotificationDeliveryState()
                                                    refreshDownloads()
                                                    refreshEngineTransfers()
                                                }) { Text("Refresh") }
                                            }
                                            Surface(
                                                modifier = Modifier.fillMaxWidth(),
                                                color = MaterialTheme.colorScheme.surfaceVariant,
                                                shape = RoundedCornerShape(14.dp)
                                            ) {
                                                Text(
                                                    message,
                                                    modifier = Modifier.padding(horizontal = 14.dp, vertical = 11.dp),
                                                    style = MaterialTheme.typography.bodySmall,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant
                                                )
                                            }
                                        }
                                    }
                                }
                            }
                            if (visibleEngineTransfers.isNotEmpty()) {
                                item(key = "engine-heading") {
                                    Text("Prism Engine transfers (${visibleEngineTransfers.size})", style = MaterialTheme.typography.titleMedium)
                                }
                                items(
                                    items = visibleEngineTransfers,
                                    key = { "engine-${it.id}" },
                                    contentType = { "engine-transfer" }
                                ) { transfer ->
                                    Card(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(18.dp), colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface)) {
                                    Column(
                                    modifier = Modifier.fillMaxWidth().padding(16.dp),
                                    verticalArrangement = Arrangement.spacedBy(9.dp)
                                    ) {
                                    Row(verticalAlignment = Alignment.CenterVertically) {
                                    androidx.compose.material3.Checkbox(
                                        checked = "e:${transfer.id}" in selectedDownloadKeys,
                                        onCheckedChange = { checked ->
                                            val key = "e:${transfer.id}"
                                            if (checked) { if (key !in selectedDownloadKeys) selectedDownloadKeys.add(key) } else selectedDownloadKeys.remove(key)
                                        }
                                    )
                                    Text(
                                    transfer.fileName,
                                    style = MaterialTheme.typography.titleSmall,
                                    maxLines = 2,
                                    overflow = TextOverflow.Ellipsis
                                    )
                                    }
                                    StatusBadge(transfer.state)
                                    if (transfer.state == PrismDownloadService.STATE_QUEUED) {
                                        Text(
                                            "Priority: " + when (transfer.priority) {
                                                PrismDownloadService.PRIORITY_HIGH -> "High"
                                                PrismDownloadService.PRIORITY_LOW -> "Low"
                                                else -> "Normal"
                                            },
                                            style = MaterialTheme.typography.bodySmall,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant
                                        )
                                    }
                                    if ((transfer.totalBytes ?: 0L) > 0L) {
                                    val percent = ((transfer.downloadedBytes * 100) / (transfer.totalBytes ?: 1L)).toInt().coerceIn(0, 100)
                                    LinearProgressIndicator(progress = { percent / 100f }, modifier = Modifier.fillMaxWidth())
                                    Text("${percent}% • ${formatBytes(transfer.downloadedBytes)} / ${formatBytes(transfer.totalBytes ?: 0L)}")
                                    } else if (transfer.state == PrismDownloadService.STATE_DOWNLOADING) {
                                    LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                                    Text(formatBytes(transfer.downloadedBytes))
                                    }
                                    transfer.errorMessage?.let { Text(it, style = MaterialTheme.typography.bodySmall) }
                                    Row(
                                    modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                                    ) {
                                    if (transfer.state == PrismDownloadService.STATE_QUEUED) {
                                        androidx.compose.material3.OutlinedButton(onClick = {
                                            PrismDownloadService.setPriority(this@MainActivity, transfer.id, PrismDownloadService.PRIORITY_LOW)
                                            message = "Queue priority set to Low."
                                            refreshEngineTransfers()
                                        }) { Text("Low") }
                                        androidx.compose.material3.OutlinedButton(onClick = {
                                            PrismDownloadService.setPriority(this@MainActivity, transfer.id, PrismDownloadService.PRIORITY_NORMAL)
                                            message = "Queue priority set to Normal."
                                            refreshEngineTransfers()
                                        }) { Text("Normal") }
                                        androidx.compose.material3.OutlinedButton(onClick = {
                                            PrismDownloadService.setPriority(this@MainActivity, transfer.id, PrismDownloadService.PRIORITY_HIGH)
                                            message = "Queue priority set to High."
                                            refreshEngineTransfers()
                                        }) { Text("High") }
                                    }
                                    if (transfer.state == PrismDownloadService.STATE_DOWNLOADING) {
                                    androidx.compose.material3.FilledTonalButton(onClick = { PrismDownloadService.pause(this@MainActivity, transfer.id) }) { Text("Pause") }
                                    }
                                    if (transfer.state == PrismDownloadService.STATE_PAUSED) {
                                    androidx.compose.material3.FilledTonalButton(onClick = { resumeEngineTransfer(transfer) }) { Text("Resume") }
                                    }
                                    androidx.compose.material3.OutlinedButton(onClick = {
                                        detailsText = "File: ${transfer.fileName}\nStatus: ${transfer.state}\nPriority: ${transfer.priority}\nURL: ${transfer.sourceUrl}\nSaved at: ${transfer.destinationPath}\nDownloaded: ${formatBytes(transfer.downloadedBytes)}\nTotal: ${transfer.totalBytes?.let { formatBytes(it) } ?: "Unknown"}\nCreated: ${java.text.DateFormat.getDateTimeInstance().format(java.util.Date(transfer.createdAtEpochMs))}\nError: ${transfer.errorMessage ?: "None"}"
                                    }) { Text("Details") }
                                    if (transfer.state == PrismDownloadService.STATE_COMPLETED) {
                                    Button(onClick = { openEngineTransfer(transfer) }) { Text("Open") }
                                    androidx.compose.material3.OutlinedButton(onClick = {
                                        renameTarget = transfer
                                        renameValue = transfer.fileName
                                    }) { Text("Rename") }
                                    }
                                    if (transfer.state == PrismDownloadService.STATE_FAILED ||
                                    transfer.state == PrismDownloadService.STATE_CANCELLED
                                    ) {
                                    androidx.compose.material3.FilledTonalButton(onClick = {
                                    message = startEngineDownload(transfer.sourceUrl)
                                    refreshEngineTransfers()
                                    }) { Text("Retry") }
                                    }
                                    if (transfer.state == PrismDownloadService.STATE_COMPLETED ||
                                    transfer.state == PrismDownloadService.STATE_FAILED ||
                                    transfer.state == PrismDownloadService.STATE_CANCELLED
                                    ) {
                                    androidx.compose.material3.OutlinedButton(onClick = { engineDeleteTarget = transfer }) {
                                    Text("Delete")
                                    }
                                    }
                                    if (transfer.state == PrismDownloadService.STATE_DOWNLOADING ||
                                    transfer.state == PrismDownloadService.STATE_PAUSED ||
                                    transfer.state == PrismDownloadService.STATE_QUEUED
                                    ) {
                                    androidx.compose.material3.FilledTonalButton(onClick = {
                                    PrismDownloadService.cancel(this@MainActivity, transfer.id)
                                    refreshEngineTransfers()
                                    }) { Text("Cancel") }
                                    }
                                    }
                                    }
                                    }
                                }
                            }
                            item(key = "history-controls") {
                                Card(
                                    modifier = Modifier.fillMaxWidth(),
                                    shape = RoundedCornerShape(22.dp),
                                    colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface)
                                ) {
                                    Column(
                                        modifier = Modifier.fillMaxWidth().padding(16.dp),
                                        verticalArrangement = Arrangement.spacedBy(12.dp)
                                    ) {
                                    Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween
                                    ) {
                                    Text(
                                        "Download history (${downloads.size + engineTransfers.size})",
                                        modifier = Modifier.weight(1f),
                                        style = MaterialTheme.typography.titleLarge,
                                        maxLines = 2,
                                        overflow = TextOverflow.Ellipsis
                                    )
                                    androidx.compose.material3.TextButton(onClick = {
                                        visibleDownloads.forEach { selectedDownloadKeys.add("s:${it.id}") }
                                        visibleEngineTransfers.forEach { selectedDownloadKeys.add("e:${it.id}") }
                                    }) { Text("Select visible") }
                                    androidx.compose.material3.OutlinedButton(
                                    onClick = { showClearCompleted = true },
                                    enabled = downloads.any { it.status == "Completed" } ||
                                    engineTransfers.any { it.state == PrismDownloadService.STATE_COMPLETED }
                                    ) { Text("Clear completed") }
                                    }
                                    if (selectedDownloadKeys.isNotEmpty()) {
                                        Row(
                                            modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                                            verticalAlignment = Alignment.CenterVertically
                                        ) {
                                            Text("${selectedDownloadKeys.size} selected", modifier = Modifier.weight(1f), style = MaterialTheme.typography.labelLarge)
                                            androidx.compose.material3.TextButton(onClick = {
                                                bulkRetry(selectedDownloadKeys.toList())
                                                selectedDownloadKeys.clear()
                                            }) { Text("Retry failed") }
                                            androidx.compose.material3.OutlinedButton(onClick = {
                                                showBulkDeleteConfirm = true
                                            }) { Text("Delete selected") }
                                            androidx.compose.material3.TextButton(onClick = { selectedDownloadKeys.clear() }) { Text("Clear") }
                                        }
                                    }
                                    OutlinedTextField(
                                    value = searchQuery,
                                    onValueChange = { searchQuery = it },
                                    modifier = Modifier.fillMaxWidth(),
                                    label = { Text("Search downloads") },
                                    singleLine = true,
                                    shape = RoundedCornerShape(14.dp)
                                    )
                                    Row(
                                    modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                                    horizontalArrangement = Arrangement.spacedBy(6.dp)
                                    ) {
                                    listOf("All", "Active", "Completed", "Failed", "Paused").forEach { filter ->
                                    FilterChip(
                                    selected = selectedFilter == filter,
                                    onClick = {
                                    selectedFilter = filter
                                    preferences.edit().putString("history_filter", filter).apply()
                                    },
                                    label = { Text(filter) }
                                    )
                                    }
                                    }
                                    Row(
                                    modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                                    horizontalArrangement = Arrangement.spacedBy(6.dp)
                                    ) {
                                    listOf("Newest", "Name", "Largest").forEach { sort ->
                                    FilterChip(
                                    selected = selectedSort == sort,
                                    onClick = {
                                    selectedSort = sort
                                    preferences.edit().putString("history_sort", sort).apply()
                                    },
                                    label = { Text(sort) }
                                    )
                                    }
                                    }
                                        if (visibleDownloads.isEmpty() && visibleEngineTransfers.isEmpty()) {
                                        Card(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(18.dp), colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceVariant)) {
                                        Column(modifier = Modifier.fillMaxWidth().padding(20.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                        Text(if (downloads.isEmpty() && engineTransfers.isEmpty()) "Your download space is ready" else "No matching downloads", style = MaterialTheme.typography.titleMedium)
                                        Text(if (downloads.isEmpty() && engineTransfers.isEmpty()) "Paste a direct HTTP or HTTPS link above to start your first download." else "Try another search term or switch the selected history filter.", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                        }
                                        }
                                    }
                                    }
                                }
                            }
                            items(
                                items = visibleDownloads,
                                key = { "download-${it.id}" },
                                contentType = { "download-history" }
                            ) { item ->
                                Card(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(18.dp), colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface)) {
                                Column(
                                modifier = Modifier.fillMaxWidth().padding(16.dp),
                                verticalArrangement = Arrangement.spacedBy(9.dp)
                                ) {
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                androidx.compose.material3.Checkbox(
                                    checked = "s:${item.id}" in selectedDownloadKeys,
                                    onCheckedChange = { checked ->
                                        val key = "s:${item.id}"
                                        if (checked) { if (key !in selectedDownloadKeys) selectedDownloadKeys.add(key) } else selectedDownloadKeys.remove(key)
                                    }
                                )
                                Text(
                                item.fileName,
                                style = MaterialTheme.typography.titleSmall,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis
                                )
                                }
                                StatusBadge(item.status)
                                if (!item.failureReason.isNullOrBlank()) {
                                Text(item.failureReason, style = MaterialTheme.typography.bodySmall)
                                }
                                if (item.totalBytes > 0) {
                                LinearProgressIndicator(
                                progress = { item.progress / 100f },
                                modifier = Modifier.fillMaxWidth()
                                )
                                Text(
                                "${item.progress}% • ${formatBytes(item.downloadedBytes)} / ${formatBytes(item.totalBytes)}",
                                style = MaterialTheme.typography.bodySmall
                                )
                                } else if (item.status == "Downloading") {
                                LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                                }
                                Row(
                                modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                                horizontalArrangement = Arrangement.spacedBy(8.dp)
                                ) {
                                androidx.compose.material3.OutlinedButton(onClick = {
                                    detailsText = "File: ${item.fileName}\nStatus: ${item.status}\nURL: ${item.sourceUrl}\nDownloaded: ${formatBytes(item.downloadedBytes)}\nTotal: ${if (item.totalBytes > 0) formatBytes(item.totalBytes) else "Unknown"}\nProgress: ${item.progress}%\nFailure: ${item.failureReason ?: "None"}\nDownload ID: ${item.id}"
                                }) { Text("Details") }
                                if (item.status == "Failed" && item.sourceUrl.isNotBlank()) {
                                androidx.compose.material3.FilledTonalButton(onClick = {
                                message = enqueueDownload(item.sourceUrl)
                                refreshDownloads()
                                }) { Text("Retry") }
                                }
                                if (item.canOpen) {
                                Button(onClick = { openDownload(item.id) }) {
                                Text("Open")
                                }
                                androidx.compose.material3.FilledTonalButton(onClick = { shareDownload(item.id) }) {
                                Text("Share")
                                }
                                }
                                if (item.status == "Failed" || item.canOpen) {
                                androidx.compose.material3.OutlinedButton(onClick = { deleteTarget = item }) {
                                Text(if (item.canOpen) "Delete" else "Remove")
                                }
                                }
                                if (item.status == "Waiting" ||
                                item.status == "Downloading" ||
                                item.status == "Paused"
                                ) {
                                androidx.compose.material3.FilledTonalButton(onClick = {
                                cancelDownload(item.id)
                                refreshDownloads()
                                }) {
                                Text("Cancel")
                                }
                                }
                                }
                                }
                                }
                            }
                        }
                        engineDeleteTarget?.let { transfer ->
                        AlertDialog(
                        onDismissRequest = { engineDeleteTarget = null },
                        title = { Text("Remove Prism Engine download?") },
                        text = { Text("This deletes ${transfer.fileName} and its saved history record from this device.") },
                        confirmButton = {
                        Button(onClick = {
                        deleteEngineTransfer(transfer)
                        engineDeleteTarget = null
                        }) { Text("Delete") }
                        },
                        dismissButton = {
                        Button(onClick = { engineDeleteTarget = null }) { Text("Keep") }
                        }
                        )
                        }
                        deleteTarget?.let { item ->
                        AlertDialog(
                        onDismissRequest = { deleteTarget = null },
                        title = { Text("Delete downloaded file?") },
                        text = { Text("This removes ${item.fileName} and its download record from this device.") },
                        confirmButton = {
                        Button(onClick = {
                        removeDownload(item.id)
                        deleteTarget = null
                        refreshDownloads()
                        }) { Text("Delete") }
                        },
                        dismissButton = {
                        Button(onClick = { deleteTarget = null }) { Text("Keep") }
                        }
                        )
                        }
                        if (showBulkDeleteConfirm) {
                            AlertDialog(
                                onDismissRequest = { showBulkDeleteConfirm = false },
                                title = { Text("Delete selected downloads?") },
                                text = { Text("Selected files and history records will be removed. Active Prism Engine transfers will be cancelled and kept in history.") },
                                confirmButton = {
                                    Button(onClick = {
                                        showBulkDeleteConfirm = false
                                        bulkDelete(selectedDownloadKeys.toList())
                                        selectedDownloadKeys.clear()
                                    }) { Text("Delete") }
                                },
                                dismissButton = { androidx.compose.material3.TextButton(onClick = { showBulkDeleteConfirm = false }) { Text("Cancel") } }
                            )
                        }
                        detailsText?.let { detail ->
                            AlertDialog(
                                onDismissRequest = { detailsText = null },
                                title = { Text("Download details") },
                                text = { Text(detail) },
                                confirmButton = { Button(onClick = { detailsText = null }) { Text("Close") } }
                            )
                        }
                        renameTarget?.let { transfer ->
                            AlertDialog(
                                onDismissRequest = { renameTarget = null },
                                title = { Text("Rename downloaded file") },
                                text = {
                                    OutlinedTextField(value = renameValue, onValueChange = { renameValue = it }, label = { Text("File name") }, singleLine = true)
                                },
                                confirmButton = {
                                    Button(onClick = {
                                        renameEngineTransfer(transfer, renameValue)
                                        renameTarget = null
                                    }, enabled = renameValue.isNotBlank()) { Text("Save") }
                                },
                                dismissButton = { androidx.compose.material3.TextButton(onClick = { renameTarget = null }) { Text("Cancel") } }
                            )
                        }
                        if (showClearCompleted) {
                        AlertDialog(
                        onDismissRequest = { showClearCompleted = false },
                        title = { Text("Clear completed downloads?") },
                        text = { Text("Completed download files and their history records will be deleted. Active and failed downloads will be kept.") },
                        confirmButton = {
                        Button(onClick = {
                        showClearCompleted = false
                        clearCompletedDownloads()
                        }) { Text("Clear") }
                        },
                        dismissButton = {
                        Button(onClick = { showClearCompleted = false }) { Text("Cancel") }
                        }
                        )
                        }
                    }
                }
            }
        }
    }


@Composable
private fun StatusBadge(status: String) {
    val container = when (status.lowercase()) {
        "completed" -> MaterialTheme.colorScheme.tertiaryContainer
        "failed", "cancelled" -> MaterialTheme.colorScheme.errorContainer
        "downloading", "active" -> MaterialTheme.colorScheme.primaryContainer
        "paused" -> MaterialTheme.colorScheme.tertiaryContainer
        "waiting", "queued" -> MaterialTheme.colorScheme.secondaryContainer
        else -> MaterialTheme.colorScheme.surfaceVariant
    }
    val content = when (status.lowercase()) {
        "completed" -> MaterialTheme.colorScheme.onTertiaryContainer
        "failed", "cancelled" -> MaterialTheme.colorScheme.onErrorContainer
        "downloading", "active" -> MaterialTheme.colorScheme.onPrimaryContainer
        "paused" -> MaterialTheme.colorScheme.onTertiaryContainer
        "waiting", "queued" -> MaterialTheme.colorScheme.onSecondaryContainer
        else -> MaterialTheme.colorScheme.onSurfaceVariant
    }
    Surface(color = container, contentColor = content, shape = RoundedCornerShape(50)) {
        Text(status, modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp), style = MaterialTheme.typography.labelMedium)
    }
}

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        acceptIncomingIntent(intent)
    }

    private fun acceptIncomingIntent(intent: Intent?) {
        if (intent == null) return
        val sharedText = intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString().orEmpty()
        val candidate = intent.dataString ?: Regex("https?://\\S+", RegexOption.IGNORE_CASE)
            .find(sharedText)?.value
        val cleaned = candidate?.trim()?.trimEnd('.', ',', ')', ']', '}')
        val parsed = runCatching { Uri.parse(cleaned) }.getOrNull()
        if (parsed != null && parsed.scheme in setOf("http", "https") && !parsed.host.isNullOrBlank()) {
            incomingUrl = parsed.toString()
        } else if (intent.action == Intent.ACTION_SEND || intent.action == Intent.ACTION_VIEW) {
            message = "No valid HTTP or HTTPS link was found in the shared content."
        }
    }

    override fun onResume() {
        super.onResume()
        updateNotificationDeliveryState()
        loadDownloadMetadata()
        // The Activity is foreground here, so it can safely ask the foreground
        // service to reconcile persisted queue state after process death or force-stop.
        PrismDownloadService.recover(this)
        refreshEngineTransfers()
        handler.removeCallbacks(refreshTask)
        refreshTask.run()
    }

    override fun onPause() {
        handler.removeCallbacks(refreshTask)
        super.onPause()
    }

    private fun startEngineDownload(rawUrl: String): String {
        val validatedUrl = validateDownloadUrl(rawUrl)
            ?: return "Enter a valid HTTP or HTTPS URL."
        val activeUrls = downloads
            .filter { it.status in setOf("Waiting", "Downloading", "Paused") }
            .map { it.sourceUrl } + engineTransfers
            .filter {
                it.state in setOf(
                    PrismDownloadService.STATE_QUEUED,
                    PrismDownloadService.STATE_DOWNLOADING,
                    PrismDownloadService.STATE_PAUSED
                )
            }
            .map { it.sourceUrl }
        if (isDuplicateActiveDownload(validatedUrl, activeUrls)) {
            return "This URL is already active in download history."
        }
        return DownloadNameAllocationLock.withLock {
            var pendingReservation: String? = null
            runCatching {
                val suggestedName = sanitizeDownloadFileName(URLUtil.guessFileName(validatedUrl, null, null))
                val fileName = uniqueDownloadName(suggestedName)
                DownloadNameAllocationLock.reserve(fileName)
                pendingReservation = fileName
                val id = DownloadTransferIds.next()
                PrismDownloadService.start(this, id, validatedUrl, fileName)
                pendingReservation = null
                "Prism engine started (ID $id): $fileName"
            }.getOrElse { error ->
                pendingReservation?.let { DownloadNameAllocationLock.release(it) }
                "Could not start Prism engine: ${error.localizedMessage ?: "unknown error"}"
            }
        }
    }

    private fun refreshEngineTransfers() {
        // The one-second UI refresh can otherwise queue multiple Room reads when
        // the database is busy. Keep at most one refresh in flight.
        if (engineRefreshJob?.isActive == true) return
        engineRefreshJob = lifecycleScope.launch {
            try {
                runCatching {
                    val dao = database.engineTransferDao()
                    val records = dao.getAll()
                    // Keep queued work intact while the foreground service starts.
                    // The service, not a UI refresh, owns queue recovery.
                    records
                }.onSuccess { records ->
                    engineTransfers.clear()
                    engineTransfers.addAll(records)
                    DownloadNameAllocationLock.releaseAll(records.map { it.fileName })
                }
            } finally {
                engineRefreshJob = null
            }
        }
    }

    private fun resumeEngineTransfer(transfer: EngineTransfer) {
        runCatching {
            PrismDownloadService.start(this, transfer.id, transfer.sourceUrl, transfer.fileName)
            message = "Resuming saved partial download."
        }.onFailure {
            message = "Could not resume download."
        }
        refreshEngineTransfers()
    }

    private fun renameEngineTransfer(transfer: EngineTransfer, requestedName: String) {
        val safeName = sanitizeDownloadFileName(requestedName)
        if (safeName.isBlank() || safeName != requestedName.trim()) {
            message = "Enter a valid file name without path separators."
            return
        }
        lifecycleScope.launch {
            runCatching {
                val oldFile = File(transfer.destinationPath)
                val newFile = File(oldFile.parentFile ?: error("Download folder is unavailable."), safeName)
                check(!newFile.exists()) { "A file with that name already exists." }
                check(oldFile.isFile) { "The completed file is missing." }
                check(oldFile.renameTo(newFile)) { "Could not rename the downloaded file." }
                val changed = database.engineTransferDao().renameCompleted(transfer.id, safeName, newFile.absolutePath)
                if (changed != 1) {
                    newFile.renameTo(oldFile)
                    error("The download is no longer eligible for renaming.")
                }
            }.onSuccess {
                message = "Download renamed to $safeName."
                refreshEngineTransfers()
            }.onFailure { error ->
                message = "Could not rename download: ${error.localizedMessage ?: "unknown error"}"
            }
        }
    }

    private fun bulkRetry(keys: List<String>) {
        val selected = keys.toSet()
        val system = downloads.filter { "s:${it.id}" in selected && it.status == "Failed" && it.sourceUrl.isNotBlank() }
        val engine = engineTransfers.filter { "e:${it.id}" in selected && it.state == PrismDownloadService.STATE_FAILED }
        system.forEach { enqueueDownload(it.sourceUrl) }
        engine.forEach { startEngineDownload(it.sourceUrl) }
        message = "Retried ${system.size + engine.size} failed download(s)."
        refreshDownloads()
        refreshEngineTransfers()
    }

    private fun bulkDelete(keys: List<String>) {
        val selected = keys.toSet()
        val systemIds = downloads.filter { "s:${it.id}" in selected }.map { it.id }
        val engineItems = engineTransfers.filter { "e:${it.id}" in selected }
        val activeEngine = engineItems.filter {
            it.state == PrismDownloadService.STATE_QUEUED ||
                it.state == PrismDownloadService.STATE_DOWNLOADING ||
                it.state == PrismDownloadService.STATE_PAUSED
        }
        activeEngine.forEach { PrismDownloadService.cancel(this, it.id) }
        val removableEngine = engineItems - activeEngine.toSet()
        lifecycleScope.launch {
            var removed = 0
            var failed = 0
            withContext(Dispatchers.IO) {
                val manager = getSystemService(Context.DOWNLOAD_SERVICE) as DownloadManager
                if (systemIds.isNotEmpty()) removed += manager.remove(*systemIds.toLongArray())
                val dao = database.engineTransferDao()
                removableEngine.forEach { transfer ->
                    val file = File(transfer.destinationPath)
                    if (!file.exists() || file.delete()) {
                        dao.deleteById(transfer.id)
                        removed++
                    } else failed++
                }
            }
            systemIds.forEach { forgetDownloadMetadata(it) }
            message = buildString {
                append("Deleted $removed selected download(s).")
                if (activeEngine.isNotEmpty()) append(" Cancelled ${activeEngine.size} active Prism Engine transfer(s); their records were kept.")
                if (failed > 0) append(" $failed file(s) could not be deleted; records were kept.")
            }
            refreshDownloads()
            refreshEngineTransfers()
        }
    }

    private fun deleteEngineTransfer(transfer: EngineTransfer) {
        lifecycleScope.launch {
            runCatching {
                val file = File(transfer.destinationPath)
                check(!file.exists() || file.delete()) {
                    "The downloaded file could not be deleted; its history record was kept."
                }
                database.engineTransferDao().deleteById(transfer.id)
            }.onSuccess {
                message = "Prism Engine download and history record deleted."
                refreshEngineTransfers()
            }.onFailure { error ->
                message = "Could not delete Prism Engine download: ${error.localizedMessage ?: "unknown error"}"
            }
        }
    }

    private fun openEngineTransfer(transfer: EngineTransfer) {
        runCatching {
            val file = File(transfer.destinationPath)
            check(file.isFile) { "The downloaded file is not available." }
            val uri = FileProvider.getUriForFile(this, "$packageName.fileprovider", file)
            val mimeType = MimeTypeMap.getSingleton()
                .getMimeTypeFromExtension(file.extension.lowercase()) ?: "*/*"
            startActivity(Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, mimeType)
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            })
        }.onFailure { error ->
            message = "Could not open file: ${error.localizedMessage ?: "unknown error"}"
        }
    }

    private fun enqueueDownload(rawUrl: String): String {
        val validatedUrl = validateDownloadUrl(rawUrl)
            ?: return "Enter a valid HTTP or HTTPS URL."
        val uri = Uri.parse(validatedUrl)
        val activeUrls = downloads
            .filter { it.status in setOf("Waiting", "Downloading", "Paused") }
            .map { it.sourceUrl } + engineTransfers
            .filter {
                it.state in setOf(
                    PrismDownloadService.STATE_QUEUED,
                    PrismDownloadService.STATE_DOWNLOADING,
                    PrismDownloadService.STATE_PAUSED
                )
            }
            .map { it.sourceUrl }
        if (isDuplicateActiveDownload(validatedUrl, activeUrls)) {
            return "This URL is already active in download history."
        }
        return DownloadNameAllocationLock.withLock {
            var pendingReservation: String? = null
            runCatching {
            val suggestedName = sanitizeDownloadFileName(
                URLUtil.guessFileName(uri.toString(), null, null)
            )
            val fileName = uniqueDownloadName(suggestedName)
            DownloadNameAllocationLock.reserve(fileName)
            pendingReservation = fileName
            val request = DownloadManager.Request(uri)
                .setTitle(fileName)
                .setDescription("Downloading with Prism")
                .setNotificationVisibility(
                    DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED
                )
                .setAllowedOverMetered(
                    !getSharedPreferences("prism_download_preferences", Context.MODE_PRIVATE)
                        .getBoolean("wifi_only_download_manager", false)
                )
                .setAllowedOverRoaming(false)
                .setDestinationInExternalFilesDir(
                    this,
                    android.os.Environment.DIRECTORY_DOWNLOADS,
                    listOfNotNull(
                        sanitizeDownloadSubfolder(
                            getSharedPreferences("prism_download_preferences", Context.MODE_PRIVATE)
                                .getString("download_subfolder", "").orEmpty()
                        )?.takeIf { it.isNotBlank() },
                        fileName
                    ).joinToString("/")
                )
            val manager = getSystemService(Context.DOWNLOAD_SERVICE) as DownloadManager
            val id = manager.enqueue(request)
            lifecycleScope.launch {
                val metadata = DownloadMetadata(
                    downloadId = id,
                    sourceUrl = uri.toString(),
                    fileName = fileName,
                    createdAtEpochMs = System.currentTimeMillis()
                )
                database.downloadMetadataDao().upsert(metadata)
                metadataById[id] = metadata
                DownloadNameAllocationLock.release(fileName)
            }
            "Download added (ID $id): $fileName"
            }.getOrElse { error ->
                pendingReservation?.let { DownloadNameAllocationLock.release(it) }
                "Could not start download: ${error.localizedMessage ?: "unknown error"}"
            }
        }
    }

    private fun uniqueDownloadName(suggestedName: String): String {
        val root = getExternalFilesDir(android.os.Environment.DIRECTORY_DOWNLOADS)
            ?: error("App download storage is unavailable.")
        val folder = sanitizeDownloadSubfolder(
            getSharedPreferences("prism_download_preferences", Context.MODE_PRIVATE)
                .getString("download_subfolder", "").orEmpty()
        ) ?: error("Invalid download folder.")
        val directory = if (folder.isBlank()) root else File(root, folder).apply {
            if (!exists() && !mkdirs()) error("Could not create download folder.")
        }
        val activeSystemNames = downloads
            .filter { it.status in setOf("Waiting", "Downloading", "Paused") }
            .map { it.fileName } + metadataById.values.map { it.fileName }
        val activeEngineNames = engineTransfers
            .filter {
                it.state in setOf(
                    PrismDownloadService.STATE_QUEUED,
                    PrismDownloadService.STATE_DOWNLOADING,
                    PrismDownloadService.STATE_PAUSED
                )
            }
            .map { it.fileName }
        val activeNames = (activeSystemNames + activeEngineNames + engineTransfers.map { it.fileName }).toSet()
        return uniqueDownloadFileName(suggestedName) { candidate ->
            File(directory, candidate).exists() ||
                File(directory, "$candidate.part").exists() ||
                DownloadNameAllocationLock.isReserved(candidate) ||
                activeNames.any { it.equals(candidate, ignoreCase = true) }
        }
    }

    private fun loadDownloadMetadata() {
        lifecycleScope.launch {
            runCatching { database.downloadMetadataDao().getAll() }
                .onSuccess { records ->
                    metadataById.clear()
                    records.forEach { metadataById[it.downloadId] = it }
                    DownloadNameAllocationLock.releaseAll(records.map { it.fileName })
                }
                .onFailure { error ->
                    message = "Could not load download history metadata: " +
                        (error.localizedMessage ?: "unknown error")
                }
        }
    }

    private fun forgetDownloadMetadata(id: Long) {
        lifecycleScope.launch {
            runCatching { database.downloadMetadataDao().deleteById(id) }
                .onSuccess { metadataById.remove(id) }
                .onFailure { error ->
                    message = "Could not update download history: " +
                        (error.localizedMessage ?: "unknown error")
                }
        }
    }

    private fun refreshDownloads() {
        // DownloadManager queries and cursor iteration can involve binder and disk I/O.
        // Keep that work off the main thread so periodic refreshes do not block scrolling.
        // Coalesce timer/manual refresh requests instead of queueing stale snapshots.
        if (downloadsRefreshJob?.isActive == true) return
        val metadataSnapshot = metadataById.toMap()
        downloadsRefreshJob = lifecycleScope.launch {
            try {
                val result = withContext(Dispatchers.IO) {
                    runCatching {
                        val manager = getSystemService(Context.DOWNLOAD_SERVICE) as DownloadManager
                        val cursor = manager.query(DownloadManager.Query())
                        val latest = mutableListOf<DownloadItem>()
                        cursor.use {
                            val idColumn = it.getColumnIndexOrThrow(DownloadManager.COLUMN_ID)
                            val titleColumn = it.getColumnIndexOrThrow(DownloadManager.COLUMN_TITLE)
                            val statusColumn = it.getColumnIndexOrThrow(DownloadManager.COLUMN_STATUS)
                            val downloadedColumn = it.getColumnIndexOrThrow(
                                DownloadManager.COLUMN_BYTES_DOWNLOADED_SO_FAR
                            )
                            val totalColumn = it.getColumnIndexOrThrow(
                                DownloadManager.COLUMN_TOTAL_SIZE_BYTES
                            )
                            val uriColumn = it.getColumnIndexOrThrow(DownloadManager.COLUMN_URI)
                            val reasonColumn = it.getColumnIndexOrThrow(DownloadManager.COLUMN_REASON)
                            while (it.moveToNext()) {
                                val id = it.getLong(idColumn)
                                val statusCode = it.getInt(statusColumn)
                                val status = when (statusCode) {
                                    DownloadManager.STATUS_PENDING -> "Waiting"
                                    DownloadManager.STATUS_RUNNING -> "Downloading"
                                    DownloadManager.STATUS_PAUSED -> "Paused"
                                    DownloadManager.STATUS_SUCCESSFUL -> "Completed"
                                    DownloadManager.STATUS_FAILED -> "Failed"
                                    else -> "Unknown"
                                }
                                latest += DownloadItem(
                                    id = id,
                                    fileName = metadataSnapshot[id]?.fileName ?: (it.getString(titleColumn) ?: "Download"),
                                    status = status,
                                    downloadedBytes = it.getLong(downloadedColumn),
                                    totalBytes = it.getLong(totalColumn),
                                    canOpen = statusCode == DownloadManager.STATUS_SUCCESSFUL,
                                    sourceUrl = metadataSnapshot[id]?.sourceUrl
                                        ?: it.getString(uriColumn).orEmpty(),
                                    failureReason = if (statusCode == DownloadManager.STATUS_FAILED) {
                                        describeFailure(it.getInt(reasonColumn))
                                    } else null
                                )
                            }
                        }
                        latest.sortedByDescending { it.id }
                    }
                }
                result.onSuccess { latest ->
                    downloads.clear()
                    downloads.addAll(latest)
                    refreshEngineTransfers()
                }.onFailure { error ->
                    message = "Could not refresh downloads: ${error.localizedMessage ?: "unknown error"}"
                }
            } finally {
                downloadsRefreshJob = null
            }
        }
    }

    private fun updateNotificationDeliveryState() {
        val permissionGranted = Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
            ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED
        val appNotificationsEnabled = NotificationManagerCompat.from(this).areNotificationsEnabled()
        val manager = getSystemService(Context.NOTIFICATION_SERVICE) as android.app.NotificationManager
        val progressChannelEnabled = manager.getNotificationChannel("prism_downloads")?.importance
            ?.let { it != android.app.NotificationManager.IMPORTANCE_NONE } ?: true
        val resultsChannelEnabled = manager.getNotificationChannel("prism_download_results")?.importance
            ?.let { it != android.app.NotificationManager.IMPORTANCE_NONE } ?: true
        val status = NotificationPermissionPolicy.status(
            Build.VERSION.SDK_INT,
            permissionGranted,
            appNotificationsEnabled,
            progressChannelEnabled,
            resultsChannelEnabled
        )
        notificationStatusMessage = status.message
        notificationActionLabel = status.actionLabel
    }

    private fun maybePromptForNotificationPermissionAfterDownload() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return
        val granted = ContextCompat.checkSelfPermission(
            this,
            Manifest.permission.POST_NOTIFICATIONS
        ) == PackageManager.PERMISSION_GRANTED
        val preferences = getSharedPreferences("prism_download_preferences", Context.MODE_PRIVATE)
        if (NotificationPermissionPolicy.shouldPromptAfterDownload(
                Build.VERSION.SDK_INT,
                granted,
                preferences.getBoolean("notification_permission_requested", false),
                preferences.getBoolean("notification_permission_prompt_dismissed", false)
            )
        ) {
            showNotificationPermissionRationale()
        }
    }

    private fun handleNotificationPermissionAction() {
        val granted = Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
            ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED
        if (granted) {
            openNotificationSettings()
            return
        }
        val requested = getSharedPreferences("prism_download_preferences", Context.MODE_PRIVATE)
            .getBoolean("notification_permission_requested", false)
        if (!requested || shouldShowRequestPermissionRationale(Manifest.permission.POST_NOTIFICATIONS)) {
            showNotificationPermissionRationale()
        } else {
            openNotificationSettings()
        }
    }

    private fun showNotificationPermissionRationale() {
        android.app.AlertDialog.Builder(this)
            .setTitle("Enable download notifications?")
            .setMessage(
                "Prism uses notifications to show download progress and provide Pause, Resume and Cancel controls. " +
                    "Downloads continue even if notifications are disabled."
            )
            .setPositiveButton("Continue") { _, _ ->
                getSharedPreferences("prism_download_preferences", Context.MODE_PRIVATE)
                    .edit()
                    .putBoolean("notification_permission_requested", true)
                    .apply()
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
                }
            }
            .setNegativeButton("Not now") { _, _ ->
                getSharedPreferences("prism_download_preferences", Context.MODE_PRIVATE)
                    .edit()
                    .putBoolean("notification_permission_prompt_dismissed", true)
                    .apply()
            }
            .show()
    }

    private fun openNotificationSettings() {
        runCatching {
            startActivity(
                Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(
                    Settings.EXTRA_APP_PACKAGE,
                    packageName
                )
            )
        }.onFailure {
            runCatching {
                startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS).apply {
                    data = Uri.parse("package:$packageName")
                })
            }.onFailure { error ->
                message = "Could not open notification settings: ${error.localizedMessage ?: "unknown error"}"
            }
        }
    }

    private fun describeFailure(reason: Int): String = when (reason) {
        DownloadManager.ERROR_CANNOT_RESUME -> "The server or connection could not resume this download."
        DownloadManager.ERROR_DEVICE_NOT_FOUND -> "The destination storage is unavailable."
        DownloadManager.ERROR_FILE_ALREADY_EXISTS -> "A file with this name already exists."
        DownloadManager.ERROR_FILE_ERROR -> "A storage error interrupted the download."
        DownloadManager.ERROR_HTTP_DATA_ERROR -> "A network data error interrupted the download."
        DownloadManager.ERROR_INSUFFICIENT_SPACE -> "Not enough free storage space."
        DownloadManager.ERROR_TOO_MANY_REDIRECTS -> "The link redirected too many times."
        DownloadManager.ERROR_UNHANDLED_HTTP_CODE -> "The server returned an unsupported HTTP response."
        DownloadManager.ERROR_UNKNOWN -> "An unknown error interrupted the download."
        else -> if (reason >= 400 && reason < 600) {
            "Server returned HTTP $reason."
        } else {
            "Download failed (reason $reason)."
        }
    }

    private fun clearCompletedDownloads() {
        lifecycleScope.launch {
            var removedSystem = 0
            var removedEngine = 0
            var failedEngine = 0
            runCatching {
                // DownloadManager query/cursor operations and file deletion may block.
                // Keep them off the main thread; update Compose state only after returning.
                val actuallyRemoved = withContext(Dispatchers.IO) {
                    val manager = getSystemService(Context.DOWNLOAD_SERVICE) as DownloadManager
                    val cursor = manager.query(
                        DownloadManager.Query().setFilterByStatus(DownloadManager.STATUS_SUCCESSFUL)
                    )
                    val completedIds = mutableSetOf<Long>()
                    cursor.use {
                        val idColumn = it.getColumnIndexOrThrow(DownloadManager.COLUMN_ID)
                        while (it.moveToNext()) completedIds += it.getLong(idColumn)
                    }
                    if (completedIds.isEmpty()) {
                        emptyList()
                    } else {
                        manager.remove(*completedIds.toLongArray())
                        val remainingCursor = manager.query(DownloadManager.Query())
                        val remainingIds = mutableSetOf<Long>()
                        remainingCursor.use {
                            val idColumn = it.getColumnIndexOrThrow(DownloadManager.COLUMN_ID)
                            while (it.moveToNext()) remainingIds += it.getLong(idColumn)
                        }
                        completedIds.filterNot { it in remainingIds }
                    }
                }
                actuallyRemoved.forEach { id ->
                    database.downloadMetadataDao().deleteById(id)
                    metadataById.remove(id)
                }
                removedSystem = actuallyRemoved.size

                val completedEngine = database.engineTransferDao().getAll()
                    .filter { it.state == PrismDownloadService.STATE_COMPLETED }
                completedEngine.forEach { transfer ->
                    val deleted = withContext(Dispatchers.IO) {
                        val file = File(transfer.destinationPath)
                        !file.exists() || file.delete()
                    }
                    if (!deleted) {
                        failedEngine++
                    } else {
                        database.engineTransferDao().deleteById(transfer.id)
                        removedEngine++
                    }
                }
            }.onSuccess {
                message = buildString {
                    append("Cleared $removedSystem system downloads and $removedEngine Prism Engine downloads.")
                    if (failedEngine > 0) append(" $failedEngine engine file(s) could not be deleted; their records were kept.")
                }
                refreshDownloads()
                refreshEngineTransfers()
            }.onFailure { error ->
                message = "Could not finish clearing completed downloads: ${error.localizedMessage ?: "unknown error"}"
                refreshDownloads()
                refreshEngineTransfers()
            }
        }
    }

    private fun cancelDownload(id: Long) {
        runCatching {
            val manager = getSystemService(Context.DOWNLOAD_SERVICE) as DownloadManager
            val removed = manager.remove(id)
            if (removed > 0) forgetDownloadMetadata(id)
            message = if (removed > 0) {
                "Download cancelled."
            } else {
                "Download is no longer active."
            }
        }.onFailure { error ->
            message = "Could not cancel download: ${error.localizedMessage ?: "unknown error"}"
        }
    }

    private fun openDownload(id: Long) {
        runCatching {
            val manager = getSystemService(Context.DOWNLOAD_SERVICE) as DownloadManager
            val uri = manager.getUriForDownloadedFile(id)
                ?: error("The downloaded file is not available.")
            val mimeType = manager.getMimeTypeForDownloadedFile(id)
                ?: MimeTypeMap.getSingleton().getMimeTypeFromExtension(
                    MimeTypeMap.getFileExtensionFromUrl(uri.toString())
                )
                ?: "*/*"
            val intent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, mimeType)
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            startActivity(intent)
        }.onFailure { error ->
            message = if (error is android.content.ActivityNotFoundException) {
                "No app is installed to open this file."
            } else {
                "Could not open file: ${error.localizedMessage ?: "unknown error"}"
            }
        }
    }

    private fun removeDownload(id: Long) {
        runCatching {
            val manager = getSystemService(Context.DOWNLOAD_SERVICE) as DownloadManager
            val removed = manager.remove(id)
            if (removed > 0) forgetDownloadMetadata(id)
            message = if (removed > 0) {
                "Downloaded file and record deleted."
            } else {
                "Download record was already removed."
            }
        }.onFailure { error ->
            message = "Could not delete download: " + (error.localizedMessage ?: "unknown error")
        }
    }

    private fun shareDownload(id: Long) {
        runCatching {
            val manager = getSystemService(Context.DOWNLOAD_SERVICE) as DownloadManager
            val uri = manager.getUriForDownloadedFile(id)
                ?: error("The downloaded file is not available.")
            val mimeType = manager.getMimeTypeForDownloadedFile(id) ?: "*/*"
            val sendIntent = Intent(Intent.ACTION_SEND).apply {
                type = mimeType
                putExtra(Intent.EXTRA_STREAM, uri)
                clipData = ClipData.newUri(contentResolver, "Prism download", uri)
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            startActivity(Intent.createChooser(sendIntent, "Share download"))
        }.onFailure { error ->
            message = "Could not share file: " + (error.localizedMessage ?: "unknown error")
        }
    }

    private fun formatBytes(bytes: Long): String {
        if (bytes < 1024) return "$bytes B"
        val units = listOf("KB", "MB", "GB", "TB")
        var value = bytes.toDouble()
        var unit = -1
        do {
            value /= 1024.0
            unit++
        } while (value >= 1024 && unit < units.lastIndex)
        return "%.1f %s".format(value, units[unit])
    }

    companion object {
        private const val REFRESH_INTERVAL_MS = 1_000L
    }
}
