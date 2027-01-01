package app.prism.mobile.feature.tube

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import app.prism.mobile.LocalApp
import app.prism.mobile.PrismApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.Chip
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.Menu
import app.prism.mobile.components.MenuItem
import app.prism.mobile.components.PageHeader
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SearchField
import app.prism.mobile.components.Skeleton
import app.prism.mobile.components.Text
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.TubeAlbumPage
import app.prism.mobile.core.ffi.TubeChannelPage
import app.prism.mobile.core.ffi.TubeChannelTab
import app.prism.mobile.core.ffi.TubeItem
import app.prism.mobile.core.ffi.TubeOwnKind
import app.prism.mobile.core.ffi.TubeShelf
import app.prism.mobile.core.ffi.TubeStored
import app.prism.mobile.format.formatDuration
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlinx.coroutines.delay

// ----- a channel ------------------------------------------------------------------------------------

private val TABS = mapOf(
    TubeChannelTab.HOME to tk("Home"), TubeChannelTab.VIDEOS to tk("Videos"), TubeChannelTab.SHORTS to tk("Shorts"),
    TubeChannelTab.LIVE to tk("Live"), TubeChannelTab.PLAYLISTS to tk("Playlists"),
)

private class ChannelModel(private val app: PrismApp, private val id: String) : ViewModel() {
    var tab by mutableStateOf(TubeChannelTab.VIDEOS)
        private set
    private val asks = mutableStateMapOf<TubeChannelTab, Ask<TubeChannelPage>>()
    private val lists = HashMap<TubeChannelTab, Pages>()

    /** The head of the channel stays while another tab loads. */
    var head by mutableStateOf<TubeChannelPage?>(null)
        private set
    val found = Pages(viewModelScope, app)
    var asked by mutableStateOf("")
        private set
    var finding by mutableStateOf<Ask<Unit>?>(null)
        private set

    fun pages(of: TubeChannelTab = tab) = lists.getOrPut(of) { Pages(viewModelScope, app) }
    fun ask(of: TubeChannelTab = tab) = asks.getOrPut(of) {
        Ask(viewModelScope) {
            app.core.call { it.tubeChannel(id, of) }.also { p ->
                pages(of).reset(p.items, p.next)
                if (head == null) head = p
            }
        }
    }

    fun show(t: TubeChannelTab) {
        tab = t
        ask(t).start()
    }

    fun find(words: String) {
        if (words == asked) return
        asked = words
        if (words.isBlank()) {
            finding = null
            return
        }
        found.reset(emptyList(), null)
        finding = Ask(viewModelScope) { app.core.call { it.tubeChannelSearch(id, words) }.let { if (asked == words) found.reset(it.items, it.next) } }.also { it.start() }
    }
}

@Composable
internal fun ChannelScreen(id: String, name: String?) {
    val app = LocalApp.current
    val model = viewModel { ChannelModel(app, id) }
    val go = rememberGoing()
    val wide = isWide()
    LaunchedEffect(Unit) { model.ask().start() }
    var searching by rememberSaveable { mutableStateOf(false) }
    var words by rememberSaveable { mutableStateOf("") }
    LaunchedEffect(words, searching) {
        delay(350)
        model.find(if (searching) words.trim() else "")
    }
    val head = model.head
    val ask = model.ask()
    val finding = model.finding
    val pages = if (finding != null) model.found else model.pages()
    TubeGrid(rememberLazyGridState(), onEnd = { pages.more() }) {
        full("title") {
            PageHeader(head?.channel?.name?.clean() ?: name?.clean() ?: t("Channel")) {
                IconButton("search", t("Search in this channel"), { searching = !searching; words = "" }, selected = searching, filled = true, size = 44.dp)
            }
        }
        if (head != null) full("head") { ChannelHead(head) }
        if (searching) full("words") { SearchField(words, { words = it }, t("Search in this channel"), Modifier.padding(horizontal = 20.dp, vertical = 8.dp)) }
        else if (head != null) full("tabs") {
            Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(8.dp)) {
                val tabs = head.tabs.filter { it != TubeChannelTab.HOME }.ifEmpty { listOf(TubeChannelTab.VIDEOS) }
                for (tab in tabs) Chip(t(TABS.getValue(tab)), tab == model.tab, { model.show(tab) })
            }
        }
        val problem: Problem? = if (finding != null) finding.problem else ask.problem
        val waits = if (finding != null) finding.value == null else ask.value == null
        when {
            problem != null -> full("failed") { Failed(problem) { (finding ?: ask).again() } }
            waits -> full("wait") { ClipSkeletons(5) }
            pages.items.isEmpty() -> full("none") { EmptyState("play", if (finding != null) t("Nothing found") else t("Nothing here yet")) }
            else -> {
                if (finding == null && model.tab == TubeChannelTab.SHORTS) shorts(pages.items, go, wide) else rows(pages.items, go, wide, by = false)
                end(pages)
            }
        }
    }
}

@Composable
private fun ChannelHead(p: TubeChannelPage) {
    val c = Prism.colors
    Column(Modifier.fillMaxWidth()) {
        p.banner?.let { Cover(it.large, "play", Modifier.padding(horizontal = 20.dp, vertical = 6.dp).fillMaxWidth().aspectRatio(if (isWide()) 8f else 5f), Radii.card) }
        Row(Modifier.padding(horizontal = 20.dp, vertical = 10.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
            Avatar(p.channel.avatar?.large, p.channel.name, 64.dp)
            Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
                p.channel.subscribersText?.let { Text(it, style = Prism.type.bodyMedium, maxLines = 2) }
                p.videoCountText?.let { Text(it, style = Prism.type.small, color = c.text2, maxLines = 1) }
            }
            SubscribeButton(p.channel.id, p.channel.name, p.channel.avatar?.small, main = true)
        }
        p.channel.description?.takeIf { it.isNotBlank() }?.let { LongText(it.trim(), Modifier.padding(horizontal = 20.dp, vertical = 4.dp)) }
    }
}

/** A few lines of a long text; a tap shows the rest. */
@Composable
internal fun LongText(text: String, modifier: Modifier = Modifier, lines: Int = 2) {
    var open by rememberSaveable { mutableStateOf(false) }
    Rich(if (open) text else text.replace(EMPTY_LINES, "\n"), modifier, maxLines = if (open) Int.MAX_VALUE else lines, onSeek = null, onClick = { open = !open })
}

// ----- playlists and albums -------------------------------------------------------------------------

/** The top of a playlist or an album: its cover, what it is and the buttons that play it. */
@Composable
private fun ListHead(
    picture: String?, square: Boolean, title: String, lines: List<String>, ready: Boolean, onPlay: () -> Unit, onShuffle: () -> Unit,
    onDownload: (() -> Unit)?, more: (@Composable () -> Unit)? = null,
) {
    val c = Prism.colors
    Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 6.dp), Arrangement.spacedBy(14.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically) {
            Cover(picture, if (square) "music" else "playlist", if (square) Modifier.size(120.dp) else Modifier.width(152.dp).aspectRatio(16 / 9f), RoundedCornerShape(18.dp), if (square) "type-audio" else "type-video")
            Column(Modifier.weight(1f), Arrangement.spacedBy(3.dp)) {
                Text(title, style = Prism.type.h3, maxLines = 3)
                for (l in lines) if (l.isNotBlank()) Text(l, style = Prism.type.small, color = c.text2, maxLines = 2)
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            PrismButton(t("Play all"), onPlay, Modifier.weight(1f), icon = "play", enabled = ready)
            IconButton("shuffle", t("Shuffle"), onShuffle, enabled = ready, filled = true, size = 48.dp)
            if (onDownload != null) IconButton("download", t("Download all"), onDownload, enabled = ready, filled = true, size = 48.dp)
            more?.invoke()
        }
    }
}

private class PlaylistModel(private val app: PrismApp, id: String, music: Boolean) : ViewModel() {
    val pages = Pages(viewModelScope, app)
    val ask = Ask(viewModelScope) { app.core.call { if (music) it.tubeMusicPlaylist(id) else it.tubePlaylist(id) }.also { p -> pages.reset(p.items, p.next) } }
}

@Composable
internal fun PlaylistScreen(id: String, name: String?, music: Boolean) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val model = viewModel { PlaylistModel(app, id, music) }
    val go = rememberGoing()
    val wide = isWide()
    LaunchedEffect(Unit) { model.ask.start() }
    val page = model.ask.value
    val all = remember(model.pages.items) { model.pages.items.mapNotNull { it.clip()?.video } }
    TubeGrid(rememberLazyGridState(), onEnd = { model.pages.more() }) {
        full("title") { PageHeader(t("Playlist")) }
        val problem = model.ask.problem
        when {
            page == null && problem != null -> full("failed") { Failed(problem) { model.ask.again() } }
            page == null -> full("wait") { ClipSkeletons(6) }
            else -> {
                full("head") {
                    ListHead(
                        page.thumbnail.large, all.firstOrNull()?.music == true, page.title.ifBlank { name.orEmpty() }.clean(),
                        listOfNotNull(page.channel?.name?.clean(), page.countText ?: page.count?.let { t("{count} videos", "count" to it.toInt(), count = it.toLong()) }), all.isNotEmpty(),
                        onPlay = { app.playAll(all, go) }, onShuffle = { app.playAll(all.shuffled(), go) },
                        onDownload = { nav.open("add", "url" to "https://www.youtube.com/playlist?list=$id") },
                    )
                }
                page.description?.takeIf { it.isNotBlank() }?.let { full("text") { LongText(it.trim(), Modifier.padding(horizontal = 20.dp, vertical = 6.dp)) } }
                itemsIndexed(model.pages.items, key = { _, i -> i.key }, contentType = { _, i -> i::class }) { _, item ->
                    ItemRow(item, go, if (wide && item is TubeItem.Video) Modifier.padding(10.dp) else Modifier, wide && item is TubeItem.Video) { all }
                }
                if (model.pages.items.isEmpty()) full("none") { EmptyState("playlist", t("The playlist is empty")) }
                end(model.pages)
            }
        }
    }
}

/** From the first one: songs in the small player, videos on their page. */
internal fun PrismApp.playAll(all: List<TubeStored>, go: Going) {
    val first = all.firstOrNull() ?: return
    if (all.all { it.music }) playSongs(all) else go.play(first, all)
}

private class AlbumModel(private val app: PrismApp, id: String) : ViewModel() {
    val ask = Ask(viewModelScope) { app.core.call { it.tubeAlbum(id) }.also { a: TubeAlbumPage -> app.tube.knowIds(a.songs.map { it.id }) } }
}

@Composable
internal fun AlbumScreen(id: String, name: String?) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val model = viewModel { AlbumModel(app, id) }
    val wide = isWide()
    val go = rememberGoing()
    LaunchedEffect(Unit) { model.ask.start() }
    val page = model.ask.value
    // The songs of an album come without its cover.
    val songs = remember(page) { page?.songs.orEmpty().map { s -> s.stored().let { if (it.thumbnail.isBlank()) it.copy(thumbnail = page!!.album.thumbnail.small) else it } } }
    TubeGrid(rememberLazyGridState()) {
        full("title") { PageHeader(t("Album")) }
        val problem = model.ask.problem
        when {
            page == null && problem != null -> full("failed") { Failed(problem) { model.ask.again() } }
            page == null -> full("wait") { ClipSkeletons(5) }
            else -> {
                full("head") {
                    ListHead(
                        page.album.thumbnail.large, true, page.album.title.ifBlank { name.orEmpty() }.clean(),
                        listOfNotNull(page.album.artists.names(), listOfNotNull(page.album.typeText, page.album.year).joinToString(" · "), page.summaryText?.clean()), songs.isNotEmpty(),
                        onPlay = { app.playSongs(songs) }, onShuffle = { app.playSongs(songs, shuffled = true) },
                        onDownload = page.playlistId?.let { list -> { nav.open("add", "url" to "https://music.youtube.com/playlist?list=$list") } },
                    )
                }
                itemsIndexed(songs, key = { i, s -> "$i:${s.id}" }, span = { _, _ -> ALL() }, contentType = { _, _ -> "song" }) { i, s ->
                    SongRow(Clip(s), { app.playSongs(songs, i) }, { go.more(s) }, if (wide) Modifier.bleed(HALF) else Modifier, number = i + 1)
                }
                page.description?.takeIf { it.isNotBlank() }?.let { full("text") { LongText(it.trim(), Modifier.padding(horizontal = 20.dp, vertical = 14.dp), 3) } }
                page.shelves.filter { it.items.isNotEmpty() }.forEachIndexed { i, s -> full("shelf:$i") { ShelfOf(s, go) } }
            }
        }
    }
}

@Composable
private fun ShelfOf(s: TubeShelf, go: Going) = Column {
    if (s.title.isNotBlank()) ShelfTitle(s.title.clean())
    ShelfRow(s.items, go)
}

// ----- an artist and a genre ------------------------------------------------------------------------

private class ArtistModel(private val app: PrismApp, id: String) : ViewModel() {
    val ask = Ask(viewModelScope) { app.core.call { it.tubeArtist(id) }.also { a -> a.shelves.forEach { app.tube.know(it.items) } } }
}

@Composable
internal fun ArtistScreen(id: String, name: String?) {
    val app = LocalApp.current
    val model = viewModel { ArtistModel(app, id) }
    val go = rememberGoing()
    LaunchedEffect(Unit) { model.ask.start() }
    val page = model.ask.value
    TubeGrid(rememberLazyGridState()) {
        full("title") { PageHeader(page?.artist?.name?.clean() ?: name?.clean().orEmpty()) }
        val problem = model.ask.problem
        when {
            page == null && problem != null -> full("failed") { Failed(problem) { model.ask.again() } }
            page == null -> full("wait") { Column { ShelfSkeleton(); ShelfSkeleton() } }
            else -> {
                full("head") {
                    Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(16.dp), Alignment.CenterVertically) {
                        Avatar(page.artist.thumbnail.large, page.artist.name, 92.dp)
                        Column(Modifier.weight(1f), Arrangement.spacedBy(8.dp)) {
                            page.artist.audienceText?.let { Text(it, style = Prism.type.small, color = Prism.colors.text2, maxLines = 2) }
                            SubscribeButton(page.artist.id, page.artist.name, page.artist.thumbnail.small, main = true)
                        }
                    }
                }
                page.shelves.filter { it.items.isNotEmpty() }.forEachIndexed { i, s -> full("shelf:$i") { ShelfOf(s, go) } }
                page.description?.takeIf { it.isNotBlank() }?.let { full("text") { LongText(it.trim(), Modifier.padding(horizontal = 20.dp, vertical = 14.dp), 4) } }
            }
        }
    }
}

private class GenreModel(private val app: PrismApp, id: String) : ViewModel() {
    val ask = Ask(viewModelScope) { app.core.call { it.tubeGenre(id) }.filter { it.items.isNotEmpty() }.onEach { app.tube.know(it.items) } }
}

@Composable
internal fun GenreScreen(id: String, name: String?) {
    val app = LocalApp.current
    val model = viewModel { GenreModel(app, id) }
    val go = rememberGoing()
    LaunchedEffect(Unit) { model.ask.start() }
    TubeGrid(rememberLazyGridState()) {
        full("title") { PageHeader(name?.clean().orEmpty()) }
        val problem = model.ask.problem
        val shelves = model.ask.value
        when {
            shelves == null && problem != null -> full("failed") { Failed(problem) { model.ask.again() } }
            shelves == null -> full("wait") { Column { ShelfSkeleton(); ShelfSkeleton() } }
            shelves.isEmpty() -> full("none") { EmptyState("music", t("Nothing here yet")) }
            else -> shelves.forEachIndexed { i, s -> full("shelf:$i") { ShelfOf(s, go) } }
        }
    }
}

// ----- own playlists --------------------------------------------------------------------------------

private class OwnModel(private val app: PrismApp, private val id: String) : ViewModel() {
    var videos by mutableStateOf<List<TubeStored>?>(null)

    suspend fun read() = app.core.told { core -> core.tubeOwnPlaylistVideos(id).let { videos = it; app.tube.knowIds(it.map(TubeStored::id)) } }
}

@Composable
internal fun OwnPlaylistScreen(id: String) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val model = viewModel { OwnModel(app, id) }
    val wide = isWide()
    val go = rememberGoing()
    val lib = app.tube
    LaunchedEffect(lib.version) { model.read() }
    val list = lib.playlists.firstOrNull { it.id == id }
    var menu by remember { mutableStateOf(false) }
    var naming by rememberSaveable { mutableStateOf(false) }
    val videos = model.videos
    TubeGrid(rememberLazyGridState()) {
        full("title") {
            PageHeader(list?.label() ?: t("Playlist")) {
                if (list?.kind == TubeOwnKind.OWN) Box {
                    IconButton("more-vertical", t("More"), { menu = true }, filled = true, size = 44.dp)
                    Menu(menu, { menu = false }) {
                        MenuItem(t("Rename"), { menu = false; naming = true }, "rename")
                        MenuItem(t("Delete"), {
                            menu = false
                            nav.close(entry)
                            app.actions.run { core ->
                                core.tubeDeletePlaylist(id)
                                app.scope.launchMain { app.messages.undo(t("Playlist deleted: {name}", "name" to list.name.clean())) { app.actions.run { it.tubeRestorePlaylist(id) } } }
                            }
                        }, "trash", danger = true)
                    }
                }
            }
        }
        when {
            videos == null -> full("wait") { ClipSkeletons(5) }
            videos.isEmpty() -> full("none") { EmptyState(list?.kind?.icon ?: "playlist", t("The playlist is empty"), detail = t("Open More at any video or song and choose Save to playlist.")) }
            else -> {
                full("head") {
                    ListHead(
                        pictureOf(videos.first()), videos.all { it.music }, list?.label().orEmpty(),
                        listOfNotNull(t("{count} videos", "count" to videos.size, count = videos.size.toLong()), list?.duration?.toLong()?.takeIf { it > 0 }?.let { formatDuration(it) }), true,
                        onPlay = { app.playAll(videos, go) }, onShuffle = { app.playAll(videos.shuffled(), go) }, onDownload = null,
                    )
                }
                itemsIndexed(videos, key = { _, v -> v.id }, span = { _, _ -> ALL() }, contentType = { _, _ -> "clip" }) { i, v ->
                    ClipRow(Clip(v), { go.play(v, videos) }, null, if (wide) Modifier.bleed(HALF) else Modifier, trailing = { OwnMenu(id, videos, i, v, go) })
                }
            }
        }
    }
    if (naming && list != null) NameDialog(t("Rename"), list.name, t("Rename"), { naming = false }) { name -> app.actions.run { it.tubeRenamePlaylist(id, name) } }
}

/** What can be done with a row of an own playlist: its place in it, or out of it. */
@Composable
private fun OwnMenu(id: String, videos: List<TubeStored>, i: Int, v: TubeStored, go: Going) {
    val app = LocalApp.current
    var open by remember { mutableStateOf(false) }
    Box {
        IconButton("more-vertical", t("More"), { open = true }, iconSize = 20.dp, size = 40.dp)
        Menu(open, { open = false }) {
            if (i > 0) MenuItem(t("Move up"), { open = false; app.actions.run { it.tubeMoveInPlaylist(id, v.id, (i - 1).toUInt()) } }, "arrow-up")
            if (i < videos.lastIndex) MenuItem(t("Move down"), { open = false; app.actions.run { it.tubeMoveInPlaylist(id, v.id, (i + 1).toUInt()) } }, "arrow-down")
            MenuItem(t("Remove from the playlist"), {
                open = false
                app.actions.run { core ->
                    core.tubeRemoveFromPlaylist(id, listOf(v.id))
                    app.scope.launchMain { app.messages.undo(t("Removed: {name}", "name" to v.title.clean())) { app.actions.run { it.tubeAddToPlaylist(id, listOf(v), i.toUInt()) } } }
                }
            }, "close")
            MenuItem(t("More"), { open = false; go.more(v) }, "more")
        }
    }
}
