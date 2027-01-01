package app.prism.mobile.feature.tube

import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyGridItemSpanScope
import androidx.compose.foundation.lazy.grid.LazyGridScope
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import app.prism.mobile.LocalApp
import app.prism.mobile.PrismApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.Chip
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.ErrorState
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.PageHeader
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SectionHeader
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Spinner
import app.prism.mobile.components.Text
import app.prism.mobile.components.fixable
import app.prism.mobile.components.press
import app.prism.mobile.components.rememberFix
import app.prism.mobile.core.Problem
import app.prism.mobile.core.Via
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Notice
import app.prism.mobile.core.ffi.TubeDiscover
import app.prism.mobile.core.ffi.TubeItem
import app.prism.mobile.core.ffi.TubeShelf
import app.prism.mobile.core.ffi.TubeVideo
import app.prism.mobile.core.ffi.tubeTarget
import app.prism.mobile.core.tr
import app.prism.mobile.feature.browser.AccountCard
import app.prism.mobile.feature.browser.accountOn
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalSpace
import app.prism.mobile.nav.LocalWindow
import app.prism.mobile.nav.Width
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filter

/** The parts of the first page, in the order of their buttons. */
internal enum class Part(val label: String, val icon: String) {
    New(tk("Home"), "play"),
    Music(tk("Music"), "music"),
    Subscriptions(tk("Subscriptions"), "user"),
    Playlists(tk("Playlists"), "playlist"),
    History(tk("History"), "history"),
    Saved(tk("Downloaded"), "download"),
}

/** What the first page reads from YouTube. It stays while Prism Tube is open. */
internal class TubeHome(private val app: PrismApp) : ViewModel() {
    val saved = Ask(viewModelScope) { app.core.call { it.tubeSavedFeed() }.also { l -> app.tube.knowIds(l.map(TubeVideo::id)) } }
    val feed = Ask(viewModelScope, 90_000) { app.core.call { it.tubeFeed(null, false) }.also { f -> app.tube.knowIds(f.videos.map(TubeVideo::id)) } }
    val fresh = Ask(viewModelScope, 90_000) { app.core.call { it.tubeFeed(null, true) } }
    val forYou = Ask(viewModelScope) { app.core.call { it.tubeRecommendations(emptyList()) }.also { l -> app.tube.knowIds(l.map(TubeVideo::id)) } }
    val genres = Ask(viewModelScope) { app.core.call { it.tubeGenres() } }
    private val pages = TubeDiscover.entries.associateWith { page ->
        Ask(viewModelScope) { app.core.call { it.tubeDiscover(page) }.filter { it.items.isNotEmpty() }.onEach { s -> app.tube.know(s.items) } }
    }

    fun discover(page: TubeDiscover): Ask<List<TubeShelf>> = pages.getValue(page)

    /** The connection is back: what failed is asked again. */
    fun again() = (pages.values + feed + forYou + genres).forEach { if (it.problem != null) it.again() }
}

/** How long lists of Prism Tube stand: rows on a phone, cards side by side on a wide window. */
@Composable
internal fun TubeGrid(state: LazyGridState, modifier: Modifier = Modifier, onEnd: (() -> Unit)? = null, content: LazyGridScope.() -> Unit) {
    val space = LocalSpace.current
    val way = LocalLayoutDirection.current
    val wide = isWide()
    val edge = if (wide) HALF else 0.dp
    if (onEnd != null) LaunchedEffect(state, onEnd) {
        snapshotFlow { state.layoutInfo.let { i -> i.totalItemsCount to (i.visibleItemsInfo.lastOrNull()?.index ?: 0) } }.distinctUntilChanged().filter { (all, last) -> all > 0 && last >= all - 6 }.collect { onEnd() }
    }
    LazyVerticalGrid(
        if (wide) GridCells.Adaptive(272.dp) else GridCells.Fixed(1), modifier.fillMaxSize(), state,
        contentPadding = PaddingValues(space.calculateLeftPadding(way) + edge, space.calculateTopPadding(), space.calculateRightPadding(way) + edge, space.calculateBottomPadding() + 8.dp),
        content = content,
    )
}

@Composable
internal fun isWide(): Boolean = LocalWindow.current.width != Width.Compact

internal val ALL: LazyGridItemSpanScope.() -> GridItemSpan = { GridItemSpan(maxLineSpan) }

/** An item over the whole width. Cards of a wide window have half of the margin around them, the other half is the grid's: here it is taken back. */
internal fun LazyGridScope.full(key: String, content: @Composable () -> Unit) = item(key, ALL, contentType = key.substringBefore(':')) {
    Box(if (isWide()) Modifier.bleed(HALF) else Modifier) { content() }
}

internal val HALF = 10.dp

/** The empty margin a page has on a wide window. A row that goes to the side runs through it to the edge, its first card stays under the title. */
@Composable
internal fun sideRoom(): Dp = LocalSpace.current.calculateLeftPadding(LocalLayoutDirection.current)

@Composable
internal fun Modifier.toEdges(): Modifier = sideRoom().let { if (it > 0.dp) bleed(it) else this }

internal fun Modifier.bleed(by: Dp) = layout { m, c ->
    val more = by.roundToPx()
    val p = m.measure(c.copy(minWidth = 0, maxWidth = c.maxWidth + 2 * more))
    layout(c.maxWidth, p.height) { p.place(-more, 0) }
}

/** Videos and what else a list holds, as rows or cards. */
internal fun LazyGridScope.rows(items: List<TubeItem>, go: Going, wide: Boolean, by: Boolean = true) = itemsIndexed(
    items, key = { _, i -> i.key }, span = { _, i -> if (wide && i !is TubeItem.Video) GridItemSpan(maxLineSpan) else GridItemSpan(1) }, contentType = { _, i -> i::class },
) { _, item -> ItemRow(item, go, if (wide && item is TubeItem.Video) Modifier.padding(horizontal = 10.dp, vertical = 10.dp) else if (wide) Modifier.bleed(HALF) else Modifier, wide, by) }

/** Short videos side by side, for a list of nothing else. */
internal fun LazyGridScope.shorts(items: List<TubeItem>, go: Going, wide: Boolean) {
    val across = if (wide) 5 else 2
    val rows = items.filterIsInstance<TubeItem.Video>().chunked(across)
    items(rows.size, key = { "s:" + rows[it].first().v1.id }, span = { ALL() }, contentType = { "shorts" }) { r ->
        Row(Modifier.fillMaxWidth().padding(horizontal = if (wide) 10.dp else 20.dp, vertical = 6.dp), Arrangement.spacedBy(12.dp)) {
            for (v in rows[r]) {
                val clip = v.v1.clip()
                ShortCard(clip, { go.play(clip.video) }, { go.more(clip.video) }, Modifier.weight(1f))
            }
            repeat(across - rows[r].size) { Box(Modifier.weight(1f)) }
        }
    }
}

/** The end of a list: more is coming, or why it isn't. */
internal fun LazyGridScope.end(pages: Pages) {
    if (pages.busy) full("busy") { Box(Modifier.fillMaxWidth().padding(20.dp), Alignment.Center) { Spinner() } }
    else pages.problem?.let { p -> full("failed") { ErrorLine(p.online(), Modifier.padding(20.dp), rememberFix { pages.more() }) } }
}

/**
 * With a connection the way out is another try: a slow answer isn't a matter of the phone's
 * settings. Prism Browser helps only with a [page] to open.
 */
internal fun Problem.online(page: String? = null): Problem =
    fixable(null).let { if (it.fix == Fix.NETWORK_SETTINGS || it.fix == Fix.OPEN_BROWSER && page == null) it.copy(fix = Fix.RETRY) else it }

@Composable
internal fun Failed(problem: Problem, modifier: Modifier = Modifier, again: () -> Unit) = ErrorState(problem.online(), modifier, rememberFix { again() })

/** The field that leads to the search. It only looks like one: the search has its own page. */
@Composable
internal fun SearchDoor(hint: String, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val c = Prism.colors
    Row(
        modifier.padding(horizontal = 20.dp).fillMaxWidth().testTag("tube.search").press(Radii.button, shrink = false, onClick = onClick)
            .background(c.control, Radii.button).border(1.dp, c.line, Radii.button).heightIn(min = 52.dp).padding(horizontal = 16.dp).semantics { contentDescription = hint },
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        Icon("search", null, size = 20.dp, tint = c.text3)
        Text(hint, style = Prism.type.body, color = c.text3, maxLines = 1)
    }
}

/** The first page of Prism Tube. [url]: an address of YouTube to open over it. */
@Composable
fun TubeScreen(url: String?) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val model = viewModel { TubeHome(app) }
    var part by rememberSaveable { mutableStateOf(Part.New) }
    var opened by rememberSaveable { mutableStateOf(false) }
    var finding by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(url) {
        if (url == null || opened) return@LaunchedEffect
        opened = true
        val target = tubeTarget(url) ?: return@LaunchedEffect
        val at = target.route()
        if (at != null) return@LaunchedEffect nav.open(at)
        finding = true
        try {
            app.core.call { it.tubeResolve(url) }.route()?.let(nav::open)
        } catch (e: Exception) {
            app.messages.problem(Problem.of(e))
        } finally {
            finding = false
        }
    }
    val via by app.monitors.via.collectAsStateWithLifecycle()
    LaunchedEffect(via) { if (via != Via.None) model.again() }
    LifecycleResumeEffect(Unit) {
        app.tube.read()
        app.tube.mark()
        onPauseOrDispose { }
    }
    // One row of buttons for all parts, moved so the chosen one is whole.
    val chips = rememberScrollState()
    LaunchedEffect(part, chips.maxValue) { if (chips.maxValue in 1 until Int.MAX_VALUE) chips.animateScrollTo(chips.maxValue * part.ordinal / Part.entries.lastIndex) }
    // Each part keeps its place.
    val lists = Part.entries.associateWith { rememberLazyGridState() }
    val go = rememberGoing()
    val wide = isWide()
    val head: LazyGridScope.() -> Unit = {
        full("title") { TubeHead(finding) }
        full("parts") { Parts(part, chips) { part = it } }
        if (via == Via.None) full("offline") { OfflineLine(Modifier.padding(horizontal = 20.dp, vertical = 8.dp)) }
        app.tube.notice?.let { n -> full("notice") { LibraryNotice(n) } }
    }
    val state = lists.getValue(part)
    when (part) {
        Part.New -> HomePart(model, state, go, wide, head) { part = it }
        Part.Music -> MusicPart(model, state, go, head)
        Part.Subscriptions -> SubscriptionsPart(model, state, go, wide, head)
        Part.Playlists -> PlaylistsPart(state, head)
        Part.History -> HistoryPart(state, go, wide, head)
        Part.Saved -> SavedPart(state, go, wide, head)
    }
}

@Composable
private fun TubeHead(busy: Boolean) {
    val nav = LocalNav.current
    PageHeader(t("Prism Tube")) {
        if (busy) Spinner(20.dp)
        IconButton("search", t("Search videos and music"), { nav.open(SEARCH) }, Modifier.testTag("tube.search"), filled = true, size = 44.dp)
        IconButton("settings", t("Settings"), { nav.open("settings", "at" to "prismTube") }, filled = true, size = 44.dp)
    }
}

@Composable
private fun Parts(now: Part, scroll: ScrollState, pick: (Part) -> Unit) {
    Row(Modifier.fillMaxWidth().horizontalScroll(scroll).padding(horizontal = 20.dp, vertical = 6.dp), Arrangement.spacedBy(8.dp)) {
        for (p in Part.entries) Chip(t(p.label), p == now, { pick(p) }, icon = p.icon)
    }
}

@Composable
internal fun OfflineLine(modifier: Modifier = Modifier) {
    val c = Prism.colors
    Row(modifier.fillMaxWidth().background(c.warning.copy(alpha = 0.12f), Radii.button).padding(horizontal = 14.dp, vertical = 12.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
        Icon("wifi", null, size = 20.dp, tint = c.warning)
        Text(t("You're offline. What you downloaded still plays, the rest needs a connection."), Modifier.weight(1f), style = Prism.type.small)
    }
}

@Composable
private fun LibraryNotice(n: Notice) {
    val app = LocalApp.current
    ErrorLine(Problem(n.text, n.fix), Modifier.padding(horizontal = 20.dp, vertical = 8.dp), rememberFix { app.actions.run { it.tubeReopen() } })
}

/** A title of a shelf with a way to the whole of it. */
@Composable
internal fun ShelfTitle(text: String, action: String? = null, onAction: () -> Unit = {}) {
    SectionHeader(text, Modifier.padding(top = 14.dp), action = if (action == null) null else ({ PrismButton(action, onAction, kind = ButtonKind.Ghost, small = true) }))
}

private fun LazyGridScope.shelves(id: String, ask: Ask<List<TubeShelf>>, go: Going, skip: String? = null, most: Int = 4) {
    val got = ask.value
    if (got == null) {
        full("$id:wait") {
            LaunchedEffect(Unit) { ask.start() }
            val p = ask.problem
            val via by LocalApp.current.monitors.via.collectAsStateWithLifecycle()
            // Without a connection the line at the top says it for all of them.
            if (p == null) ShelfSkeleton() else if (via != Via.None) ErrorLine(p.online(), Modifier.padding(horizontal = 20.dp, vertical = 12.dp), rememberFix { ask.again() })
        }
        return
    }
    got.take(most).forEachIndexed { i, shelf ->
        val items = shelf.items.filter { it.key != skip }
        if (items.isNotEmpty()) full("$id:$i") {
            Column {
                if (shelf.title.isNotBlank()) ShelfTitle(shelf.title.clean()) else Box(Modifier.heightIn(min = 14.dp))
                ShelfRow(items, go)
            }
        }
    }
}

@Composable
private fun HomePart(model: TubeHome, state: LazyGridState, go: Going, wide: Boolean, head: LazyGridScope.() -> Unit, to: (Part) -> Unit) {
    val lib = LocalApp.current.tube
    val nav = LocalNav.current
    val subs = lib.subscriptions
    val some = !subs.isNullOrEmpty()
    LaunchedEffect(some, subs?.size) {
        if (some) {
            model.saved.start()
            if (model.feed.value == null) model.feed.start() else model.feed.again()
        }
    }
    val seen = lib.history
    LaunchedEffect(seen.isNullOrEmpty()) { if (!seen.isNullOrEmpty()) model.forYou.start() }
    LaunchedEffect(seen) { seen?.let { l -> lib.knowIds(l.take(40).map { it.video.id }) } }
    val going = seen?.filter { !it.watched && !it.video.music && it.position > 15u && (it.video.duration ?: 0u) > it.position + 20u }.orEmpty().take(12)
    val news = (model.feed.value?.videos ?: model.saved.value).orEmpty()
    val hits = model.discover(TubeDiscover.HITS)
    val account = accountOn()
    TubeGrid(state) {
        head()
        if (account == null) return@TubeGrid
        if (account) full("account") { AccountCard(Modifier.padding(top = 10.dp)) }
        if (going.isNotEmpty()) full("going") {
            Column {
                ShelfTitle(t("Continue watching"), t("History")) { to(Part.History) }
                androidx.compose.foundation.lazy.LazyRow(Modifier.toEdges(), contentPadding = PaddingValues(horizontal = 20.dp + sideRoom()), horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                    items(going.size, key = { going[it].video.id }) { i ->
                        val clip = Clip(going[i].video)
                        SideCard(clip, { go.play(clip.video) }, { go.more(clip.video) })
                    }
                }
            }
        }
        if (some) {
            if (news.isEmpty()) {
                if (model.feed.problem != null) full("feed:failed") { ErrorLine(model.feed.problem!!.online(), Modifier.padding(20.dp), rememberFix { model.feed.again() }) }
                else full("feed:wait") { ClipSkeletons(4) }
            } else {
                full("feed:title") { ShelfTitle(t("New from your subscriptions"), t("Show all")) { to(Part.Subscriptions) } }
                val clips = news.take(if (wide) 8 else 6).map(TubeVideo::clip)
                clips.forEachIndexed { i, clip ->
                    item("feed:${clip.id}", contentType = if (i == 0 || wide) "card" else "row") {
                        if (wide) ClipCard(clip, { go.play(clip.video) }, { go.more(clip.video, clip.live) }, Modifier.padding(10.dp))
                        else if (i == 0) ClipCard(clip, { go.play(clip.video) }, { go.more(clip.video, clip.live) }, Modifier.padding(horizontal = 20.dp, vertical = 6.dp), big = true)
                        else ClipRow(clip, { go.play(clip.video) }, { go.more(clip.video, clip.live) })
                    }
                }
            }
        } else {
            // Without subscriptions the page opens with what the country watches.
            val first = hits.value?.firstNotNullOfOrNull { s -> s.items.firstNotNullOfOrNull { (it as? TubeItem.Video)?.v1 } }?.clip()
            if (first != null && !wide) full("hero") { ClipCard(first, { go.play(first.video) }, { go.more(first.video, first.live) }, Modifier.padding(start = 20.dp, end = 20.dp, top = 12.dp, bottom = 4.dp), big = true) }
            if (subs != null) full("import") { ImportCard(Modifier.padding(top = 20.dp)) { nav.open(IMPORT) } }
        }
        val mine = model.forYou.value.orEmpty()
        if (mine.isNotEmpty()) full("mine") {
            Column {
                ShelfTitle(t("Picked for you"))
                ShelfRow(mine.take(20).map { TubeItem.Video(it) }, go)
            }
        }
        val used = if (some || wide) null else hits.value?.firstNotNullOfOrNull { s -> s.items.firstOrNull { it is TubeItem.Video } }?.key
        shelves("hits", hits, go, used, 3)
        shelves("live", model.discover(TubeDiscover.LIVE), go, most = 2)
        shelves("sports", model.discover(TubeDiscover.SPORTS), go, most = 2)
        shelves("songs", model.discover(TubeDiscover.MUSIC), go, most = 3)
    }
}

/** The way to bring what the user has on YouTube. */
@Composable
internal fun ImportCard(modifier: Modifier = Modifier, onClick: () -> Unit) {
    val c = Prism.colors
    Row(
        modifier.padding(horizontal = 20.dp).fillMaxWidth().press(Radii.card, shrink = false, onClick = onClick).background(c.raised, Radii.card).border(1.dp, c.line, Radii.card).padding(16.dp),
        Arrangement.spacedBy(14.dp), Alignment.CenterVertically,
    ) {
        Box(Modifier.background(c.accentSoft, Radii.control).padding(10.dp)) { Icon("import", null, size = 22.dp, tint = c.accent) }
        Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
            Text(t("Bring your subscriptions"), style = Prism.type.bodyStrong)
            Text(t("From YouTube, NewPipe or FreeTube, without signing in"), style = Prism.type.small, color = c.text2)
        }
        Icon("chevron-right", null, size = 18.dp, tint = c.text3)
    }
}

@Composable
private fun MusicPart(model: TubeHome, state: LazyGridState, go: Going, head: LazyGridScope.() -> Unit) {
    val lib = LocalApp.current.tube
    val nav = LocalNav.current
    LaunchedEffect(Unit) { model.genres.start() }
    val again = lib.history?.filter { it.video.music }?.distinctBy { it.video.id }.orEmpty().take(12)
    TubeGrid(state) {
        head()
        full("door") { SearchDoor(t("Search songs, albums and artists"), Modifier.padding(top = 6.dp)) { nav.open(SEARCH, "music" to "1") } }
        if (again.isNotEmpty()) full("again") {
            Column {
                ShelfTitle(t("Listen again"))
                androidx.compose.foundation.lazy.LazyRow(Modifier.toEdges(), contentPadding = PaddingValues(horizontal = 20.dp + sideRoom()), horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                    items(again.size, key = { again[it].video.id }) { i -> again[i].video.let { v -> SquareCard(v.title, v.channelName, pictureOf(v), { go.play(v) }, width = 124.dp) } }
                }
            }
        }
        shelves("explore", model.discover(TubeDiscover.MUSIC_EXPLORE), go, most = 6)
        shelves("charts", model.discover(TubeDiscover.MUSIC_CHARTS), go, most = 6)
        model.genres.value?.takeIf { it.isNotEmpty() }?.let { all -> full("genres") { Genres(all) { nav.open(GENRE, "id" to it.id, "name" to it.title) } } }
    }
}

@Composable
private fun SubscriptionsPart(model: TubeHome, state: LazyGridState, go: Going, wide: Boolean, head: LazyGridScope.() -> Unit) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val subs = app.tube.subscriptions
    LaunchedEffect(subs?.size) {
        if (!subs.isNullOrEmpty()) {
            model.saved.start()
            if (model.feed.value == null) model.feed.start() else model.feed.again()
        }
    }
    // Drawn from what came last: asked anew, saved, or the first answer.
    val news = (model.fresh.value?.videos ?: model.feed.value?.videos ?: model.saved.value).orEmpty()
    val trouble = model.fresh.value?.problem ?: model.feed.value?.problem
    TubeGrid(state) {
        head()
        if (subs == null) {
            full("wait") { SkeletonRows(4) }
            return@TubeGrid
        }
        if (subs.isEmpty()) {
            full("none") { EmptyState("user", t("No subscriptions yet"), detail = t("Subscribe on the page of any channel, or bring what you have on YouTube."), action = t("Import from YouTube")) { nav.open(IMPORT) } }
            return@TubeGrid
        }
        full("channels") {
            androidx.compose.foundation.lazy.LazyRow(Modifier.toEdges().padding(vertical = 8.dp), contentPadding = PaddingValues(horizontal = 14.dp + sideRoom())) {
                items(subs.size, key = { subs[it].channelId }) { i ->
                    val s = subs[i]
                    Column(Modifier.widthIn(max = 84.dp).fillMaxWidth().press(Radii.control) { go.channel(s.channelId, s.name) }.padding(horizontal = 6.dp, vertical = 4.dp), Arrangement.spacedBy(6.dp), Alignment.CenterHorizontally) {
                        Avatar(s.avatar, s.name, 60.dp)
                        Text(s.name.clean(), style = Prism.type.caption, color = Prism.colors.text2, maxLines = 2, align = androidx.compose.ui.text.style.TextAlign.Center)
                    }
                }
                // Who has subscribed to somebody here may still want to bring the rest from YouTube.
                item("import") {
                    val c = Prism.colors
                    Column(Modifier.widthIn(max = 84.dp).press(Radii.control) { nav.open(IMPORT) }.padding(horizontal = 6.dp, vertical = 4.dp), Arrangement.spacedBy(6.dp), Alignment.CenterHorizontally) {
                        Box(Modifier.size(60.dp).background(c.accentSoft, CircleShape), Alignment.Center) { Icon("import", null, size = 24.dp, tint = c.accent) }
                        Text(t("Import"), style = Prism.type.caption, color = c.text2, maxLines = 1)
                    }
                }
            }
        }
        full("newest") {
            SectionHeader(t("Newest videos"), action = {
                if (model.fresh.busy || model.feed.busy) Box(Modifier.padding(14.dp)) { Spinner(20.dp) }
                else IconButton("retry", t("Refresh"), { model.fresh.again() }, iconSize = 20.dp)
            })
        }
        if (trouble != null) full("trouble") { ErrorLine(Problem(trouble.text, trouble.fix), Modifier.padding(horizontal = 20.dp, vertical = 4.dp), rememberFix { model.fresh.again() }) }
        when {
            news.isNotEmpty() -> itemsIndexed(news, key = { _, v -> v.id }, contentType = { _, _ -> "clip" }) { _, v ->
                val clip = androidx.compose.runtime.remember(v) { v.clip() }
                if (wide) ClipCard(clip, { go.play(clip.video) }, { go.more(clip.video, clip.live) }, Modifier.padding(10.dp)) else ClipRow(clip, { go.play(clip.video) }, { go.more(clip.video, clip.live) })
            }
            model.feed.problem != null -> full("failed") { Failed(model.feed.problem!!) { model.feed.again() } }
            model.feed.value == null -> full("rows") { ClipSkeletons(6) }
            else -> full("empty") { EmptyState("play", t("Nothing new"), detail = t("The channels you subscribe to have no videos yet.")) }
        }
    }
}
