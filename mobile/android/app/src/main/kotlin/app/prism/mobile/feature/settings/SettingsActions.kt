package app.prism.mobile.feature.settings

import android.annotation.SuppressLint
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.PowerManager
import android.provider.DocumentsContract
import android.provider.Settings
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.ManagedActivityResultLauncher
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Column
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import app.prism.mobile.LocalApp
import app.prism.mobile.PrismApp
import app.prism.mobile.components.ConfirmDialog
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.Spinner
import app.prism.mobile.components.Text
import app.prism.mobile.core.Folders
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.PrismException
import app.prism.mobile.core.ffi.TubeExport
import app.prism.mobile.feature.onboarding.WelcomeMemory
import app.prism.mobile.feature.tube.clearWatched
import app.prism.mobile.format.Tone
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.theme.Prism
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/** The actions of the schema this app does; a test holds them against the schema. */
internal val ACTIONS = setOf(
    "batteryExemption", "clearBrowsing", "clearWatchHistory", "clearSearchHistory", "importTube", "exportTube",
    "exportList", "importList", "exportSettings", "importSettings", "welcome",
)

/** What runs now, by the action: it goes on when its screen closes and doesn't start twice. */
private val running = mutableStateMapOf<String, Boolean>()

private val UNREADABLE = tk("The file can't be read. It may be damaged.")
private val UNSAVED = tk("The file couldn't be saved.")
private val LARGE = tk("The file is too big.")

private fun refuse(key: String, why: String? = null): Nothing = throw PrismException.Failed(Problem.plain(key), why, Fix.NONE)

/** Work of an action in the app's scope, with a word at its end. */
private fun PrismApp.work(id: String, block: suspend () -> Unit) {
    if (running[id] == true) return
    running[id] = true
    scope.launch {
        try {
            block()
        } catch (e: IOException) {
            android.util.Log.w("Prism", "$id: ${e.message}")
            messages.problem(Problem(Problem.plain(UNSAVED), Fix.NONE, e.message))
        } catch (e: Exception) {
            messages.problem(Problem.of(e).copy(fix = Fix.NONE))
        } finally {
            running -= id
        }
    }
}

internal suspend fun Context.readText(from: Uri, most: Long = 64L shl 20): String = withContext(Dispatchers.IO) {
    val out = ByteArrayOutputStream()
    try {
        (contentResolver.openInputStream(from) ?: throw IOException("gone")).use { input ->
            val buf = ByteArray(1 shl 16)
            while (true) {
                val n = input.read(buf)
                if (n < 0) break
                if (out.size() + n > most) refuse(LARGE)
                out.write(buf, 0, n)
            }
        }
    } catch (e: IOException) {
        refuse(UNREADABLE, e.message)
    }
    out.toString("UTF-8")
}

/** Writes a new document; a half written one doesn't stay. */
internal suspend fun Context.writeInto(to: Uri, write: suspend (java.io.OutputStream) -> Unit) = withContext(Dispatchers.IO) {
    try {
        (contentResolver.openOutputStream(to, "wt") ?: throw IOException("no place")).use { write(it) }
    } catch (e: Exception) {
        runCatching { DocumentsContract.deleteDocument(contentResolver, to) }
        throw e
    }
}

internal fun fileDate(now: Long = System.currentTimeMillis()): String = SimpleDateFormat("yyyy-MM-dd", Locale.ROOT).format(Date(now))

/** Opens the launcher; a device without the system's file picker says so. */
internal fun <I> PrismApp.launch(l: ManagedActivityResultLauncher<I, *>, input: I) = try {
    l.launch(input)
} catch (e: RuntimeException) {
    if (e !is ActivityNotFoundException && e !is SecurityException) throw e
    messages.problem(Problem(Problem.plain(NO_PICKER), Fix.NONE))
}

private val NO_PICKER = tk("This device has no app for choosing files.")

@Stable
internal class SettingsActions(private val act: (String) -> Unit) {
    fun run(id: String) = act(id)
    fun busy(id: String): Boolean = running[id] == true
}

/** Everything the actions need to stand by: pickers of the system and questions. */
@Composable
internal fun rememberActions(): SettingsActions {
    val app = LocalApp.current
    val nav = LocalNav.current
    val context = LocalContext.current
    var asking by rememberSaveable { mutableStateOf<String?>(null) }
    // Which export the picked place is for; the picker may outlive this screen.
    var exporting by rememberSaveable { mutableStateOf("") }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { to -> if (to != null) app.export(exporting, to) }
    val saveOpml = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("text/x-opml")) { to -> if (to != null) app.export("exportTube.opml", to) }
    var importing by rememberSaveable { mutableStateOf("") }
    val open = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { from -> if (from != null) app.import(importing, from) }

    fun export(id: String, name: String) {
        exporting = id
        app.launch(save, "$name-${fileDate()}.json")
    }

    fun import(id: String) {
        importing = id
        // JSON, CSV, ZIP, OPML: the system often doesn't know them, so anything can be picked.
        app.launch(open, arrayOf("*/*"))
    }
    when (asking) {
        "exportTube" -> ExportTube({ asking = null }) { opml ->
            asking = null
            if (opml) app.launch(saveOpml, "prism-tube-${fileDate()}.opml") else export("exportTube.json", "prism-tube")
        }
    }
    return remember(app, nav, context) {
        SettingsActions { id ->
            when (id) {
                "batteryExemption" -> context.askForBattery()
                "clearBrowsing" -> nav.open("browser.clear")
                "clearWatchHistory" -> app.clearWatched()
                "clearSearchHistory" -> app.later.run("tube.searches", t("The search history is empty now")) { app.core.told { it.tubeClearSearches() } }
                "exportTube" -> asking = id
                "importTube", "importList", "importSettings" -> import(id)
                "exportList" -> export(id, "prism-downloads")
                "exportSettings" -> export(id, "prism-settings")
                "welcome" -> {
                    WelcomeMemory(app).again()
                    nav.open("welcome")
                }
                else -> error("nothing does $id")
            }
        }
    }
}

private fun PrismApp.export(id: String, to: Uri) = work(id.substringBefore('.')) {
    when (id) {
        "exportList" -> core.call { it.exportList() }.let { text -> writeInto(to) { it.write(text.toByteArray()) } }
        "exportSettings" -> core.call { it.exportSettings() }.let { text -> writeInto(to) { it.write(text.toByteArray()) } }
        else -> {
            // The core writes to a path of its own; from there it goes where the user said.
            val part = File(cacheDir, "export-${System.nanoTime()}")
            try {
                core.call { it.tubeExport(if (id == "exportTube.opml") TubeExport.OPML else TubeExport.PRISM, part.path) }
                writeInto(to) { out -> part.inputStream().use { it.copyTo(out) } }
            } finally {
                part.delete()
            }
        }
    }
    messages.toast(t("Exported"))
}

private fun PrismApp.import(id: String, from: Uri) = work(id) {
    when (id) {
        "importList" -> {
            val text = readText(from)
            val count = core.call { it.importList(text) }.toInt()
            if (count == 0) messages.toast(t("Everything in this file is already here."), "info", Tone.Info)
            else messages.toast(t("{count} downloads imported", "count" to count))
        }
        "importSettings" -> {
            val text = readText(from)
            val before = core.call { it.exportSettings() }
            core.call { it.importSettings(text) }
            messages.toast(t("Settings imported"), action = t("Undo")) { work(id) { core.call { it.importSettings(before) } } }
        }
        "importTube" -> {
            val part = File(cacheDir, "import-${System.nanoTime()}" + nameOf(from))
            try {
                withContext(Dispatchers.IO) { (contentResolver.openInputStream(from) ?: refuse(UNREADABLE)).use { i -> part.outputStream().use { i.copyTo(it) } } }
                val r = core.call { it.tubeImport(part.path) }
                val added = buildList {
                    if (r.subscriptionsAdded > 0u) add(t("{count} subscriptions", "count" to r.subscriptionsAdded.toInt()))
                    if (r.playlistsAdded > 0u) add(t("{count} playlists", "count" to r.playlistsAdded.toInt()))
                    if (r.historyAdded > 0u) add(t("{count} watched videos", "count" to r.historyAdded.toInt()))
                }
                if (added.isEmpty()) messages.toast(t("Everything in this file is already here."), "info", Tone.Info)
                else messages.toast(t("Added: {list}", "list" to added.joinToString(", ")) + if (r.lookingUp > 0u) ". " + t("Names and pictures are coming.") else "")
            } finally {
                part.delete()
            }
        }
    }
}

/** The end of the file's name: the core tells CSV, ZIP and JSON apart also by it. */
private fun Context.nameOf(uri: Uri): String {
    var name = ""
    runCatching { contentResolver.query(uri, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) name = it.getString(0).orEmpty() } }
    return name.substringAfterLast('.', "").filter { it.isLetterOrDigit() }.take(8).let { if (it.isEmpty()) "" else ".$it" }
}

@Composable
private fun ExportTube(onDismiss: () -> Unit, onPick: (opml: Boolean) -> Unit) {
    var opml by rememberSaveable { mutableStateOf(false) }
    ConfirmDialog(t("What to export?"), t("Continue"), { onPick(opml) }, onDismiss) {
        Column {
            PickRow(t("Everything"), !opml, detail = t("Subscriptions, playlists and history, for another device with Prism")) { opml = false }
            PickRow(t("Only subscriptions"), opml, detail = t("An OPML file, for feed readers and other apps")) { opml = true }
        }
    }
}

internal fun Context.batteryFree(): Boolean = getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(packageName)

/** The system's question; when there is none, the list where the app can be allowed. */
@SuppressLint("BatteryLife")
internal fun Context.askForBattery() {
    val mine = Uri.parse("package:$packageName")
    val asks = packageManager.getPackageInfo(packageName, PackageManager.GET_PERMISSIONS).requestedPermissions.orEmpty()
        .contains(android.Manifest.permission.REQUEST_IGNORE_BATTERY_OPTIMIZATIONS)
    val ways = buildList {
        if (asks && !batteryFree()) add(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, mine))
        add(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))
        add(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, mine))
    }
    ways.any { runCatching { startActivity(it) }.isSuccess }
}

@Composable
internal fun ActionRow(modifier: Modifier, title: String, hint: String?, id: String, actions: SettingsActions) {
    val busy = actions.busy(id)
    val working = t("Working")
    var state: String? = null
    if (id == "batteryExemption") {
        val context = LocalContext.current
        var free by remember { mutableStateOf(context.batteryFree()) }
        LifecycleResumeEffect(Unit) {
            free = context.batteryFree()
            onPauseOrDispose { }
        }
        state = if (free) t("Allowed") else t("Not allowed")
    }
    val icon = when (id) {
        "batteryExemption" -> "external"
        "exportList", "exportSettings", "exportTube" -> "export"
        "importList", "importSettings", "importTube" -> "import"
        "clearBrowsing", "clearWatchHistory", "clearSearchHistory" -> "trash"
        else -> "chevron-right"
    }
    ListRow(
        title, modifier.semantics { if (busy) stateDescription = working }, detail = hint, detailLines = 12,
        trailing = {
            if (state != null) Text(state, style = Prism.type.small, color = Prism.colors.text2)
            if (busy) Spinner() else Icon(icon, null, size = 18.dp, tint = Prism.colors.text3)
        },
    ) { if (!busy) actions.run(id) }
}

/** Android 10: the public folder needs the old permission; after a yes it becomes the default. */
@Composable
internal fun rememberPublicFolder(): () -> Unit {
    val app = LocalApp.current
    val context = LocalContext.current
    val activity = LocalActivity.current
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { yes ->
        if (yes) app.scope.launch { runCatching { app.asks.storageAllowed() } }
        // Refused for good: only the system's settings can change it now.
        else if (activity?.shouldShowRequestPermissionRationale(Folders.PERMISSION) == false) runCatching { context.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${context.packageName}"))) }
    }
    return { ask.launch(Folders.PERMISSION) }
}
