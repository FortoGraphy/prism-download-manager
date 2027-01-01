package app.prism.mobile.feature.send

import androidx.compose.animation.core.MutableTransitionState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.SheetFrame
import app.prism.mobile.components.Text
import app.prism.mobile.components.TextField
import app.prism.mobile.components.ready
import app.prism.mobile.core.Folders
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.feature.downloads.CheckMark
import app.prism.mobile.feature.downloads.Outlet
import app.prism.mobile.feature.downloads.begin
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.nav.LocalWindow
import app.prism.mobile.nav.Nav
import app.prism.mobile.nav.Tab
import app.prism.mobile.nav.Width
import app.prism.mobile.theme.Prism

/**
 * The questions of Prism Send over the whole app: over a sheet, a film, the first start. Closing
 * one without an answer is a no.
 */
@Composable
fun SendHost(nav: Nav) {
    val app = LocalApp.current
    val desk = app.send
    // On its own screen the card says it, everywhere else the slip over the bar.
    LaunchedEffect(desk, nav) { desk.comes.collect { app.slips.comes(it, seen = nav.top == nav.root(Tab.Send)) } }
    val seen = nav.top == nav.root(Tab.Send)
    LaunchedEffect(seen) { if (seen) app.slips.current?.takeIf { it.sender != null }?.let(app.slips::drop) }
    val state by desk.state.collectAsStateWithLifecycle()
    val q = state.questions.firstOrNull()
    // What is shown stays while it leaves the screen.
    var last by remember { mutableStateOf<Question?>(null) }
    val visible = remember { MutableTransitionState(false) }
    LaunchedEffect(q) {
        if (q != null) last = q
        visible.targetState = q != null
    }
    val now = q ?: last ?: return
    if (visible.isIdle && !visible.currentState && !visible.targetState) return
    // One function for all of them: Compose takes two references to a local function for the same,
    // and Back would answer the question before this one.
    val current = rememberUpdatedState(now)
    val no: () -> Unit = remember {
        {
            when (val c = current.value) {
                is Question.Coming -> desk.answer(c.request, false)
                is Question.Pin -> desk.answer(c, null)
                is Question.Message -> desk.read(c)
            }
        }
    }
    SheetFrame(visible, LocalWindow.current.width != Width.Compact, no, sudden = now.id, firm = now is Question.Coming) {
        key(now.id) {
            when (now) {
                is Question.Coming -> Coming(now, desk, nav, no)
                is Question.Pin -> Pin(now, desk, no)
                is Question.Message -> Came(now, desk, nav, no)
            }
        }
    }
}

/** "… wants to send you files". Nothing is written before a yes. */
@Composable
private fun Coming(q: Question.Coming, desk: SendDesk, nav: Nav, no: () -> Unit) {
    val app = LocalApp.current
    val r = q.request
    val name = shown(r.device)
    var skip by rememberSaveable { mutableStateOf(emptyList<String>()) }
    val count = r.fileCount.toInt()
    val narrow = LocalDensity.current.fontScale > 1.4f
    SheetBody(
        if (r.text) t("{device} wants to send you a text", "device" to name) else t("{device} wants to send you files", "device" to name), null, Modifier.testTag("send.request"), scroll = false,
        footer = {
            if (!r.fits) ErrorLine(Problem(Problem.plain(FULL), Fix.NONE))
            Text(t("Only accept files you expect."), style = Prism.type.small, color = Prism.colors.text2)
            val accept = @Composable { m: Modifier ->
                PrismButton(if (skip.isEmpty()) t("Accept") else t("Accept ({count})", "count" to count - skip.size), {
                    desk.answer(r, true, skip)
                    // On its own screen the card says how far it is.
                    if (!r.text && nav.top != nav.root(Tab.Send)) r.files.firstOrNull { f -> r.fileIds.getOrNull(r.files.indexOf(f)) !in skip }?.let { app.slips.lets(r.device, it.name, it.icon, it.tint) }
                }, m.testTag("send.accept"), icon = "check", enabled = r.text || skip.size < count)
            }
            val decline = @Composable { m: Modifier -> PrismButton(t("Decline"), no, m.testTag("send.decline"), ButtonKind.Secondary) }
            if (narrow) {
                accept(Modifier.fillMaxWidth())
                decline(Modifier.fillMaxWidth())
            } else {
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    decline(Modifier.weight(1f))
                    accept(Modifier.weight(1f))
                }
            }
        },
    ) {
        LazyColumn(Modifier.fillMaxWidth()) {
            item("who") {
                ListRow(
                    if (r.text) t("{count} characters", "count" to r.total.toInt()) else line(t("{count} files", "count" to count), formatBytes(r.total)), Modifier.semantics { liveRegion = LiveRegionMode.Assertive },
                    r.address, r.deviceKind.icon(),
                )
            }
            if (!r.text) item("where") {
                Text(t("Saved to {folder}", "folder" to shown(Folders.shown(r.folder))), Modifier.padding(horizontal = 20.dp).padding(bottom = 8.dp), style = Prism.type.small, color = Prism.colors.text2)
            }
            // The ids of the shown files come first and in their order.
            itemsIndexed(r.files, { i, _ -> i }) { i, f ->
                val id = r.fileIds.getOrNull(i)
                val on = id !in skip
                ListRow(
                    shown(f.name), Modifier.testTag("send.request.file").semantics { if (count > 1) selected = on }, formatBytes(f.size), f.icon, iconTint = Prism.colors.tint(f.tint),
                    trailing = if (count > 1) { { CheckMark(if (on) ToggleableState.On else ToggleableState.Off) } } else null,
                    onClick = if (count > 1 && id != null) { { skip = if (on) skip + id else skip - id } } else null,
                )
            }
            if (count > r.files.size) item("more") {
                Text(t("…and {count} more", "count" to count - r.files.size), Modifier.padding(horizontal = 20.dp, vertical = 8.dp), style = Prism.type.small, color = Prism.colors.text2)
            }
        }
    }
}

private val COPIED = tk("Copied")
private val FULL = tk("There isn't enough space on this device.")

@Composable
private fun Pin(q: Question.Pin, desk: SendDesk, no: () -> Unit) {
    var pin by rememberSaveable(q) { mutableStateOf("") }
    val name = shown(q.device)
    val send = { if (pin.isNotBlank()) desk.answer(q, pin.trim()) }
    SheetBody(t("PIN for {device}", "device" to name), no, Modifier.testTag("send.pin"), footer = {
        PrismButton(t("Send"), send, Modifier.fillMaxWidth().testTag("send.pin.go"), icon = "send", enabled = pin.isNotBlank())
    }) {
        Text(t("{device} accepts files only with its PIN. Its owner can tell you.", "device" to name), Modifier.padding(horizontal = 20.dp), style = Prism.type.body, color = Prism.colors.text2)
        TextField(
            pin, { pin = it }, Modifier.padding(horizontal = 20.dp, vertical = 14.dp).ready().testTag("send.pin.field"), t("PIN"),
            error = if (q.wrong && pin.isEmpty()) t("That PIN wasn’t right. Try again.") else null, keyboard = KeyboardType.Ascii, action = ImeAction.Send, onAction = send,
        )
    }
}

/** A text that came. It is only shown; what is done with it, the user says. */
@Composable
private fun Came(q: Question.Message, desk: SendDesk, nav: Nav, done: () -> Unit) {
    val app = LocalApp.current
    val context = LocalContext.current
    var copied by remember { mutableStateOf(false) }
    // The whole text is one link.
    val link = remember(q.text) { q.text.trim().takeIf { s -> s.none(Char::isWhitespace) && Regex("(?i)(https?://|magnet:).+").matches(s) } }
    SheetBody(t("Text from {device}", "device" to shown(q.device)), done, Modifier.testTag("send.message"), footer = {
        val copy = @Composable { m: Modifier ->
            PrismButton(if (copied) t("Copied") else t("Copy"), { Outlet.copy(context, q.text, COPIED); copied = true }, m.testTag("send.copy"), if (link == null) ButtonKind.Primary else ButtonKind.Secondary, if (copied) "check" else "copy")
        }
        if (link == null) copy(Modifier.fillMaxWidth()) else Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            copy(Modifier.weight(1f))
            PrismButton(t("Download"), {
                desk.read(q)
                begin(app, nav, link)
            }, Modifier.weight(1f), icon = "download")
        }
    }) { Said(q.text, copy = false) }
}
