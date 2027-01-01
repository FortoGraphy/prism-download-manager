package app.prism.mobile.feature.tube

import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import app.prism.mobile.LocalApp
import app.prism.mobile.PrismApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.Card
import app.prism.mobile.components.Divider
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.Page
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SectionHeader
import app.prism.mobile.components.Text
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.components.rememberFix
import app.prism.mobile.core.ffi.TubeExport
import app.prism.mobile.core.ffi.TubeImport
import app.prism.mobile.feature.settings.fileDate
import app.prism.mobile.feature.settings.launch
import app.prism.mobile.feature.settings.writeInto
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.theme.Prism
import java.io.File
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private class From(val name: String, val detail: String, val icon: String, val steps: List<String>)

/** Where the lists can come from, and how to get the file there. */
private val FROM = listOf(
    From(
        tk("YouTube"), tk("Subscriptions and playlists from Google"), "video",
        listOf(
            tk("Open takeout.google.com in your browser and sign in there. Prism never sees your password."),
            tk("Deselect everything, then choose only YouTube and YouTube Music."),
            tk("Let Google create the export and download the ZIP when it's ready. It can take a few minutes."),
            tk("Choose that ZIP here. You don't have to unpack it."),
        ),
    ),
    From(
        tk("NewPipe"), tk("Subscriptions"), "phone",
        // The ZIP of "Export database" is NewPipe's own store; Prism doesn't read it and says so.
        listOf(tk("In NewPipe open Subscriptions and their menu."), tk("Choose Export and save the file."), tk("Choose the file here.")),
    ),
    From(
        tk("FreeTube"), tk("Subscriptions and playlists"), "monitor",
        listOf(tk("In FreeTube open Settings and Data settings."), tk("Export subscriptions or playlists."), tk("Send the file to this device and choose it here.")),
    ),
    From(
        tk("Another app"), tk("OPML, or a file exported from Prism"), "file",
        listOf(tk("Export subscriptions as OPML in the app you use, or export everything from Prism on your other device."), tk("Choose the file here.")),
    ),
)

/** Copies what the user chose for the core to read. It never stays here. */
private suspend fun PrismApp.importTube(from: Uri): TubeImport {
    var name = ""
    withContext(Dispatchers.IO) { runCatching { contentResolver.query(from, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) name = it.getString(0).orEmpty() } } }
    val end = name.substringAfterLast('.', "").filter { it.isLetterOrDigit() }.take(8)
    val part = File(cacheDir, "import-${System.nanoTime()}" + if (end.isEmpty()) "" else ".$end")
    try {
        withContext(Dispatchers.IO) { (contentResolver.openInputStream(from) ?: throw IOException("the file can't be opened")).use { i -> part.outputStream().use { i.copyTo(it) } } }
        return core.call { it.tubeImport(part.path) }
    } finally {
        part.delete()
    }
}

/**
 * Bringing the library over. Prism Tube has no account, so this says it
 * and shows the way with a file, step by step.
 */
@Composable
internal fun ImportScreen() {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val c = Prism.colors
    var open by rememberSaveable { mutableStateOf(0) }
    val doing = rememberDoing()
    val saving = rememberDoing()
    var got by remember { mutableStateOf<TubeImport?>(null) }
    var last by remember { mutableStateOf<Uri?>(null) }
    fun take(from: Uri) {
        last = from
        got = null
        doing.run { got = app.importTube(from) }
    }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { from -> if (from != null) take(from) }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { to ->
        if (to != null) saving.run {
            val part = File(app.cacheDir, "export-${System.nanoTime()}")
            try {
                app.core.call { it.tubeExport(TubeExport.PRISM, part.path) }
                app.writeInto(to) { out -> part.inputStream().use { it.copyTo(out) } }
            } finally {
                part.delete()
            }
            app.messages.toast(t("Exported"))
        }
    }
    Page(t("Import")) {
        Text(
            t("Prism Tube works without an account. Bring your lists in a file: they stay on this device."),
            Modifier.padding(horizontal = 20.dp), color = c.text2,
        )
        got?.let { r -> Result(r) { nav.close(entry) } }
        doing.problem?.let { p -> ErrorLine(p.online(), Modifier.padding(horizontal = 20.dp, vertical = 12.dp), rememberFix { last?.let { take(it) } }) }
        PrismButton(t("Choose a file"), { app.launch(pick, arrayOf("*/*")) }, Modifier.padding(horizontal = 20.dp, vertical = 18.dp).fillMaxWidth().testTag("tube.import"), kind = if (got == null) ButtonKind.Primary else ButtonKind.Secondary, icon = "import", busy = doing.busy)
        SectionHeader(t("How to get the file"))
        Card(Modifier.padding(horizontal = 20.dp)) {
            FROM.forEachIndexed { i, from ->
                if (i > 0) Divider(56.dp)
                ListRow(t(from.name), detail = t(from.detail), icon = from.icon, trailing = { Icon(if (open == i) "chevron-up" else "chevron-down", null, size = 18.dp, tint = c.text3) }, onClick = { open = if (open == i) -1 else i })
                if (open == i) Column(Modifier.padding(start = 20.dp, end = 20.dp, bottom = 18.dp, top = 2.dp), Arrangement.spacedBy(12.dp)) {
                    from.steps.forEachIndexed { n, step ->
                        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            Box(Modifier.size(24.dp).background(c.accentSoft, CircleShape), Alignment.Center) { Text("${n + 1}", style = Prism.type.caption, color = c.accent) }
                            Text(t(step), Modifier.weight(1f).padding(top = 1.dp), style = Prism.type.small, color = c.text2)
                        }
                    }
                }
            }
        }
        SectionHeader(t("Take it elsewhere"), Modifier.padding(top = 16.dp))
        Card(Modifier.padding(horizontal = 20.dp)) {
            ListRow(t("Export"), detail = t("Subscriptions, playlists and history in one file"), icon = "export", enabled = !saving.busy, onClick = { app.launch(save, "prism-tube-${fileDate()}.json") })
        }
        saving.problem?.let { p -> ErrorLine(p.online(), Modifier.padding(20.dp)) }
    }
}

/** What the file brought, in numbers. */
@Composable
private fun Result(r: TubeImport, onShow: () -> Unit) {
    val c = Prism.colors
    val added = listOf(
        r.subscriptionsAdded to t("{count} subscriptions", "count" to r.subscriptionsAdded.toInt()),
        r.playlistsAdded to t("{count} playlists", "count" to r.playlistsAdded.toInt()),
        r.videosAdded to t("{count} videos in playlists", "count" to r.videosAdded.toInt()),
        r.historyAdded to t("{count} watched videos", "count" to r.historyAdded.toInt()),
    ).filter { it.first > 0u }.map { it.second }
    QuietCard(Modifier.padding(top = 18.dp).testTag("tube.imported")) {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(if (added.isEmpty()) "info" else "status-completed", null, size = 24.dp, tint = if (added.isEmpty()) c.accent else c.success)
            Text(if (added.isEmpty()) t("Everything in this file is already here.") else t("It's here"), style = Prism.type.h3)
        }
        for (a in added) Text(a, color = c.text2)
        if (r.lookingUp > 0u) Text(t("Names and pictures are coming."), style = Prism.type.small, color = c.text3)
        if (r.ignored > 0u) Text(t("{count} lines weren't of YouTube and were left out.", "count" to r.ignored.toInt()), style = Prism.type.small, color = c.text3)
        PrismButton(t("Done"), onShow, small = true)
    }
}
