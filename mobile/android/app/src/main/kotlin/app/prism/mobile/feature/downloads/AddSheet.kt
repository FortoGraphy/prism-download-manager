package app.prism.mobile.feature.downloads

import android.content.ClipboardManager
import android.content.Context
import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.core.content.edit
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.LocalSheetBack
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Text
import app.prism.mobile.components.TextField
import app.prism.mobile.components.Thumbnail
import app.prism.mobile.components.fixable
import app.prism.mobile.components.orOffline
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.components.rememberFix
import app.prism.mobile.core.Phase
import app.prism.mobile.core.Problem
import app.prism.mobile.core.Torrents
import app.prism.mobile.core.ffi.Ask
import app.prism.mobile.core.ffi.Capture
import app.prism.mobile.core.ffi.Event
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.LinkKind
import app.prism.mobile.core.ffi.ShareState
import app.prism.mobile.core.ffi.ShareUpdate
import app.prism.mobile.feature.settings.launch
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Route
import app.prism.mobile.share.Shared
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * A new download from a link: the core finds out what it is and starts it.
 *
 * @param share The id of something shared or pasted that waits for an answer.
 * @param torrent A .torrent file opened from another app, as `content://`.
 */
@Composable
fun AddSheet(start: String?, share: String?, torrent: String? = null) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val close = { nav.close(entry) }
    if (torrent != null) return OpenedTorrent(torrent, close)
    if (share == null) return LinkSheet(start, close)
    val shares by app.store.shares.collectAsStateWithLifecycle()
    val phase by app.store.phase.collectAsStateWithLifecycle()
    val asking = shares.firstOrNull { it.id == share }
    // Answered meanwhile, or put away: nothing is left to ask.
    LaunchedEffect(asking == null, phase) { if (asking == null && phase !is Phase.Starting) close() }
    (asking?.state as? ShareState.Asking)?.let { AnswerSheet(it.ask, close) }
}

/** The core reads files by their paths, so what another app offers is copied first. */
@Composable
private fun OpenedTorrent(uri: String, close: () -> Unit) {
    val app = LocalApp.current
    var from by rememberSaveable(uri) { mutableStateOf(uri) }
    var turn by remember { mutableIntStateOf(0) }
    var path by remember { mutableStateOf<String?>(null) }
    var problem by remember { mutableStateOf<Problem?>(null) }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { picked: Uri? ->
        if (picked != null) {
            from = picked.toString()
            turn++
        }
    }
    val another = { app.launch(pick, TORRENTS) }
    LaunchedEffect(from, turn) {
        path = null
        problem = null
        try {
            path = Torrents.copy(app, from)
        } catch (e: Exception) {
            problem = Problem.of(e)
        }
    }
    val copy = path
    DisposableEffect(copy) { onDispose { copy?.let(Torrents::forget) } }
    if (copy != null) return TorrentSheet(copy, close, another)
    val failed = problem
    SheetBody(t("Add torrent"), close, footer = if (failed == null) null else ({ AnotherFile(another) })) {
        if (failed == null) SkeletonRows(1)
        // What can't be read may still be on its way from a cloud; what is no torrent stays so.
        else ErrorLine(if (failed.text.key == Torrents.WRONG) failed.copy(fix = Fix.NONE) else failed.fixable(null), Modifier.padding(horizontal = 20.dp, vertical = 12.dp), rememberFix { turn++ })
    }
}

private val TORRENTS = arrayOf("application/x-bittorrent", "application/octet-stream", "*/*")

/** What helps when a file from the phone is no torrent. */
@Composable
internal fun AnotherFile(onClick: () -> Unit) = PrismButton(t("Choose another file"), onClick, Modifier.fillMaxWidth().testTag("add.another"), icon = "folder-open")

/**
 * A text for the route "add". A route is saved with the screen, so a long text is only kept here;
 * when the system ends the app meanwhile, the sheet opens empty. So is a text that begins like the
 * key of a kept one ("#music https://…").
 */
object Pasted {
    private const val MOST = 4000
    private var kept: Pair<String, String>? = null
    private var next = 0

    fun put(text: String): String = if (text.length <= MOST && !text.startsWith("#")) text else "#${next++}".also { kept = it to text }

    fun get(key: String?): String? = if (key?.startsWith("#") == true) kept?.takeIf { it.first == key }?.second else key
}

/**
 * What was written into "New download" and isn't a download yet. It waits in its field for the next
 * time the sheet is opened, also after the app was closed.
 */
internal class Draft(context: Context) {
    private val prefs = context.getSharedPreferences("add", Context.MODE_PRIVATE)

    var text: String
        get() = prefs.getString("draft", null).orEmpty()
        // A list of thousands of links would be written again with every letter.
        set(v) = prefs.edit { if (v.isBlank() || v.length > MOST) remove("draft") else putString("draft", v) }

    companion object {
        const val MOST = 50_000
    }
}

private enum class Way { LINK, LIST, PATTERN, SITE }

/** "New download": a link at the top, under it the other ways; the rare ones are folded. */
@Composable
private fun LinkSheet(start: String?, close: () -> Unit) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val context = LocalContext.current
    val haptics = Prism.haptics
    var way by rememberSaveable { mutableStateOf(Way.LINK) }
    val draft = remember { Draft(app) }
    // A very long text isn't saved with the screen: over about half a megabyte the system ends the app.
    var text by rememberSaveable(stateSaver = Saver<String, String>({ it.takeIf { t -> t.length <= Draft.MOST }.orEmpty() }, { it })) { mutableStateOf(start ?: draft.text) }
    // A link from elsewhere is not what was written here.
    if (start == null) LaunchedEffect(text) { draft.text = text }
    val used = { if (start == null) draft.text = "" }
    var page by rememberSaveable { mutableStateOf<String?>(null) }
    var pattern by rememberSaveable { mutableStateOf("") }
    /** What the link turned out to be: from then on the sheet asks about that. */
    var ask by remember { mutableStateOf<Ask?>(null) }
    var torrent by rememberSaveable { mutableStateOf<String?>(null) }
    val adding = rememberDoing()
    // A near server answers before the sheet about the file is on the screen, so it's heard here.
    val heard = remember { mutableStateMapOf<String, Capture>() }
    LaunchedEffect(Unit) { app.store.events.collect { if (it is Event.CaptureUpdated) heard[it.capture.id] = it.capture } }

    suspend fun found(kind: LinkKind): Ask? = when (kind) {
        LinkKind.Nothing -> {
            adding.problem = Problem(Problem.plain(NO_LINK), Fix.NONE)
            null
        }
        is LinkKind.File -> Ask.File(app.core.call { it.captureOpen(kind.url, null) })
        is LinkKind.Video -> Ask.Video(kind.url)
        is LinkKind.Playlist -> Ask.Video(kind.url)
        is LinkKind.Torrent -> Ask.Torrent(kind.source)
        is LinkKind.Model -> Ask.Model(kind.source)
        is LinkKind.Several -> Ask.Links(app.core.call { it.batchOpen(kind.urls, null) })
    }

    /** Finds out what the text is and shows it. */
    fun look(what: String) = adding.run {
        app.actions.settle()
        ask = found(app.core.call { it.linkKind(what) })
    }
    // What the keyboard pasted at once is looked up when nothing more comes: it also offers only "https://www.".
    var pasted by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(pasted, text) {
        if (pasted == null || pasted != text) return@LaunchedEffect
        delay(400)
        pasted = null
        look(text)
    }
    // A link from elsewhere is complete at once.
    LaunchedEffect(Unit) { if (!start.isNullOrBlank() && ask == null) look(start) }

    /** Without looking first: as if it was shared to Prism, with what Settings say. */
    val add = {
        if (text.isNotBlank()) adding.run {
            // Of a torrent, a playlist and several links the user picks what is wanted, as after "Paste".
            val kind = app.core.call { it.linkKind(text) }
            if (kind !is LinkKind.File && kind !is LinkKind.Video && kind !is LinkKind.Nothing) {
                ask = found(kind)
                return@run
            }
            app.asks.storage()
            var update: ShareUpdate? = null
            app.actions.share(text).collect { update = it }
            val u = update
            val s = u?.state
            when (s) {
                // The text is still here to be tried again; a card at home would double it.
                is ShareState.Failed, is ShareState.Page -> app.actions.run { it.shareDone(u.id) }
                else -> Unit
            }
            when (s) {
                is ShareState.Failed -> {
                    page = s.url
                    adding.problem = Problem(s.text, s.fix)
                }
                is ShareState.Page -> {
                    page = s.url
                    adding.problem = Problem(Problem.plain(NO_FILE), Fix.OPEN_BROWSER)
                }
                is ShareState.Already -> {
                    used()
                    nav.replace(Route("item", "id" to s.item.id))
                }
                is ShareState.Asking -> {
                    used()
                    nav.replace(Route("add", "share" to u.id))
                }
                else -> {
                    used()
                    haptics.added()
                    // Beside the list there is room to show what was just added.
                    val item = (s as? ShareState.Started)?.items?.singleOrNull()
                    close()
                    if (item != null) nav.openBeside(Route("item", "id" to item.id))
                }
            }
        }
    }
    val back = {
        adding.problem = null
        way = Way.LINK
    }
    val paste: () -> Unit = {
        // Only the text itself: opening a file another app copied could take long.
        val clip = context.getSystemService(ClipboardManager::class.java).primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)
        val copied = (clip?.text ?: clip?.uri)?.toString().orEmpty()
        if (copied.isBlank()) adding.problem = Problem(Problem.plain(NOTHING), Fix.NONE)
        else {
            adding.problem = null
            Copied.pasted(app)
            text = Shared.capped(copied)
            if (way == Way.LINK) look(text)
        }
    }
    val file = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri: Uri? -> if (uri != null) torrent = uri.toString() }

    // Back from what was found leads to the text it was found in; the cross closes everything.
    BackHandler(torrent != null || ask != null && start == null) {
        ask = null
        torrent = null
    }
    torrent?.let { return OpenedTorrent(it, close) }
    ask?.let { a ->
        // The search for models keeps the words itself.
        if (a is Ask.Model) LaunchedEffect(a) { used() }
        return CompositionLocalProvider(LocalSheetBack provides if (start == null) ({ ask = null }) else null, LocalAdded provides used) {
            AnswerSheet((a as? Ask.File)?.let { heard[it.capture.id] }?.let { Ask.File(it) } ?: a, close)
        }
    }
    BackHandler(way != Way.LINK) { back() }
    when (way) {
        Way.LINK -> SheetBody(
            t("New download"), close,
            footer = { PrismButton(if (adding.busy) t("Finding out…") else t("Download"), add, Modifier.fillMaxWidth().testTag("add.download"), icon = "download", enabled = text.isNotBlank(), busy = adding.busy) },
        ) {
            Column(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(12.dp)) {
                TextField(
                    text,
                    {
                        val more = it.length - text.length
                        text = Shared.capped(it)
                        adding.problem = null
                        // Typing goes on; what was pasted by the keyboard is complete at once.
                        pasted = text.takeIf { more > 8 }
                    },
                    Modifier.testTag("add.url"), hint = if (LocalDensity.current.fontScale > 1.3f) t("Paste a link") else t("Link or magnet"), icon = "link", keyboard = KeyboardType.Uri, onAction = add,
                    trailing = {
                        // With large letters the word would leave no room for the hint.
                        if (text.isEmpty() && LocalDensity.current.fontScale > 1.4f) IconButton("clipboard", t("Paste"), paste, Modifier.testTag("add.paste"), tint = Prism.colors.accent)
                        else if (text.isEmpty()) PrismButton(t("Paste"), paste, Modifier.testTag("add.paste"), ButtonKind.Ghost, icon = "clipboard", small = true)
                        else IconButton("close", t("Clear"), { text = ""; adding.problem = null }, iconSize = 18.dp)
                    },
                )
                adding.problem?.let { ErrorLine(it.fixable(null).orOffline(), onFix = rememberFix(url = page) { add() }) }
            }
            var more by rememberSaveable { mutableStateOf(false) }
            // With a link in the field there is one thing to do.
            if (text.isNotBlank()) return@SheetBody
            OtherWay("torrent", "type-archive", t("Torrent file"), t("Pick it on this device"), "torrent") { app.launch(file, TORRENTS) }
            OtherWay("list", "type-document", t("Several links at once"), t("Paste a text, Prism finds the links in it"), "list") { way = Way.LIST }
            Fold(t("Other ways"), more, { more = it }, Modifier.testTag("add.ways"))
            if (more) OtherWay("batch", "type-image", t("Numbered links"), "img[01-20].jpg", "pattern") { way = Way.PATTERN }
            if (more) OtherWay("grabber", "type-program", t("Site grabber"), t("Finds files on the pages of a site"), "site") { way = Way.SITE }
            if (more && nav.has("models")) OtherWay("model", "type-video", t("Hugging Face models"), t("Search and pick a version"), "model") {
                close()
                nav.open("models")
            }
        }
        Way.LIST -> SheetBody(t("Several links at once"), close, onBack = back, footer = {
            PrismButton(t("Show the links"), { look(text) }, Modifier.fillMaxWidth().testTag("add.next"), icon = "list", enabled = text.isNotBlank(), busy = adding.busy)
        }) {
            Column(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(12.dp)) {
                Text(t("Paste any text. Prism finds the links in it."), style = Prism.type.body, color = Prism.colors.text2)
                TextField(text, { text = Shared.capped(it) }, Modifier.testTag("add.list"), label = t("Text with links"), lines = 8, keyboard = KeyboardType.Uri)
                PrismButton(t("Paste"), paste, kind = ButtonKind.Secondary, icon = "clipboard", small = true)
                adding.problem?.let { ErrorLine(it.copy(fix = Fix.NONE)) }
            }
        }
        Way.PATTERN -> {
            val show = { adding.run { ask = Ask.Links(app.core.call { it.batchFromPattern(pattern.trim()) }) } }
            SheetBody(t("Numbered links"), close, onBack = back, footer = {
                PrismButton(t("Show the links"), show, Modifier.fillMaxWidth().testTag("add.next"), icon = "list", enabled = pattern.isNotBlank(), busy = adding.busy)
            }) {
                Column(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(12.dp)) {
                    Text(t("Write the numbers that change into brackets, for example [01-20]."), style = Prism.type.body, color = Prism.colors.text2)
                    TextField(pattern, { pattern = it }, Modifier.testTag("add.pattern"), label = t("Address with numbers"), hint = "https://example.com/img[01-20].jpg", icon = "link", keyboard = KeyboardType.Uri, onAction = show)
                    val examples = remember(pattern) { patternExamples(pattern.trim()) }
                    if (examples.isNotEmpty()) Column(Modifier.fillMaxWidth().background(Prism.colors.control, Radii.control).padding(14.dp), Arrangement.spacedBy(4.dp)) {
                        examples.forEach { Text(it, style = Prism.type.mono, color = Prism.colors.text2, maxLines = 2) }
                    }
                    adding.problem?.let { ErrorLine(it.copy(fix = Fix.NONE)) }
                }
            }
        }
        Way.SITE -> CompositionLocalProvider(LocalAdded provides used) { GrabSheet(text.trim().takeIf { "://" in it && !it.contains(' ') }.orEmpty(), back, close) }
    }
}

@Composable
private fun OtherWay(icon: String, tint: String, title: String, detail: String, tag: String, onClick: () -> Unit) = ListRow(
    title, Modifier.testTag("add.way.$tag"), detail = detail, leading = { Thumbnail(null, icon, tint, width = 40.dp, height = 40.dp) },
    trailing = { Icon("chevron-right", null, size = 18.dp, tint = Prism.colors.text3) }, onClick = onClick,
)

private val NO_LINK = tk("There is no link in this text.")

private val NOTHING = tk("There is nothing to paste. Copy a link first.")

private val NO_FILE =
    tk("There is nothing to download on this page itself. Open it in Prism Browser and pick what you want.")
