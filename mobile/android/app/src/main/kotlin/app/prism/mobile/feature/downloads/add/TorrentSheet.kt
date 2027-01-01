package app.prism.mobile.feature.downloads

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.ProgressBeam
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.Text
import app.prism.mobile.components.fadeTop
import app.prism.mobile.components.fixable
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.components.rememberFix
import app.prism.mobile.components.scrolled
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Start
import app.prism.mobile.core.ffi.TorrentOffer
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Route
import app.prism.mobile.theme.Prism
import java.net.URLDecoder
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** The name a magnet carries, until its files are known. */
internal fun torrentName(source: String): String {
    if (!source.startsWith("magnet:", true)) return source.substringBefore('?').substringAfterLast('/').removeSuffix(".torrent").ifEmpty { source }
    val dn = Regex("[?&]dn=([^&]+)").find(source)?.groupValues?.get(1) ?: return "Magnet"
    return runCatching { URLDecoder.decode(dn, "UTF-8") }.getOrDefault(dn)
}

/**
 * "Add torrent": its files with sizes, and where they go. [another] picks another file: for a file
 * from the phone that isn't a torrent, reading it again wouldn't help.
 */
@Composable
internal fun TorrentSheet(source: String, onClose: () -> Unit, another: (() -> Unit)? = null) {
    val app = LocalApp.current
    val nav = LocalNav.current
    // A magnet can be added before anybody says what is in it; a file from the phone is read at once.
    val blind = !source.startsWith("/")
    var offer by remember(source) { mutableStateOf<TorrentOffer?>(null) }
    var tree by remember(source) { mutableStateOf<Tree?>(null) }
    var picked by remember(source) { mutableStateOf(emptySet<Int>()) }
    var opened by remember(source) { mutableStateOf(emptySet<String>()) }
    var problem by remember(source) { mutableStateOf<Problem?>(null) }
    var folder by remember(source) { mutableStateOf<String?>(null) }
    var wifi by remember(source) { mutableStateOf(false) }
    val settings by app.store.settings.collectAsStateWithLifecycle()
    // Settings can say it for all of them; then this one can't say no.
    val always = settings?.mobile?.network?.torrentsWifiOnly == true
    var turn by remember { mutableIntStateOf(0) }
    val doing = rememberDoing()
    val added = rememberAdded(onClose)
    LaunchedEffect(source, turn) {
        problem = null
        try {
            app.actions.settle()
            val o = app.core.call { it.torrentOpen(source) }
            tree = withContext(Dispatchers.Default) { Tree(o.files.map(::leaf)) }
            picked = o.files.filter { it.picked }.map { it.index.toInt() }.toSet()
            offer = o
        } catch (e: Exception) {
            problem = Problem.of(e)
        }
    }
    val o = offer
    val size = remember(o, picked) { o?.files?.fold(0uL) { a, f -> if (f.index.toInt() in picked) a + f.size else a } }
    var at by remember(source) { mutableStateOf<Start>(Start.Now) }
    var more by remember(source) { mutableStateOf(false) }
    val over = rememberOver(size, torrent = true, wifiOnly = wifi)
    val start = { s: Start, how: How ->
        doing.run {
            app.asks.storage()
            val item = app.core.call {
                if (o != null) it.torrentAdd(o.id, picked.sorted().map(Int::toUInt), folder, s, if (wifi || how == How.Wifi) true else null, how == How.Mobile)
                else it.torrentAddBlind(source, how == How.Mobile).also { i ->
                    if (wifi || how == How.Wifi) it.changeItem(i.id, change(wifiOnly = true))
                    if (s != Start.Now) it.pauseItems(listOf(i.id))
                    // A queue that runs starts it by itself.
                    if (s is Start.Queue) it.moveToQueue(listOf(i.id), s.id)
                }
            }
            added(listOf(item))
        }
    }
    val already = o?.already
    SheetBody(t("Add torrent"), onClose, scroll = false, footer = {
        if (already != null) PrismButton(t("Show it"), { nav.replace(Route("item", "id" to already)) }, Modifier.fillMaxWidth().testTag("add.show"))
        else if (another != null && problem != null) AnotherFile(another)
        else StartButtons(size?.takeIf { it > 0uL }?.let { t("Download {size}", "size" to formatBytes(it)) } ?: t("Download"), doing.busy, if (o != null) picked.isNotEmpty() else blind && problem == null, at, over, start)
    }) {
        val rows = remember(tree, opened) { tree?.rows(opened).orEmpty() }
        val lines = rememberLazyListState()
        LazyColumn(Modifier.fillMaxWidth().fadeTop { lines.scrolled() }, lines) {
            item("head") {
                // A file from the phone was copied under a made-up name.
                Subject(shown(o?.name ?: if (blind) torrentName(source) else t("Torrent file")), if (o == null) null else listOf(formatBytes(o.size), t("{count} files", "count" to o.files.size)).joinToString(" · "), "torrent", "type-archive")
            }
            if (already == null) item("over") { OverLine(over) }
            doing.problem?.let { p -> item("failed") { ErrorLine(p.fixable(null), Modifier.padding(horizontal = 20.dp, vertical = 8.dp), rememberFix { start(at, How.Plain) }) } }
            val wrong = problem
            if (o == null) item("reading") {
                if (wrong != null) ErrorLine(if (another == null) wrong.fixable(null) else wrong.copy(fix = Fix.NONE), Modifier.padding(horizontal = 20.dp, vertical = 8.dp), rememberFix { turn++ })
                else Column(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(10.dp)) {
                    ProgressBeam(null, Prism.colors.accent)
                    Text(if (blind) t("Looking for the list of files. You can start right away; Prism then downloads all of them.") else t("Finding out what it is…"), style = Prism.type.small, color = Prism.colors.text2)
                }
            } else if (already != null) item("already") { ListRow(t("Already in your list"), detail = t("This torrent is among your downloads."), icon = "info", detailLines = 2) }
            else {
                item("space") { SpaceLine(size) }
                item("more") { Fold(t("More options"), more, { more = it }, Modifier.testTag("add.more")) }
                if (more) item("where") { FolderRow(folder, null, { folder = it }) }
                if (more) item("when") { WhenRow(at) { at = it } }
                if (more) item("wifi") {
                    ListRow(
                        t("Wi-Fi only"), Modifier.testTag("torrent.wifi"), if (always) t("On for all torrents in Settings › Mobile data & battery.") else null, "wifi", enabled = !always,
                        on = always || wifi, onToggle = { wifi = it },
                    )
                }
                item("picked") { PickedLine(picked.size, o.files.size, size) { picked = if (picked.size == o.files.size) emptySet() else o.files.map { it.index.toInt() }.toSet() } }
                treeRows(rows, picked, { picked = it }) { path -> opened = if (path in opened) opened - path else opened + path }
            }
        }
    }
}
