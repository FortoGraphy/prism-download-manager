package app.prism.mobile.feature.downloads

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.ErrorState
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.MenuItem
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.ProgressBeam
import app.prism.mobile.components.SegmentedControl
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Text
import app.prism.mobile.components.TextField
import app.prism.mobile.components.ValueMenu
import app.prism.mobile.components.fixable
import app.prism.mobile.components.orOffline
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.components.rememberFix
import app.prism.mobile.core.Folders
import app.prism.mobile.core.Problem
import app.prism.mobile.core.Via
import app.prism.mobile.core.ffi.Capture
import app.prism.mobile.core.ffi.CaptureAnswer
import app.prism.mobile.core.ffi.Category
import app.prism.mobile.core.ffi.Conflict
import app.prism.mobile.core.ffi.Event
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Start
import app.prism.mobile.core.ffi.ZipEntry
import app.prism.mobile.feature.settings.categoryIcon
import app.prism.mobile.feature.settings.displayName
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Route
import app.prism.mobile.theme.Prism
import kotlinx.coroutines.launch

private val ARCHIVE = Regex("""\.(zip|7z|rar|tar|tgz|txz|tbz2?|tzst|tar\.(gz|xz|bz2|zst|zstd))$|\.(7z|zip)\.\d{3,}$|\.r\d\d$""", RegexOption.IGNORE_CASE)

/** Whether Prism can extract it when it's here. */
internal fun isArchive(name: String): Boolean = ARCHIVE.containsMatchIn(name)

/** The connection came back: what couldn't be read without it is asked again by itself, once. */
internal class Back {
    private var gone = false

    fun reads(online: Boolean, lost: Boolean): Boolean {
        val now = online && gone && lost
        gone = !online || gone && !now
        return now
    }
}

/**
 * "Download file": a name and a size, and under "More options" everything that can be changed.
 * [fromPage]: it comes from a page of Prism Browser and is asked for with its sign-in.
 */
@Composable
internal fun FileSheet(first: Capture, onClose: () -> Unit, fromPage: Boolean = false) {
    val app = LocalApp.current
    val nav = LocalNav.current
    var capture by remember(first.id) { mutableStateOf(first) }
    var name by remember(first.id) { mutableStateOf<String?>(null) }
    var category by remember(first.id) { mutableStateOf<String?>(null) }
    var folder by remember(first.id) { mutableStateOf<String?>(null) }
    var overwrite by remember(first.id) { mutableStateOf(false) }
    var wifi by remember(first.id) { mutableStateOf(false) }
    var user by remember(first.id) { mutableStateOf("") }
    var password by remember(first.id) { mutableStateOf("") }
    var more by remember(first.id) { mutableStateOf(false) }
    var inside by remember(first.id) { mutableStateOf(false) }
    var done by remember(first.id) { mutableStateOf(false) }
    val settings by app.store.settings.collectAsStateWithLifecycle()
    val categories by app.store.categories.collectAsStateWithLifecycle()
    var extract by remember(first.id) { mutableStateOf<Boolean?>(null) }
    val unpack = extract ?: (settings?.at("archives", "autoExtract") as? Boolean ?: false)
    val doing = rememberDoing()
    val added = rememberAdded(onClose)
    LaunchedEffect(first) { capture = first }
    LaunchedEffect(first.id) { app.store.events.collect { e -> if (e is Event.CaptureUpdated && e.capture.id == first.id) capture = e.capture } }
    DisposableEffect(first.id) { onDispose { if (!done) app.actions.run { it.captureCancel(first.id) } } }

    val c = capture
    // The server answered with a torrent: what is in it is the question, not the small file about it.
    if (c.isTorrent && !c.probing) return TorrentSheet(c.url, onClose)
    val page = c.mime?.startsWith("text/html") == true && c.problem == null
    val shownName = name ?: shown(c.fileName)
    val archive = isArchive(shownName)
    var at by remember(first.id) { mutableStateOf<Start>(Start.Now) }
    val over = rememberOver(c.size, wifiOnly = wifi)
    val start = { s: Start, how: How ->
        doing.run {
            app.asks.storage()
            val own = name?.trim()?.takeIf { it.isNotEmpty() && it != c.fileName }
            val signed = user.trim().ifEmpty { null }
            val item = app.core.call {
                it.captureConfirm(CaptureAnswer(c.id, own, folder, category, null, s, signed, if (signed == null) null else password, false, if (!c.exists) null else if (overwrite) Conflict.OVERWRITE else Conflict.RENAME, if (wifi || how == How.Wifi) true else null, if (archive) unpack else null, how == How.Mobile))
            }
            done = true
            added(listOf(item))
        }
    }
    // Nobody knows yet what it is. As a link of a list it waits to be read, and its server names it;
    // confirmed like a file, it would keep the name guessed from its address.
    val keep = { s: Start ->
        doing.run {
            app.asks.storage()
            added(app.core.call { core ->
                val list = core.batchOpen(listOf(c.url), null)
                core.batchConfirm(list.id, list.links.map { it.url }, folder, s, if (wifi) true else null, name?.trim()?.ifEmpty { null }?.let { n -> list.links.associate { it.url to n } })
            })
        }
    }
    // Without an answer of the server there is nothing to set and nothing to press but "Try again".
    val lost = c.problem != null && !c.needsAuth && c.already == null
    val via by app.monitors.via.collectAsStateWithLifecycle()
    // Without a connection the link can still be kept: it waits in the list, as one shared without asking does.
    val offline = lost && via == Via.None
    val back = remember(first.id) { Back() }
    LaunchedEffect(via, lost) { if (back.reads(via != Via.None, lost)) app.actions.run { it.captureRetry(c.id) } }
    SheetBody(t("Download file"), onClose, footer = if (lost && !offline) null else ({
        val already = c.already
        if (already != null) PrismButton(t("Show it"), { nav.replace(Route("item", "id" to already)) }, Modifier.fillMaxWidth().testTag("add.show"))
        else if (page) {
            PrismButton(t("Open in Prism Browser"), { nav.replace(Route("browser", "url" to c.url)) }, Modifier.fillMaxWidth().testTag("add.browser"), icon = "globe")
            PrismButton(listOfNotNull(t("Download only the page"), c.size?.let { formatBytes(it) }).joinToString(" · "), { start(at, How.Plain) }, Modifier.fillMaxWidth().testTag("add.download"), ButtonKind.Ghost, busy = doing.busy)
        }
        else if (offline) StartButtons(t("Download when connected"), doing.busy, true, at) { s, how -> if (fromPage || category != null) start(s, how) else keep(s) }
        else StartButtons(c.size?.let { t("Download {size}", "size" to formatBytes(it)) } ?: t("Download"), doing.busy, c.problem == null || c.needsAuth, at, if (c.probing) Over.Nothing else over, start)
    })) {
        Subject(shownName, listOfNotNull(c.size?.let { formatBytes(it) } ?: if (c.probing) t("Asking the server…") else c.quality ?: t("Unknown size"), c.host.ifEmpty { null }).joinToString(" · "), c.icon, c.tint)
        if (c.probing) ProgressBeam(null, Prism.colors.accent, Modifier.padding(horizontal = 20.dp, vertical = 4.dp))
        if (!c.probing && c.already == null) OverLine(over)
        SpaceLine(c.size)
        c.problem?.takeIf { !c.needsAuth }?.let { p ->
            ErrorLine(Problem(p, Fix.RETRY).orOffline(), Modifier.padding(horizontal = 20.dp, vertical = 8.dp), rememberFix(url = c.url) { app.actions.run { it.captureRetry(c.id) } })
        }
        doing.problem?.let { ErrorLine(it.fixable(null), Modifier.padding(horizontal = 20.dp, vertical = 8.dp), rememberFix(url = c.url) { start(at, How.Plain) }) }
        if (page) ListRow(t("This link leads to a web page"), detail = t("Open it in Prism Browser and pick what you want."), icon = "globe", detailLines = 3)
        if (lost) return@SheetBody
        if (c.already != null) {
            ListRow(t("Already in your list"), detail = t("This address is among your downloads."), icon = "info", detailLines = 2)
            return@SheetBody
        }
        if (c.needsAuth) Column(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(12.dp)) {
            Text(t("The server wants a user name and password."), style = Prism.type.body, color = Prism.colors.text2)
            TextField(user, { user = it }, Modifier.testTag("add.user"), label = t("User name"), action = ImeAction.Next)
            TextField(password, { password = it }, Modifier.testTag("add.password"), label = t("Password"), password = true, onAction = { start(at, How.Plain) })
        }
        if (c.exists) Choice(t("A file with this name is already here")) {
            SegmentedControl(listOf(false to t("Rename the new file"), true to t("Overwrite")), overwrite, { overwrite = it })
        }
        if (archive) ListRow(t("Extract when it finishes"), icon = "file-archive", on = unpack, onToggle = { extract = it })
        Fold(t("More options"), more, { more = it }, Modifier.testTag("add.more"))
        if (more) {
            Box(Modifier.padding(horizontal = 20.dp, vertical = 6.dp)) { TextField(name ?: c.fileName, { name = it }, Modifier.testTag("add.name"), label = t("File name")) }
            FolderRow(folder, c.saveDir.ifEmpty { null }, { folder = it })
            CategoryRow(categories, category ?: c.category) { category = it }
            WhenRow(at) { at = it }
            if (c.zip) ListRow(t("What’s inside"), detail = t("Take only some files out of the archive."), icon = "list", trailing = { Icon("chevron-right", null, size = 18.dp, tint = Prism.colors.text3) }) { inside = true }
            ListRow(t("Wi-Fi only"), icon = "wifi", on = wifi, onToggle = { wifi = it })
        }
    }
    if (inside) ZipInside(c) { inside = false }
}

@Composable
private fun CategoryRow(all: List<Category>, now: String, onPick: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    val one = all.firstOrNull { it.id == now }
    Box {
        ListRow(t("Category"), detail = one?.let { displayName(it.name) }, icon = one?.let { categoryIcon(it) } ?: "tag", trailing = { Icon("chevrons-up-down", null, tint = Prism.colors.text3) }) { open = true }
        ValueMenu(open, { open = false }) { all.sortedBy { it.position }.forEach { k -> MenuItem(displayName(k.name), { open = false; onPick(k.id) }, categoryIcon(k), k.id == now) } }
    }
}

/** Files of a ZIP on the server; each can be taken out without downloading the rest. */
@Composable
private fun ZipInside(c: Capture, onClose: () -> Unit) {
    val app = LocalApp.current
    var files by remember(c.id) { mutableStateOf<List<ZipEntry>?>(null) }
    var problem by remember(c.id) { mutableStateOf<Problem?>(null) }
    var turn by remember { mutableIntStateOf(0) }
    val going = remember { mutableStateMapOf<UInt, Float>() }
    val here = remember { mutableStateMapOf<UInt, String>() }
    val scope = rememberCoroutineScope()
    LaunchedEffect(c.id, turn) {
        problem = null
        try {
            files = app.core.call { it.zipContents(c.id) }
        } catch (e: Exception) {
            problem = Problem.of(e)
        }
    }
    LaunchedEffect(c.id) {
        app.store.events.collect { e -> if (e is Event.ZipProgress && e.captureId == c.id && e.index in going) going[e.index] = if (e.total == 0uL) 0f else (e.done.toDouble() / e.total.toDouble()).toFloat() }
    }
    Dialog(onClose, DialogProperties(usePlatformDefaultWidth = false)) {
        Column(Modifier.widthIn(max = 520.dp).fillMaxWidth().padding(16.dp).heightIn(max = 620.dp).clip(RoundedCornerShape(28.dp)).background(Prism.colors.overlay).border(1.dp, Prism.colors.line, RoundedCornerShape(28.dp))) {
            SheetBody(t("What’s inside"), onClose, scroll = false, onBack = null) {
                val all = files
                val wrong = problem
                if (wrong != null) ErrorState(wrong.fixable(null), onFix = { turn++ })
                else if (all == null) SkeletonRows(4)
                else LazyColumn {
                    items(all, { it.index.toInt() }) { f ->
                        val at = going[f.index]
                        val saved = here[f.index]
                        ListRow(
                            shown(f.path.substringAfterLast('/')),
                            detail = if (saved != null) t("Saved in {folder}", "folder" to shown(Folders.shown(saved.substringBeforeLast('/')))) else if (f.encrypted) t("Protected by a password") else listOfNotNull(formatBytes(f.size), f.path.substringBeforeLast('/', "").ifEmpty { null }?.let(::shown)).joinToString(" · "),
                            icon = if (saved != null) "check" else "file",
                            trailing = {
                                if (at != null) Row(verticalAlignment = Alignment.CenterVertically) {
                                    ProgressRing(at)
                                    IconButton("close", t("Cancel"), { app.actions.run { it.zipCancel(c.id, f.index) } }, iconSize = 18.dp)
                                } else if (saved == null && f.extractable) IconButton("download", t("Take out: {name}", "name" to shown(f.path.substringAfterLast('/'))), {
                                    going[f.index] = 0f
                                    scope.launch {
                                        try {
                                            app.asks.storage()
                                            here[f.index] = app.core.call { it.zipExtract(c.id, f.index, null) }
                                        } catch (e: Exception) {
                                            app.messages.problem(Problem.of(e))
                                        } finally {
                                            going.remove(f.index)
                                        }
                                    }
                                })
                            },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ProgressRing(at: Float) {
    val c = Prism.colors
    Canvas(Modifier.size(22.dp)) {
        val w = Stroke(2.5.dp.toPx(), cap = StrokeCap.Round)
        drawCircle(c.track, style = w)
        drawArc(c.accent, -90f, 360f * at.coerceIn(0.02f, 1f), false, style = w)
    }
}
