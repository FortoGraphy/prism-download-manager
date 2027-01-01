package app.prism.mobile.feature.settings

import android.content.ClipData
import android.content.Intent
import android.os.PowerManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.core.content.FileProvider
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.PrismApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.Card
import app.prism.mobile.components.Divider
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.Page
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Text
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.core.Folders
import app.prism.mobile.core.Problem
import app.prism.mobile.core.Via
import app.prism.mobile.core.ffi.Diagnostics
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.PrismException
import app.prism.mobile.format.formatAgo
import app.prism.mobile.format.formatBytes
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeout
import java.io.File

private var known: Diagnostics? = null

/** Versions and the last problems; the tools are asked once, they can't change while the app runs. */
@Composable
internal fun rememberDiagnostics(turn: Int = 0, onProblem: (Problem?) -> Unit = {}): State<Diagnostics?> {
    val app = LocalApp.current
    return produceState(known, turn) {
        try {
            // On a slow phone the tools may not have said their versions yet: the rest shows, and only a whole answer is kept.
            for (again in 1..10) {
                val d = withTimeout(30_000) { app.core.call { it.diagnostics() } }
                value = d
                onProblem(null)
                if (d.toolsKnown) {
                    known = d
                    break
                }
                delay(3_000)
            }
        } catch (e: Exception) {
            onProblem(Problem.of(e))
        }
    }
}

/** "Not found" only when the core knows it, not while it still asks. */
internal fun toolSays(version: String?, known: Boolean): String = version ?: if (known) t("Not found") else t("Checking…")

/** What helps when something doesn't work: versions, how the system treats Prism, errors, the log. */
@Composable
internal fun DiagnosticsScreen() {
    val app = LocalApp.current
    var turn by remember { mutableIntStateOf(0) }
    var problem by remember { mutableStateOf<Problem?>(null) }
    val now by rememberDiagnostics(turn) { problem = it }
    Page(t("Diagnostics"), Modifier.testTag("diagnostics"), actions = { IconButton("refresh-url", t("Load again"), { turn++ }, filled = true, size = 44.dp) }) {
        Text(t("Nothing leaves the device by itself."), Modifier.padding(horizontal = 20.dp, vertical = 4.dp), style = Prism.type.small, color = Prism.colors.text3)
        ReportButtons(main = true, Modifier.padding(horizontal = EDGE, vertical = 8.dp))
        ReportRow(Modifier.padding(horizontal = EDGE).padding(top = 8.dp))
        problem?.let { ErrorLine(it.plainAgain(), Modifier.padding(horizontal = EDGE, vertical = 8.dp)) { turn++ } }
        val d = now
        GroupTitle(t("Versions"))
        Card(Modifier.padding(horizontal = EDGE)) {
            if (d == null) SkeletonRows(3) else {
                Fact("Prism", "${d.appVersion} · ${t("core {version}", "version" to d.coreVersion)}")
                Divider()
                Fact("yt-dlp", toolSays(d.ytdlp, d.toolsKnown), d.ytdlp != null || !d.toolsKnown)
                Divider()
                Fact("ffmpeg", toolSays(d.ffmpeg, d.toolsKnown), d.ffmpeg != null || !d.toolsKnown)
                Divider()
                Fact(t("System"), d.system)
                Divider()
                Fact(t("Device"), d.device)
            }
        }
        GroupTitle(t("In the background"))
        System()
        GroupTitle(t("Last problems"))
        Card(Modifier.padding(horizontal = EDGE)) {
            if (d == null) SkeletonRows(2)
            else if (d.problems.isEmpty()) ListRow(t("No problems"), icon = "check", iconTint = Prism.colors.success)
            else d.problems.forEachIndexed { i, p ->
                var open by rememberSaveable(p.at, i) { mutableStateOf(false) }
                if (i > 0) Divider()
                val detail = p.detail
                ListRow(
                    t(p.text), detail = if (open && detail != null) formatAgo(p.at) + "\n" + detail else formatAgo(p.at), titleLines = 6, detailLines = 30,
                    onClick = if (detail == null) null else ({ open = !open }),
                )
            }
        }
        Log(turn, d?.logBytes?.toLong()) { turn++ }
    }
}

@Composable
private fun Fact(name: String, value: String, good: Boolean = true) {
    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 13.dp).semantics(mergeDescendants = true) {}, Arrangement.spacedBy(16.dp), Alignment.CenterVertically) {
        Text(name, style = Prism.type.bodyMedium)
        Text(value, Modifier.weight(1f), style = Prism.type.small, color = if (good) Prism.colors.text2 else Prism.colors.danger, align = androidx.compose.ui.text.style.TextAlign.End)
    }
}

/** What the system allows Prism; read again when the user comes back from its settings. */
@Composable
private fun System() {
    val app = LocalApp.current
    val context = LocalContext.current
    var look by remember { mutableIntStateOf(0) }
    LifecycleResumeEffect(Unit) {
        look++
        onPauseOrDispose { }
    }
    val via by app.monitors.via.collectAsStateWithLifecycle()
    val work by app.store.activity.collectAsStateWithLifecycle()
    Card(Modifier.padding(horizontal = EDGE)) {
        // `look` makes these be read again.
        val battery = remember(look) { context.batteryFree() }
        val notices = remember(look) { app.notices.allowed }
        val files = remember(look) { Folders.hasAllFiles(context) }
        val saver = remember(look) { context.getSystemService(PowerManager::class.java).isPowerSaveMode }
        Fact(t("Connection"), when (via) {
            Via.Wifi -> "Wi-Fi"
            Via.Mobile -> t("Mobile data")
            Via.Other -> t("Another network")
            Via.None -> t("Offline")
        }, via != Via.None)
        Divider()
        Fact(t("Battery saver"), if (saver) t("On") else t("Off"))
        Divider()
        Fact(t("Works in the background now"), if (work.needsBackground) t("Yes") else t("No"))
        Divider()
        ListRow(t("Unrestricted battery use"), detail = if (battery) t("Allowed") else t("Not allowed"), trailing = { Arrow() }) { context.askForBattery() }
        Divider()
        ListRow(t("Notifications"), detail = if (notices) t("Allowed") else t("Not allowed"), trailing = { Arrow() }) { context.openNotices() }
        Divider()
        val all = Folders.allFilesIntent(context)
        ListRow(
            t("Access to all files"), detail = if (files) t("Allowed") else t("Not allowed. Prism needs it only for folders outside Download and Documents."), detailLines = 6,
            trailing = if (all == null) null else ({ Arrow() }), onClick = if (all == null) null else ({ runCatching { context.startActivity(all) } }),
        )
    }
}

@Composable
private fun Arrow() = app.prism.mobile.icons.Icon("external", null, size = 18.dp, tint = Prism.colors.text3)

private fun android.content.Context.openNotices() {
    runCatching { startActivity(Intent(android.provider.Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(android.provider.Settings.EXTRA_APP_PACKAGE, packageName)) }
}

private const val LINES = 200

/** The end of the log, followed while it is on the screen. */
@Composable
private fun Log(turn: Int, bytes: Long?, onCleared: () -> Unit) {
    val app = LocalApp.current
    val c = Prism.colors
    var lines by remember { mutableStateOf<List<String>?>(null) }
    LaunchedEffect(turn) {
        while (true) {
            runCatching { withTimeout(10_000) { app.core.call { it.logTail(LINES.toUInt()) } } }.onSuccess { if (it != lines) lines = it }
            delay(3000)
        }
    }
    GroupTitle(t("Log")) {
        PrismButton(t("Clear"), {
            // Only technical lines, nothing of the user's.
            app.scope.launchSafely(app) {
                app.core.call { it.clearLog() }
                lines = emptyList()
                onCleared()
            }
        }, Modifier.testTag("diagnostics.clear"), kind = ButtonKind.Ghost, enabled = lines?.isNotEmpty() == true, small = true)
    }
    Card(Modifier.padding(horizontal = EDGE).padding(bottom = 16.dp)) {
        val text = lines
        if (text == null) SkeletonRows(3) else if (text.isEmpty()) Text(t("The log is empty."), Modifier.padding(16.dp), color = c.text3) else {
            if (bytes != null && bytes > 0) Text(t("The last {count} lines of {size}", "count" to text.size, "size" to formatBytes(bytes)), Modifier.padding(start = 16.dp, top = 12.dp, end = 16.dp), style = Prism.type.small, color = c.text3)
            val scroll = rememberScrollState(Int.MAX_VALUE)
            SelectionContainer {
                Column(
                    Modifier.padding(10.dp).fillMaxWidth().heightIn(max = 340.dp).background(c.sunken, Radii.control).verticalScroll(scroll).horizontalScroll(rememberScrollState()).padding(10.dp).testTag("diagnostics.log"),
                ) { Text(text.joinToString("\n"), style = Prism.type.mono, color = c.text2) }
            }
        }
    }
}

/** Work of a button in the app's scope; what breaks is said at the bottom. */
internal fun kotlinx.coroutines.CoroutineScope.launchSafely(app: PrismApp, block: suspend () -> Unit) = launch {
    try {
        block()
    } catch (e: Exception) {
        app.messages.problem(Problem.of(e).copy(fix = Fix.NONE))
    }
}

private val NO_WAY = tk("The file couldn't be handed to another app. Save it instead.")

/** Share and Save of what Prism wrote down about itself. [main]: they are what the screen is for. */
@Composable
internal fun ReportButtons(main: Boolean, modifier: Modifier = Modifier) {
    val app = LocalApp.current
    val sending = rememberDoing()
    val saving = rememberDoing()
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("text/plain")) { to ->
        if (to != null) saving.run {
            val file = File(app.core.call { it.diagnosticsFile() })
            app.writeInto(to) { out -> file.inputStream().use { it.copyTo(out) } }
            app.messages.toast(t("Saved"))
        }
    }
    val share: @Composable () -> Unit = {
        PrismButton(t("Share"), { sending.run { shareReport(app) } }, Modifier.testTag("diagnostics.share"), if (main) ButtonKind.Primary else ButtonKind.Secondary, icon = "upload", busy = sending.busy, small = true)
    }
    Column(modifier, Arrangement.spacedBy(8.dp)) {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            if (main) share()
            PrismButton(t("Save"), { app.launch(save, "prism-diagnostics-${fileDate()}.txt") }, Modifier.testTag("diagnostics.save"), kind = ButtonKind.Secondary, icon = "download", busy = saving.busy, small = true)
            if (!main) share()
        }
        (sending.problem ?: saving.problem)?.let { ErrorLine(it.plainAgain()) }
    }
}

private suspend fun shareReport(app: PrismApp) {
    val file = File(app.core.call { it.diagnosticsFile() })
    val uri = try {
        FileProvider.getUriForFile(app, "${app.packageName}.files", file)
    } catch (e: IllegalArgumentException) {
        android.util.Log.w("Prism", "the report can't be shared", e)
        throw PrismException.Failed(Problem.plain(NO_WAY), e.message, Fix.NONE)
    }
    val i = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_STREAM, uri).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    i.clipData = ClipData.newRawUri(null, uri)
    app.startActivity(Intent.createChooser(i, null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_GRANT_READ_URI_PERMISSION))
}

