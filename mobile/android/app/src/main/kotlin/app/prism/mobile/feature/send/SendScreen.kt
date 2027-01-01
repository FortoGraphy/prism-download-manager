package app.prism.mobile.feature.send

import android.net.Uri
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleStartEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.Card
import app.prism.mobile.components.Divider
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.MoreLink
import app.prism.mobile.components.PageHeader
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.ProgressBeam
import app.prism.mobile.components.SettingsButton
import app.prism.mobile.components.openSettings
import app.prism.mobile.components.press
import app.prism.mobile.core.Via
import app.prism.mobile.feature.settings.GroupTitle
import app.prism.mobile.components.Text
import app.prism.mobile.components.rememberFix
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Device
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.SendHistory
import app.prism.mobile.core.ffi.SendState
import app.prism.mobile.core.ffi.Sending
import app.prism.mobile.core.ffi.Text
import app.prism.mobile.core.ffi.Transfer
import app.prism.mobile.core.tr
import app.prism.mobile.format.formatAgo
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.formatEta
import app.prism.mobile.format.formatPercent
import app.prism.mobile.format.formatSpeed
import app.prism.mobile.format.inside
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalSpace
import app.prism.mobile.nav.Tab
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

internal fun line(vararg parts: String?): String = parts.filter { !it.isNullOrBlank() }.joinToString(" · ")

/** Prism Send: the devices around, what is going on with them, and what was. */
@Composable
fun SendScreen() {
    val app = LocalApp.current
    val nav = LocalNav.current
    val desk = app.send
    val state by desk.state.collectAsStateWithLifecycle()
    val offer by desk.offer.collectAsStateWithLifecycle()
    LifecycleStartEffect(desk) {
        desk.open()
        onStopOrDispose { desk.close() }
    }
    // What is to be sent outlives the app being ended in the background.
    var kept by rememberSaveable { mutableStateOf(emptyList<String>()) }
    LaunchedEffect(Unit) { if (desk.offer.value.isEmpty() && kept.isNotEmpty()) desk.offer.value = kept }
    // Thousands of paths would be too much for the system to keep.
    LaunchedEffect(offer) { kept = if (offer.size <= 200) offer.filter { !lent(it) } else emptyList() }
    // The code on another phone, read by this one's own camera: prism://send/192.168.1.20
    val wish = nav.wish(Tab.Send)
    LaunchedEffect(wish) {
        if (wish == null) return@LaunchedEffect
        nav.granted(Tab.Send)
        wish["at"]?.let { nav.open("send.address", "address" to it) }
    }

    fun pick(d: Device) {
        val files = desk.offer.value
        if (files.isEmpty()) return nav.open("send.device", "id" to d.id)
        desk.offer.value = emptyList()
        if (files.any(::lent)) return desk.send(d, files.map(Uri::parse))
        app.scope.launch {
            try {
                desk.send(d.id, files.map { Sending.Path(it) })
            } catch (e: Exception) {
                desk.offer.value = files
                app.messages.problem(Problem.of(e).copy(fix = Fix.NONE))
            }
        }
    }

    BoxWithConstraints(Modifier.fillMaxSize().testTag("send")) {
        val wide = maxWidth >= 760.dp
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(LocalSpace.current), horizontalAlignment = Alignment.CenterHorizontally) {
            PageHeader(t("Prism Send")) {
                IconButton("qr", t("My code"), { nav.open("send.code") }, Modifier.testTag("send.code"), filled = true, size = 44.dp)
                SettingsButton()
            }
            if (wide) {
                Row(Modifier.widthIn(max = 1100.dp).padding(horizontal = 8.dp), Arrangement.spacedBy(24.dp), if (state.history.isEmpty()) Alignment.CenterVertically else Alignment.Top) {
                    Column(Modifier.weight(1f).widthIn(max = 480.dp)) { Around(state, desk) { pick(it) } }
                    Column(Modifier.weight(1f)) { Below(state, offer, desk, { pick(it) }) }
                }
            } else {
                Column(Modifier.widthIn(max = 720.dp)) {
                    Around(state, desk) { pick(it) }
                    Below(state, offer, desk, { pick(it) })
                }
            }
        }
    }
}

/** Files picked in another app are lent under an address, not a path. */
internal fun lent(file: String) = file.startsWith("content://")

/** The name of this phone, and the way to another one. */
@Composable
private fun Me(state: Sent, modifier: Modifier, align: Alignment.Horizontal = Alignment.Start) {
    val nav = LocalNav.current
    Column(modifier.press(Radii.control, enabled = state.status != null, label = t("Rename this device")) { nav.open("send.name") }.testTag("send.me").padding(6.dp), Arrangement.spacedBy(2.dp), align) {
        Text(state.status?.name?.let(::shown) ?: t("Starting…"), style = Prism.type.bodyStrong, maxLines = 2)
        if (state.status != null) Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(t("This is how others see you"), style = Prism.type.small, color = Prism.colors.text2)
            Icon("rename", null, size = 13.dp, tint = Prism.colors.text3)
        }
    }
}

@Composable
private fun Around(state: Sent, desk: SendDesk, pick: (Device) -> Unit) {
    // With large text the names wouldn't fit around the circle: then it is a plain list.
    val big = LocalDensity.current.fontScale > 1.3f
    if (!big) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Radar(state, pick)
            Me(state, Modifier.widthIn(max = 280.dp), Alignment.CenterHorizontally)
        }
    } else {
        Me(state, Modifier.padding(horizontal = 14.dp, vertical = 8.dp))
    }
    val rest = if (big) state.devices else state.devices.drop(ON_RADAR)
    if (rest.isNotEmpty()) {
        Card(Modifier.padding(horizontal = 20.dp).padding(top = 12.dp)) {
            rest.forEachIndexed { i, d ->
                key(d.id) {
                    if (i > 0) Divider()
                    var menu by remember { mutableStateOf(false) }
                    Box {
                        ListRow(shown(d.name), Modifier.testTag("send.device.${d.id}"), line(d.model, d.address), d.kind.icon(), iconTint = if (d.favourite) Prism.colors.warning else Color.Unspecified, onLongClick = { menu = true }) { pick(d) }
                        DeviceMenu(menu, { menu = false }, d, desk)
                    }
                }
            }
        }
    }
}

@Composable
private fun Below(state: Sent, offer: List<String>, desk: SendDesk, pick: (Device) -> Unit) {
    val nav = LocalNav.current
    val fix = rememberFix { desk.again() }
    val context = LocalContext.current
    val via by LocalApp.current.monitors.via.collectAsStateWithLifecycle()
    Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp).padding(top = 16.dp).then(if (Prism.motion.moves) Modifier.animateContentSize(Prism.motion.move()) else Modifier), Arrangement.spacedBy(12.dp)) {
        val trouble = state.problem ?: state.status?.problem?.let { Problem(it, rememberSendFix(it)) }
        if (trouble != null && state.phase != Sent.Phase.Off && state.phase != Sent.Phase.Starting) ErrorLine(trouble, onFix = fix)
        state.copying.forEach { key(it.id) { CopyingCard(it) { desk.cancel(it) } } }
        state.transfers.forEach { key(it.id) { TransferCard(it, desk) } }
        if (offer.isNotEmpty()) Offer(offer, state.devices, { desk.offer.value = emptyList() }, pick)
        if (offer.isEmpty()) {
            val calm = trouble == null && state.transfers.isEmpty() && state.copying.isEmpty()
            // The help only fades: when a device appears, the button under a finger mustn't jump away.
            val off = via == Via.None && state.devices.isEmpty()
            if (calm && off) Column(Modifier.testTag("send.offline"), Arrangement.spacedBy(10.dp)) {
                Help("wifi", t("You're not on Wi-Fi"), t("Prism Send needs both devices on the same Wi-Fi."), Modifier.padding(horizontal = 4.dp))
                PrismButton(t("Network settings"), { context.openSettings(Fix.NETWORK_SETTINGS) }, Modifier.fillMaxWidth(), ButtonKind.Secondary, "wifi")
            } else if (calm) Alone(state.devices.isNotEmpty())
            PrismButton(t("Send files"), { nav.open("send.what") }, Modifier.fillMaxWidth().testTag("send.pick"), icon = "send")
        }
        PrismButton(t("Can't see the device?"), { nav.open("send.find") }, Modifier.padding(top = 4.dp).offset((-16).dp).testTag("send.find"), ButtonKind.Ghost, "search", small = true)
    }
    if (state.history.isNotEmpty()) {
        GroupTitle(t("Recent")) { MoreLink(t("All"), { nav.open("send.history") }) }
        Card(Modifier.padding(horizontal = 20.dp)) {
            state.history.take(5).forEachIndexed { i, h ->
                key(h.id) {
                    if (i > 0) Divider()
                    RecordRow(h) { nav.open("send.record", "id" to h.id) }
                }
            }
        }
    }
}

@Composable
private fun Alone(found: Boolean) {
    val help by animateFloatAsState(if (found) 0f else 1f, Prism.motion.fade(), label = "help")
    Box(Modifier.padding(horizontal = 4.dp).padding(bottom = 4.dp).semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }) {
        Help("wifi", t("Looking for devices…"), t("Open Prism Send on the other device. Without Prism it can use the free LocalSend app. Both need the same Wi-Fi."), Modifier.graphicsLayer { alpha = help }.then(if (found) Modifier.clearAndSetSemantics { } else Modifier))
        if (found) Help("send", t("Tap a device"), t("Then pick files, photos or a text to send."), Modifier.graphicsLayer { alpha = 1f - help })
    }
}

@Composable
private fun Help(icon: String, title: String, detail: String, modifier: Modifier) = Row(modifier, Arrangement.spacedBy(12.dp)) {
    Icon(icon, null, tint = Prism.colors.accent)
    Column(verticalArrangement = Arrangement.spacedBy(3.dp)) {
        Text(title, style = Prism.type.bodyStrong)
        Text(detail, style = Prism.type.small, color = Prism.colors.text2)
    }
}

/** Files that came from another part of the app: who should get them? */
@Composable
private fun Offer(files: List<String>, devices: List<Device>, clear: () -> Unit, pick: (Device) -> Unit) = Card(Modifier.testTag("send.offer"), padding = 16.dp) {
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Column(Modifier.weight(1f).semantics(mergeDescendants = true) {}, Arrangement.spacedBy(2.dp)) {
            Text(t("Who should get it?"), style = Prism.type.h3)
            val count = rememberFiles(files)
            val first = files.first()
            val app = LocalApp.current
            val name by produceState(if (lent(first)) "" else first.substringAfterLast('/'), first) { if (lent(first)) value = withContext(Dispatchers.IO) { describe(app, Uri.parse(first)).name } }
            Text(line(if (count > 1) t("{count} files", "count" to count) else null, shown(name).ifEmpty { null }), style = Prism.type.small, color = Prism.colors.text2, maxLines = 2)
        }
        IconButton("close", t("Clear"), clear, iconSize = 18.dp)
    }
    if (devices.isEmpty()) {
        Text(t("Looking for devices…"), Modifier.padding(top = 10.dp), style = Prism.type.body, color = Prism.colors.text2)
    } else {
        FlowRow(Modifier.padding(top = 12.dp), Arrangement.spacedBy(8.dp), Arrangement.spacedBy(8.dp)) {
            devices.forEach { d -> PrismButton(shown(d.name), { pick(d) }, Modifier.testTag("send.to.${d.id}"), ButtonKind.Secondary, d.kind.icon(), small = true) }
        }
    }
}

@Composable
private fun CopyingCard(c: Copying, cancel: () -> Unit) = Card(padding = 16.dp) {
    Top("send", null, t("To {device}", "device" to shown(c.device)), t("{count} files", "count" to c.count), null, t("Cancel"), cancel)
    val part = c.total?.takeIf { it > 0 }?.let { (c.done.toDouble() / it).toFloat().coerceIn(0f, 1f) }
    ProgressBeam(part, Prism.colors.accent, Modifier.padding(top = 12.dp, bottom = 10.dp), label = t("Getting ready…"))
    Text(line(t("Getting ready…"), if (c.done > 0) formatBytes(c.done) else null), style = Prism.type.small, color = Prism.colors.text2)
}

@Composable
private fun Top(icon: String, tint: Color?, title: String, detail: String, percent: String?, close: String, onClose: () -> Unit) = Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
    val c = Prism.colors
    Box(Modifier.size(44.dp).background((tint ?: c.accent).copy(alpha = 0.14f), Radii.control), Alignment.Center) { Icon(icon, null, tint = tint ?: c.accent) }
    Column(Modifier.weight(1f).semantics(mergeDescendants = true) {}, Arrangement.spacedBy(2.dp)) {
        Text(title, style = Prism.type.bodyStrong, maxLines = 2)
        Text(detail, style = Prism.type.small, color = c.text2, maxLines = 1)
    }
    if (percent != null) Text(percent, style = Prism.type.bodyStrong)
    IconButton("close", close, onClose, Modifier.testTag("send.transfer.close"), iconSize = 18.dp)
}

/** One transfer: who, how far, how fast, and a way to end it. */
@Composable
private fun TransferCard(x: Transfer, desk: SendDesk) {
    val c = Prism.colors
    val good = x.state == SendState.DONE
    val sending = x.state == SendState.SENDING
    val name = shown(x.device)
    val what = when {
        x.text != null -> t("Text")
        x.fileCount == 1u -> x.files.firstOrNull()?.name?.let(::shown).orEmpty()
        else -> line(t("{count} files", "count" to x.fileCount.toInt()), x.files.firstOrNull()?.name?.let(::shown))
    }
    Card(Modifier.testTag("send.transfer"), padding = 16.dp) {
        Top(
            if (x.over) (if (good) "check" else "warning") else if (x.incoming) "download" else "send", if (x.over) (if (good) c.success else c.warning) else null,
            if (x.incoming) t("From {device}", "device" to name) else t("To {device}", "device" to name), what,
            if (sending && x.total > 0uL) formatPercent(x.fraction() * 100.0) else null, if (x.over) t("Dismiss") else t("Stop"),
        ) { desk.close(x) }
        AnimatedVisibility(!x.over) {
            ProgressBeam(if (sending) x.fraction() else null, c.accent, Modifier.padding(top = 12.dp), label = what)
        }
        Text(says(x, name), Modifier.padding(top = 10.dp).semantics { if (x.state != SendState.SENDING) liveRegion = LiveRegionMode.Polite }, style = Prism.type.small, color = if (x.over && !good) c.danger else c.text2)
        val again = remember(x.id, x.over) { desk.again(x) }
        if (x.over && !good && again != null) PrismButton(t("Send again"), again, Modifier.padding(top = 10.dp), ButtonKind.Secondary, "retry", small = true)
    }
}

@Composable
internal fun says(x: Transfer, name: String): String = x.problem?.tr() ?: when (x.state) {
    SendState.PREPARING -> t("Getting ready…")
    SendState.WAITING -> t("Waiting for {device} to accept…", "device" to name)
    SendState.NEED_PIN -> t("{device} asks for a PIN.", "device" to name)
    SendState.SENDING -> line(
        "${formatBytes(x.done)} / ${formatBytes(x.total)}", if (x.speed > 0uL) formatSpeed(x.speed) else null,
        if (x.speed > 0uL && x.total > x.done) t("{time} left", "time" to formatEta(((x.total - x.done) / x.speed).toLong())) else null,
    )
    SendState.DONE -> if (x.incoming) t("Received") else t("Sent")
    SendState.PARTIAL -> t("Some files didn’t arrive.")
    SendState.DECLINED -> t("{device} declined.", "device" to name)
    SendState.BUSY -> t("{device} is busy with another transfer. Try again in a moment.", "device" to name)
    SendState.FAILED -> t("Something went wrong.")
    SendState.CANCELLED -> t("Cancelled")
}

@Composable
internal fun RecordRow(h: SendHistory, onClick: () -> Unit) {
    val name = shown(h.device)
    val first = h.text?.let { shown(it.take(80)) } ?: if (h.fileCount == 1u) h.names.firstOrNull()?.let(::shown) else t("{count} files", "count" to h.fileCount.toInt())
    ListRow(
        if (h.incoming) t("From {device}", "device" to name) else t("To {device}", "device" to name), Modifier.testTag("send.record"),
        line(first, formatAgo(h.at).inside()), if (!h.ok) "warning" else if (h.text != null) "message" else if (h.incoming) "download" else "send",
        iconTint = if (h.ok) Color.Unspecified else Prism.colors.warning, detailLines = 2,
        trailing = { Icon("chevron-right", null, size = 18.dp, tint = Prism.colors.text3) }, onClick = onClick,
    )
}

/** The button for a problem of Prism Send, as the core knows it. */
@Composable
internal fun rememberSendFix(problem: Text): Fix {
    val app = LocalApp.current
    var fix by remember(problem) { mutableStateOf(Fix.NONE) }
    LaunchedEffect(problem) { app.core.told { fix = it.sendFix(problem) } }
    return fix
}
