package app.prism.mobile.feature.send

import android.Manifest
import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.MediaStore
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.LifecycleStartEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.Card
import app.prism.mobile.components.Divider
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SearchField
import app.prism.mobile.components.SegmentedControl
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.Spinner
import app.prism.mobile.components.Text
import app.prism.mobile.components.TextField
import app.prism.mobile.components.Thumbnail
import app.prism.mobile.components.ready
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Device
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Sending
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.core.tr
import app.prism.mobile.feature.downloads.CheckMark
import app.prism.mobile.feature.downloads.Outlet
import app.prism.mobile.feature.files.fromDisk
import app.prism.mobile.feature.files.rememberFileDoer
import app.prism.mobile.feature.settings.Values
import app.prism.mobile.feature.settings.jsonOf
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.formatDate
import app.prism.mobile.format.shown
import app.prism.mobile.format.title
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Route
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import java.io.File

/** The device a sheet is about; it stays the same when the device leaves the list meanwhile. */
@Composable
private fun rememberDevice(id: String): Device? {
    val state by LocalApp.current.send.state.collectAsStateWithLifecycle()
    var last by remember(id) { mutableStateOf<Device?>(null) }
    val now = state.devices.firstOrNull { it.id == id }
    if (now != null) last = now
    return now ?: last
}

@Composable
private fun Gone(close: () -> Unit) = SheetBody(t("Prism Send"), close) {
    EmptyState("wifi", t("That device isn’t in the list any more."))
}

/** What to send to a device. */
@Composable
internal fun DeviceSheet(id: String) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val close = { nav.close(entry) }
    val d = rememberDevice(id) ?: return Gone(close)
    SheetBody(t("Send to {device}", "device" to shown(d.name)), close, actions = {
        IconButton("star", if (d.favourite) t("Remove from favourites") else t("Add to favourites"), { app.send.favourite(d, !d.favourite) }, Modifier.testTag("send.favourite"), selected = d.favourite, size = 40.dp)
    }) {
        ListRow(if (d.prism) "Prism" else d.model ?: "LocalSend", detail = d.address, icon = d.kind.icon())
        Divider()
        Sources({ app.send.send(d, it); close() }) { nav.open("send.mine", "id" to d.id) }
        ListRow(t("Text"), Modifier.testTag("send.text"), t("A note, a link, a code… it shows up on the other device."), "message") { nav.open("send.text", "id" to d.id) }
    }
}

/** "Send files": what first, then the screen asks who should get it. */
@Composable
internal fun WhatSheet() {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val close = { nav.close(entry) }
    SheetBody(t("Send files"), close) {
        Sources({ app.send.offer.value = it.map(Uri::toString); close() }) { nav.open("send.mine") }
        Text(t("Everything travels encrypted, straight between the two devices, never through the internet."), Modifier.padding(horizontal = 20.dp, vertical = 10.dp), style = Prism.type.small, color = Prism.colors.text2)
    }
}

/** The device isn't among those around: the ways to it. */
@Composable
internal fun FindSheet() {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    SheetBody(t("Can't see the device?"), { nav.close(entry) }) {
        Text(t("Turn on Wi-Fi on both devices and turn off any VPN. On some public networks devices can't see each other."), Modifier.padding(horizontal = 20.dp).padding(bottom = 8.dp), style = Prism.type.small, color = Prism.colors.text2)
        ListRow(t("Look again"), Modifier.testTag("send.again"), icon = "retry") { app.send.again(); nav.close(entry) }
        ListRow(t("Scan its code"), Modifier.testTag("send.scan"), icon = "qr") { nav.replace(Route("send.code", "scan" to "1")) }
        ListRow(t("Add by address"), Modifier.testTag("send.byAddress"), icon = "plus") { nav.replace(Route("send.address")) }
        // As on the PC, where only its open window receives: nobody is found on a strange network without knowing it.
        Text(t("Others can find this device and send to it from the moment you open Prism Send until you leave Prism."), Modifier.testTag("send.when").padding(horizontal = 20.dp, vertical = 10.dp), style = Prism.type.small, color = Prism.colors.text2)
    }
}

/** Where what is sent can come from. */
@Composable
private fun Sources(send: (List<Uri>) -> Unit, mine: () -> Unit) {
    val app = LocalApp.current
    val given = { uris: List<Uri> -> if (uris.isNotEmpty()) send(uris) }
    val files = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments(), given)
    // The system's own window with photos: no permission, only what is picked there is lent.
    val most = remember { if (Build.VERSION.SDK_INT >= 33) MediaStore.getPickImagesMaxLimit().coerceAtMost(200) else 200 }
    val photos = rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia(most), given)
    fun start(go: () -> Unit) = try {
        go()
    } catch (e: ActivityNotFoundException) {
        app.messages.problem(Problem(Problem.unknown, Fix.NONE, e.toString()))
    }
    ListRow(t("Files"), Modifier.testTag("send.files"), t("From this device and other apps"), "folder") { start { files.launch(arrayOf("*/*")) } }
    ListRow(t("Photos and videos"), Modifier.testTag("send.photos"), icon = "images") { start { photos.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageAndVideo)) } }
    ListRow(t("From your downloads"), Modifier.testTag("send.mine"), icon = "download", onClick = mine)
}

@Composable
internal fun TextSheet(id: String) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    var text by rememberSaveable { mutableStateOf("") }
    val doing = rememberDoing()
    val d = rememberDevice(id) ?: return Gone { nav.close(entry) }
    SheetBody(t("Text to send"), { nav.close(entry) }, footer = {
        PrismButton(t("Send to {device}", "device" to shown(d.name)), {
            doing.run {
                app.send.send(d.id, listOf(Sending.Text(text)))
                nav.closeSheets()
            }
        }, Modifier.fillMaxWidth().testTag("send.go"), icon = "send", enabled = text.isNotBlank(), busy = doing.busy)
    }) {
        TextField(
            text, { text = it; doing.problem = null }, Modifier.padding(horizontal = 20.dp, vertical = 8.dp).ready().testTag("send.text.field"),
            hint = t("A note, a link, a code… it shows up on the other device."), error = doing.problem?.text?.tr(), lines = 4,
        )
    }
}

/** How many files that is, with those in folders: the other device is asked about so many. */
@Composable
internal fun rememberFiles(paths: List<String>): Int {
    val count by produceState(paths.size, paths) {
        value = withContext(Dispatchers.IO) { paths.sumOf { p -> if (lent(p)) 1 else File(p).let { f -> if (f.isDirectory) f.walkTopDown().count { it.isFile } else 1 } } }
    }
    return count
}

/** Finished downloads that are still there. Without a device ([id]) the screen asks for one after it. */
@Composable
internal fun MineSheet(id: String?) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val items by app.store.items.collectAsStateWithLifecycle()
    var picked by rememberSaveable { mutableStateOf(emptyList<String>()) }
    var search by rememberSaveable { mutableStateOf("") }
    val doing = rememberDoing()
    val d = id?.let { rememberDevice(it) ?: return Gone { nav.close(entry) } }
    val all = remember(items) { items.all.filter { it.status == Status.COMPLETED && !it.trashed }.sortedByDescending { it.finishedAt ?: it.addedAt } }
    val found = remember(all, search) { if (search.isBlank()) all else all.filter { it.title.contains(search.trim(), true) } }
    val here = picked.filter { p -> all.any { it.id == p } }
    val files = rememberFiles(all.filter { it.id in here }.map { it.path })
    SheetBody(t("Send from your downloads"), { nav.close(entry) }, scroll = false, footer = {
        doing.problem?.let { ErrorLine(it.copy(fix = Fix.NONE)) }
        PrismButton(if (here.isEmpty()) t("Send") else t("Send {count} files", "count" to files), {
            doing.run {
                val paths = all.filter { it.id in here }.map { it.path }
                if (d != null) app.send.send(d.id, paths.map { Sending.Path(it) }) else app.send.offer.value = paths
                nav.closeSheets()
            }
        }, Modifier.fillMaxWidth().testTag("send.go"), icon = "send", enabled = here.isNotEmpty(), busy = doing.busy)
    }) {
        if (all.isEmpty()) {
            EmptyState("download", t("Finished downloads show up here."))
        } else {
            SearchField(search, { search = it }, t("Search downloads"), Modifier.padding(horizontal = 20.dp, vertical = 8.dp))
            if (found.isEmpty()) EmptyState("search", t("No downloads match."))
            LazyColumn(Modifier.fillMaxWidth()) {
                items(found, { it.id }) { i ->
                    val on = i.id in here
                    ListRow(
                        i.title, Modifier.semantics { selected = on }, i.size?.let { formatBytes(it) }, leading = { Thumbnail(i.media?.thumbnail, i.icon, i.tint, width = 44.dp, height = 44.dp) },
                        trailing = { CheckMark(if (on) ToggleableState.On else ToggleableState.Off) },
                    ) { picked = if (on) here - i.id else here + i.id }
                }
            }
        }
    }
}

/** An address typed by hand, or from a link of another device's code. */
@Composable
internal fun AddressSheet(given: String) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    var address by rememberSaveable { mutableStateOf(given) }
    val doing = rememberDoing()
    LifecycleStartEffect(Unit) {
        app.send.open()
        onStopOrDispose { app.send.close() }
    }
    val add = {
        if (address.isNotBlank()) doing.run {
            val d = app.send.add(address)
            nav.close(entry)
            nav.open("send.device", "id" to d.id)
        }
    }
    SheetBody(t("Add a device by its address"), { nav.close(entry) }, footer = {
        PrismButton(t("Add"), add, Modifier.fillMaxWidth().testTag("send.add"), icon = "plus", enabled = address.isNotBlank(), busy = doing.busy)
    }) {
        Text(t("The other device shows its address in its app."), Modifier.padding(horizontal = 20.dp), style = Prism.type.body, color = Prism.colors.text2)
        TextField(
            address, { address = it; doing.problem = null }, Modifier.padding(horizontal = 20.dp, vertical = 14.dp).ready().testTag("send.address"), t("Address"), "192.168.1.20",
            error = doing.problem?.text?.tr(), icon = "wifi", keyboard = KeyboardType.Uri, action = ImeAction.Go, onAction = add,
        )
    }
}

@Composable
internal fun NameSheet() {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val now = app.send.state.value.status?.name ?: app.store.settings.value?.let { Values(it.json).text("send.alias") }.orEmpty()
    var name by rememberSaveable { mutableStateOf(now) }
    val doing = rememberDoing()
    val save = {
        if (name.isNotBlank()) doing.run {
            app.core.call { it.setSetting("send.alias", jsonOf(name.trim())) }
            nav.close(entry)
        }
    }
    SheetBody(t("Rename this device"), { nav.close(entry) }, footer = {
        PrismButton(t("Save"), save, Modifier.fillMaxWidth().testTag("send.name.save"), enabled = name.isNotBlank(), busy = doing.busy)
    }) {
        TextField(name, { name = it; doing.problem = null }, Modifier.padding(horizontal = 20.dp, vertical = 8.dp).ready().testTag("send.name"), t("Device name"), help = t("Others see this name."), error = doing.problem?.text?.tr(), onAction = save)
    }
}

/** This device's code, and the other one's through the camera. */
@Composable
internal fun CodeSheet(scanning: Boolean = false) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val state by app.send.state.collectAsStateWithLifecycle()
    var scan by rememberSaveable { mutableStateOf(scanning) }
    LifecycleStartEffect(Unit) {
        app.send.open()
        onStopOrDispose { app.send.close() }
    }
    SheetBody(if (scan) t("Scan its code") else t("My code"), { nav.close(entry) }) {
        SegmentedControl(listOf(false to t("Show"), true to t("Scan")), scan, { scan = it }, Modifier.padding(horizontal = 20.dp, vertical = 8.dp).testTag("send.code.way"))
        Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp), Arrangement.spacedBy(14.dp), Alignment.CenterHorizontally) {
            if (scan) Scan { d -> nav.close(entry); nav.open("send.device", "id" to d.id) } else Mine(state)
        }
    }
}

@Composable
private fun Mine(state: Sent) {
    val app = LocalApp.current
    val status = state.status
    val link by produceState<String?>(null, status?.addresses) { app.core.told { value = it.sendLink() } }
    val code = remember(link) { link?.let(Qr::write) }
    if (status == null || code == null || status.addresses.isEmpty()) {
        if (state.phase == Sent.Phase.Starting) Spinner() else EmptyState("wifi", t("Connect to Wi-Fi first. Devices nearby then show up here."))
        return
    }
    val said = t("QR code with the address {address}", "address" to status.addresses.first())
    // Black on white also in the dark theme: cameras read nothing else reliably.
    Box(Modifier.widthIn(max = 280.dp).fillMaxWidth().aspectRatio(1f).background(Color.White, Radii.card).padding(18.dp).testTag("send.code.picture").semantics { contentDescription = said }.drawBehind {
        val m = size.width / code.size
        for (y in 0 until code.size) {
            var x = 0
            while (x < code.size) {
                var end = x
                while (end < code.size && code[end, y]) end++
                // A whole run at once, or thin light lines would show between the modules.
                if (end > x) drawRect(Color.Black, Offset(x * m, y * m), Size((end - x) * m, m + 0.5f))
                x = maxOf(end, x + 1)
            }
        }
    })
    Text(shown(status.name), style = Prism.type.h3, align = TextAlign.Center)
    SelectionContainer { Column(horizontalAlignment = Alignment.CenterHorizontally) { status.addresses.forEach { Text(it, style = Prism.type.mono) } } }
    Text(t("Scan it in Prism on the other device, or type the address there."), style = Prism.type.small, color = Prism.colors.text2, align = TextAlign.Center)
}

@Composable
private fun ColumnScope.Scan(found: (Device) -> Unit) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val context = LocalContext.current
    val doing = rememberDoing()
    var may by remember { mutableStateOf(mayUseCamera(context)) }
    var refused by rememberSaveable { mutableStateOf(false) }
    var broken by remember { mutableStateOf(false) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { may = it; refused = !it }
    // "Scan" was tapped to use the camera: only the system's own question.
    LaunchedEffect(Unit) { if (!may && !refused && hasCamera(context)) ask.launch(Manifest.permission.CAMERA) }
    LifecycleResumeEffect(Unit) {
        may = mayUseCamera(context)
        onPauseOrDispose {}
    }
    val camera = remember { hasCamera(context) }
    Box(Modifier.widthIn(max = 420.dp).fillMaxWidth().height(300.dp).clip(Radii.card).background(Prism.colors.sunken), Alignment.Center) {
        when {
            !camera || broken -> Text(t("Prism can't use the camera."), Modifier.padding(24.dp), style = Prism.type.body, align = TextAlign.Center)
            may -> Scanner(
                { text ->
                    doing.run {
                        try {
                            found(app.send.add(text))
                        } catch (e: Exception) {
                            // The same code comes again many times a second.
                            doing.problem = Problem.of(e)
                            delay(2500)
                            throw e
                        }
                    }
                },
                { broken = true }, Modifier.fillMaxSize().testTag("send.scanner"),
            )
            else -> Column(Modifier.padding(24.dp), Arrangement.spacedBy(14.dp), Alignment.CenterHorizontally) {
                Text(if (refused) t("Prism can't use the camera.") else t("Prism needs the camera only to read the code. No picture is kept."), style = Prism.type.body, align = TextAlign.Center)
                if (refused) {
                    PrismButton(t("Open system settings"), { runCatching { context.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null))) } }, kind = ButtonKind.Secondary, small = true)
                } else {
                    PrismButton(t("Use the camera"), { ask.launch(Manifest.permission.CAMERA) }, Modifier.testTag("send.camera"), small = true)
                }
            }
        }
        if (doing.busy && doing.problem == null) Box(Modifier.size(64.dp).background(Prism.colors.overlay, Radii.control), Alignment.Center) { Spinner() }
    }
    doing.problem?.let { ErrorLine(it.copy(fix = Fix.NONE)) }
    Text(t("Point the camera at the code on the other device: Prism Send, QR code."), style = Prism.type.small, color = Prism.colors.text2, align = TextAlign.Center)
    PrismButton(t("Type the address instead"), { nav.open("send.address") }, kind = ButtonKind.Secondary, icon = "rename", small = true)
}

/** Everything sent and received. */
@Composable
internal fun HistorySheet() {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val state by app.send.state.collectAsStateWithLifecycle()
    SheetBody(t("History"), { nav.close(entry) }, scroll = false, footer = if (state.history.isEmpty()) null else {
        { PrismButton(t("Clear history"), { app.send.clearHistory(); nav.close(entry) }, Modifier.fillMaxWidth().testTag("send.history.clear"), ButtonKind.Danger, "trash") }
    }) {
        if (state.history.isEmpty()) EmptyState("history", t("What you send and receive shows up here."))
        LazyColumn(Modifier.fillMaxWidth()) {
            itemsIndexed(state.history, { _, h -> h.id }) { i, h ->
                if (i > 0) Divider()
                RecordRow(h) { nav.open("send.record", "id" to h.id) }
            }
        }
    }
}

/** One record: its files to open and share, or its text to copy. */
@Composable
internal fun RecordSheet(id: String) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val context = LocalContext.current
    val state by app.send.state.collectAsStateWithLifecycle()
    val h = state.history.firstOrNull { it.id == id } ?: return SheetBody(t("History"), { nav.close(entry) }) { EmptyState("history", t("What you send and receive shows up here.")) }
    val here by produceState(emptySet<String>(), h.paths) { value = withContext(Dispatchers.IO) { h.paths.filter { File(it).exists() }.toSet() } }
    val device = shown(h.device)
    val doer = rememberFileDoer()
    SheetBody(if (h.incoming) t("From {device}", "device" to device) else t("To {device}", "device" to device), { nav.close(entry) }) {
        Text(line(formatDate(h.at), if (h.text == null) formatBytes(h.total) else null, if (h.ok) null else t("Some files didn’t arrive.")), Modifier.padding(horizontal = 20.dp), style = Prism.type.small, color = Prism.colors.text2)
        val text = h.text
        if (text != null) Said(text) else h.names.forEachIndexed { i, name ->
            val path = h.paths.getOrNull(i)?.takeIf { it in here }
            ListRow(
                shown(name), detail = if (path == null && h.incoming && h.paths.getOrNull(i) != null) t("Not there any more") else null, icon = "file",
                trailing = if (path == null) null else {
                    { IconButton("export", t("Share") + ": " + shown(name), { Outlet.share(context, listOf(path)) }) }
                },
                onClick = path?.let { { doer.open(fromDisk(File(it))) } },
            )
        }
        val more = h.fileCount.toInt() - h.names.size
        if (text == null && more > 0) Text(t("…and {count} more", "count" to more), Modifier.padding(horizontal = 20.dp, vertical = 8.dp), style = Prism.type.small, color = Prism.colors.text2)
    }
}

/** A text that came or went, to read and copy. */
@Composable
internal fun Said(text: String, copy: Boolean = true) {
    val context = LocalContext.current
    val said = t("Copied")
    var copied by remember { mutableStateOf(false) }
    Card(Modifier.padding(horizontal = 20.dp, vertical = 12.dp), padding = 14.dp) {
        SelectionContainer { Text(text, style = Prism.type.body) }
    }
    if (copy) PrismButton(if (copied) t("Copied") else t("Copy"), { Outlet.copy(context, text, said); copied = true }, Modifier.padding(horizontal = 20.dp).fillMaxWidth(), ButtonKind.Secondary, if (copied) "check" else "copy")
}
