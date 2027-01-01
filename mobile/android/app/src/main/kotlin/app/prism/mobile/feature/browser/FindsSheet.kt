package app.prism.mobile.feature.browser

import androidx.compose.foundation.layout.Column
import androidx.compose.ui.state.ToggleableState
import app.prism.mobile.components.Text
import app.prism.mobile.feature.downloads.CheckMark
import app.prism.mobile.feature.downloads.Over
import app.prism.mobile.feature.downloads.OverLine
import app.prism.mobile.feature.downloads.StartButtons
import app.prism.mobile.feature.downloads.rememberOver
import app.prism.mobile.icons.Icon
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.format.numbers
import app.prism.mobile.format.formatPercent
import app.prism.mobile.feature.downloads.rememberDoer
import app.prism.mobile.feature.downloads.brief
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.components.press
import app.prism.mobile.components.Spinner
import app.prism.mobile.LocalApp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.Alignment
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SectionHeader
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.Thumbnail
import app.prism.mobile.core.ffi.FindKind
import app.prism.mobile.core.ffi.PageFind
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.shown
import app.prism.mobile.format.steady
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import coil3.compose.AsyncImage
import coil3.network.NetworkHeaders
import coil3.network.httpHeaders
import coil3.request.ImageRequest
import coil3.request.crossfade

/** So long an address still goes between apps. */
private const val LONGEST = 100_000

/**
 * "On this page": the videos, sound, files and pictures of the page. Nothing is picked before the
 * user does it (only when there is a single thing), and the button says what it will do.
 */
@Composable
internal fun FindsSheet() {
    val browser = rememberBrowser()
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val close = { nav.close(entry) }
    val tab = browser.current
    LaunchedEffect(tab == null) { if (tab == null && !browser.reading) close() }
    if (tab == null) return
    LaunchedEffect(tab) { browser.lookThrough(tab) }
    val finds = tab.finds
    // Pictures are many and mostly not wanted: "all" means them only when there's nothing else.
    val all = remember(finds) { counted(finds).ifEmpty { finds } }
    // Addresses, so a page that loads more keeps what is picked; `null` until something was tapped.
    var marked by rememberSaveable { mutableStateOf<List<String>?>(null) }
    val picked = marked ?: all.singleOrNull()?.let { listOf(it.url) }.orEmpty()
    val chosen = remember(finds, picked) { finds.filter { it.url in picked } }
    val video = remember(finds) { finds.any { it.kind == FindKind.VIDEO_PAGE } }
    val from = remember(tab, tab.url) { tab.web?.settings?.userAgentString?.takeIf { !tab.private && Addresses.isWeb(tab.url) }?.let { PageOrigin(tab.url, it) } }
    val size = if (chosen.isNotEmpty() && chosen.all { it.size != null }) chosen.fold(0uL) { a, f -> a + (f.size ?: 0uL) } else null
    val over = rememberOver(size).takeIf { chosen.isNotEmpty() } ?: Over.Nothing
    SheetBody(
        t("On this page"), close, scroll = false,
        actions = when {
            all.size < 2 -> null
            chosen.isEmpty() -> ({ PrismButton(t("Pick all"), { marked = all.map { it.url } }, Modifier.testTag("browser.finds.each"), ButtonKind.Ghost, small = true) })
            else -> ({ PrismButton(t("Clear selection"), { marked = emptyList() }, kind = ButtonKind.Ghost, small = true) })
        },
        footer = if (finds.isEmpty()) null else {
            {
                val one = chosen.singleOrNull()
                val what = when {
                    chosen.isEmpty() -> t("Pick what to download")
                    one == null -> t("Download {count} files", "count" to chosen.size)
                    else -> when (one.kind) {
                        FindKind.VIDEO_PAGE, FindKind.VIDEO, FindKind.STREAM -> if (Addresses.isPlaylist(one.url)) t("Download playlist") else t("Download video")
                        FindKind.AUDIO -> t("Download sound")
                        FindKind.IMAGE -> t("Download picture")
                        FindKind.FILE -> t("Download file")
                    }
                }
                Column {
                    StartButtons(listOfNotNull(what, size?.let { formatBytes(it) }).joinToString(" · "), false, chosen.isNotEmpty(), over = over) { _, how ->
                        close()
                        browser.catcher.takeAll(tab, chosen, how)
                    }
                }
            }
        },
    ) {
        if (finds.isEmpty()) EmptyState(
            "beam", t("Nothing to download here yet"),
            detail = t("Start the video on the page and it appears here. Links to files show by themselves."),
        ) else LazyColumn {
            item("over") { OverLine(over) }
            fun part(name: String, kinds: Set<FindKind>) = section(name, finds.filter { it.kind in kinds }, picked, from, { url -> marked = if (url in picked) picked - url else picked + url }) { f -> Took(browser, f, f.url in picked) }
            part(t("Video"), if (video) setOf(FindKind.VIDEO_PAGE, FindKind.VIDEO) else setOf(FindKind.STREAM, FindKind.VIDEO))
            part(t("Audio"), setOf(FindKind.AUDIO))
            part(t("Files"), setOf(FindKind.FILE))
            part(t("Pictures"), setOf(FindKind.IMAGE))
            // For when the site changed and the video itself can't be downloaded.
            if (video) part(t("The video as a stream"), setOf(FindKind.STREAM))
        }
    }
}

/** A picture of the page as it is; the rest has the icon of its kind. */
@Composable
private fun FindPicture(f: PageFind, from: PageOrigin?) = Box {
    val picture = f.kind == FindKind.IMAGE
    Thumbnail(null, if (picture) "file-image" else f.icon, if (picture) "type-image" else f.tint, width = 42.dp, height = 42.dp)
    if (!picture || from == null || !Addresses.isWeb(f.url)) return@Box
    val context = LocalContext.current
    val request = remember(f.url) {
        // Many sites give their pictures only to a browser on their page.
        val headers = NetworkHeaders.Builder().set("Referer", from.url).set("User-Agent", from.agent).build()
        ImageRequest.Builder(context).data(f.url).httpHeaders(headers).size(160).crossfade(false).build()
    }
    AsyncImage(request, null, Modifier.size(42.dp).clip(Radii.control), contentScale = ContentScale.Crop)
}

/** The page the pictures are from, and the browser it knows. */
private class PageOrigin(val url: String, val agent: String)

/** @param from `null` for a private page: its pictures are loaded only by the page itself. */
private fun LazyListScope.section(name: String, list: List<PageFind>, picked: List<String>, from: PageOrigin?, onPick: (String) -> Unit, trailing: @Composable (PageFind) -> Unit) {
    if (list.isEmpty()) return
    item("head:$name") { SectionHeader("$name · ${list.size}") }
    items(list, { "${it.kind}:${it.url}" }) { f ->
        val on = f.url in picked
        val title = breaking(shown(f.name)).ifEmpty { Addresses.host(f.url) }
        val detail = listOfNotNull(f.label?.takeIf { f.kind != FindKind.VIDEO_PAGE }?.let { beside(shown(it), shown(f.name)) }, f.size?.let { formatBytes(it) }, if (Addresses.isWeb(f.url)) Addresses.host(f.url) else t("Torrent")).joinToString(" · ")
        ListRow(
            title, Modifier.testTag("browser.find.${f.kind.name.lowercase()}"), detail = detail, selected = on, titleLines = 2, detailLines = 1,
            leading = { FindPicture(f, from) },
            trailing = { trailing(f) },
        ) { onPick(f.url) }
    }
}

/** The mark of one row, or what became of it when it was downloaded already: looking, the percents, open. */
@Composable
private fun Took(browser: Browser, f: PageFind, on: Boolean) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val doer = rememberDoer()
    val items by app.store.items.collectAsStateWithLifecycle()
    val id = browser.catcher.begun[f.url]
    val item = id?.let { items[it] }?.takeIf { !it.trashed }
    val c = Prism.colors
    val name = shown(f.name)
    when {
        id == "" -> Box(Modifier.size(48.dp).semantics { contentDescription = t("Finding out…") }, Alignment.Center) { Spinner(20.dp) }
        item == null || on -> CheckMark(if (on) ToggleableState.On else ToggleableState.Off)
        item.status == Status.COMPLETED -> PrismButton(t("Open"), { doer.open(item) }, kind = ButtonKind.Ghost, small = true)
        else -> {
            val p by app.store.progress(item.id).collectAsStateWithLifecycle()
            val part = numbers(item, p).fraction
            val state = brief(item, p?.steady())
            Box(
                Modifier.defaultMinSize(56.dp, 48.dp).press(Radii.control) { nav.open("item", "id" to item.id) }.semantics(mergeDescendants = true) { contentDescription = "$name, $state" },
                Alignment.Center,
            ) {
                if (item.status == Status.FAILED) Icon("status-error", null, size = 22.dp, tint = c.danger)
                else Text(part?.let { formatPercent(it * 100.0) } ?: "…", style = Prism.type.smallStrong, color = c.accent, maxLines = 1)
            }
        }
    }
}

/** Long file names turn to the next line after a part of them, not inside "mp4". */
internal fun breaking(name: String) = name.replace(Regex("(?<=[_-])(?=.)|(?<=.)(?=\\.\\w+$)"), "\u200B")

/** What can be done with a link or a picture that was held. */
@Composable
internal fun HeldSheet() {
    val browser = rememberBrowser()
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val context = LocalContext.current
    val close = { nav.close(entry) }
    val held = remember { browser.held }
    LaunchedEffect(held) { if (held == null) close() }
    if (held == null) return
    fun then(block: () -> Unit) {
        close()
        block()
    }
    val link = held.link
    val picture = held.picture
    val private = held.tab.private
    SheetBody(held.text?.let(::shown)?.ifEmpty { null } ?: link?.let { Addresses.fileName(it) } ?: t("Picture"), close) {
        Text((link ?: picture).orEmpty().take(300), Modifier.padding(start = 20.dp, end = 20.dp, bottom = 8.dp), style = Prism.type.mono, color = Prism.colors.text3, maxLines = 3)
        if (link != null) Group(buildList {
            if (Addresses.isWeb(link)) {
                add { ListRow(t("Open in a new tab"), Modifier.testTag("browser.held.tab"), icon = "tabs") { then { browser.openBeside(link, held.tab, private, front = false) } } }
                if (!private && browser.vault.offered) add { ListRow(t("Open in a private tab"), icon = "private") { then { browser.openBeside(link, null, private = true, front = true) } } }
                add { ListRow(t("Download what the link leads to"), Modifier.testTag("browser.held.take"), icon = "download") { then { browser.catcher.take(held.tab, link, again = true) } } }
            } else if (Addresses.scheme(link) == "magnet") {
                add { ListRow(t("Download"), icon = "download") { then { browser.catcher.take(held.tab, link, again = true) } } }
            } else if (Addresses.mayLeave(link)) add { ListRow(t("Open in another app"), icon = "external") { then { browser.catcher.outside(held.tab, link, touched = true, sure = true) } } }
            // A picture written into its address can have megabytes, and the system ends an app that sends so much.
            if (link.length < LONGEST) add { ListRow(t("Copy link"), icon = "copy") { then { browser.copy(link.removePrefix("mailto:").removePrefix("tel:")) } } }
            if (link.length < LONGEST) add { ListRow(t("Share link"), icon = "share") { then { share(context, link, held.text) } } }
        })
        if (picture != null) Group(buildList {
            add { ListRow(t("Download picture"), Modifier.testTag("browser.held.picture"), icon = "images") { then { browser.catcher.picture(held.tab, picture) } } }
            if (Addresses.isWeb(picture)) {
                add { ListRow(t("Open picture in a new tab"), icon = "external") { then { browser.openBeside(picture, held.tab, private, front = true) } } }
                add { ListRow(t("Copy the picture's address"), icon = "copy") { then { browser.copy(picture) } } }
            }
        })
    }
}

/**
 * What the words of a link say beyond the name of its file, which stands above them already: of
 * "Installer Prism_x64.exe" only "Installer". Short, so that the site behind it is still seen.
 */
internal fun beside(label: String, name: String): String? {
    val left = label.replace(name, " ").split(" · ").map { it.replace(Regex("\\s+"), " ").trim(' ', '-', '–', '|', ':', ',') }.filter { it.isNotEmpty() }.joinToString(" · ")
    if (left.none { it.isLetterOrDigit() } || left == name) return null
    return if (left.length <= 34) left else left.take(34).substringBeforeLast(' ').trimEnd(' ', ',', '·', '-') + "…"
}
