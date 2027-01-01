package app.prism.mobile.feature.tube

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import app.prism.mobile.LocalApp
import app.prism.mobile.PrismApp
import app.prism.mobile.components.Chip
import app.prism.mobile.components.Divider
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.Menu
import app.prism.mobile.components.MenuItem
import app.prism.mobile.components.SearchField
import app.prism.mobile.components.Text
import app.prism.mobile.components.press
import app.prism.mobile.core.ffi.TubeItem
import app.prism.mobile.core.ffi.TubeMusicKind
import app.prism.mobile.core.ffi.TubeSearchDate
import app.prism.mobile.core.ffi.TubeSearchDuration
import app.prism.mobile.core.ffi.TubeSearchFilter
import app.prism.mobile.core.ffi.TubeSearchKind
import app.prism.mobile.core.ffi.TubeSearchPage
import app.prism.mobile.core.ffi.TubeSearchSort
import app.prism.mobile.core.ffi.TubeSuggestion
import app.prism.mobile.core.ffi.tubeTarget
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalSpace
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlinx.coroutines.delay

/** What the results are: of YouTube, or of YouTube Music. */
private enum class What(val label: String, val video: TubeSearchKind?, val music: TubeMusicKind?) {
    All(tk("All"), TubeSearchKind.ALL, null),
    Videos(tk("Videos"), TubeSearchKind.VIDEOS, null),
    Songs(tk("Songs"), null, TubeMusicKind.SONGS),
    Channels(tk("Channels"), TubeSearchKind.CHANNELS, null),
    Playlists(tk("Playlists"), TubeSearchKind.PLAYLISTS, null),
    Albums(tk("Albums"), null, TubeMusicKind.ALBUMS),
    Artists(tk("Artists"), null, TubeMusicKind.ARTISTS),
    Shorts(tk("Shorts"), TubeSearchKind.SHORTS, null),
}

private val LENGTHS = listOf(TubeSearchDuration.ANY to tk("Any length"), TubeSearchDuration.SHORT to tk("Under 3 minutes"), TubeSearchDuration.MEDIUM to tk("3 to 20 minutes"), TubeSearchDuration.LONG to tk("Over 20 minutes"))
private val DATES = listOf(TubeSearchDate.ANY to tk("Any time"), TubeSearchDate.TODAY to tk("Today"), TubeSearchDate.THIS_WEEK to tk("This week"), TubeSearchDate.THIS_MONTH to tk("This month"), TubeSearchDate.THIS_YEAR to tk("This year"))
private val SORTS = listOf(TubeSearchSort.RELEVANCE to tk("Best match"), TubeSearchSort.POPULARITY to tk("Most popular"))

private data class Asked(val text: String, val what: What, val length: TubeSearchDuration, val date: TubeSearchDate, val sort: TubeSearchSort)

private class SearchModel(private val app: PrismApp) : ViewModel() {
    val pages = Pages(viewModelScope, app)
    var asked by mutableStateOf<Asked?>(null)
        private set
    var ask by mutableStateOf<Ask<TubeSearchPage>?>(null)
        private set
    /** The place in the results: still there after a video, and after another tab. Another question starts at the top. */
    var place by mutableStateOf(LazyGridState())
        private set

    fun search(a: Asked) {
        if (asked == a && ask?.problem == null) return
        if (asked != a) place = LazyGridState()
        asked = a
        pages.reset(emptyList(), null)
        ask = Ask(viewModelScope) {
            app.core.call { core ->
                if (a.what.music != null) core.tubeMusicSearch(a.text, a.what.music)
                else core.tubeSearch(a.text, TubeSearchFilter(a.what.video!!, a.sort, a.length, a.date, emptyList()))
            }.also { r -> if (asked == a) pages.reset(r.items, r.next) }
        }.also { it.start() }
    }
}

/** The search: words while writing, then results with filters. An address of YouTube opens at once. */
@Composable
internal fun SearchScreen(start: String?, music: Boolean) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val model = viewModel { SearchModel(app) }
    val go = rememberGoing()
    val wide = isWide()
    val focus = remember { FocusRequester() }
    val focuses = LocalFocusManager.current
    var text by rememberSaveable { mutableStateOf(start.orEmpty()) }
    var writing by rememberSaveable { mutableStateOf(start.isNullOrBlank()) }
    var what by rememberSaveable { mutableStateOf(if (music) What.Songs else What.All) }
    var length by rememberSaveable { mutableStateOf(TubeSearchDuration.ANY) }
    var date by rememberSaveable { mutableStateOf(TubeSearchDate.ANY) }
    var sort by rememberSaveable { mutableStateOf(TubeSearchSort.RELEVANCE) }
    var done by rememberSaveable { mutableStateOf(start.orEmpty()) }

    fun search(words: String) {
        val q = words.trim()
        if (q.isEmpty()) return
        text = q
        val address = if (q.contains("youtu", true) && !q.contains(' ')) tubeTarget(q)?.route() else null
        if (address != null) return nav.open(address)
        done = q
        writing = false
        focuses.clearFocus()
    }
    // Asked again after the system ended the app, and whenever a filter changes.
    LaunchedEffect(done, what, length, date, sort) { if (done.isNotBlank()) model.search(Asked(done, what, length, date, sort)) }
    LaunchedEffect(Unit) { if (writing) runCatching { focus.requestFocus() } }
    BackHandler(writing && done.isNotBlank()) {
        text = done
        writing = false
        focuses.clearFocus()
    }

    val space = LocalSpace.current
    Column(Modifier.fillMaxSize().padding(top = space.calculateTopPadding())) {
        Row(Modifier.fillMaxWidth().padding(start = 12.dp, end = 20.dp, top = 12.dp, bottom = 6.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
            IconButton("arrow-left", t("Back"), { nav.close(entry) }, filled = true, size = 44.dp)
            SearchField(
                text, { text = it; writing = true }, if (music) t("Search songs, albums and artists") else t("Search videos and music"),
                Modifier.weight(1f).focusRequester(focus).onFocusChanged { if (it.isFocused) writing = true }.testTag("tube.search"), onSearch = { search(text) },
            )
        }
        if (writing) {
            Words(text, { search(it) }) { text = it }
            return@Column
        }
        Filters(what, { what = it }, length, { length = it }, date, { date = it }, sort) { sort = it }
        Results(model, go, wide, Modifier.weight(1f)) { search(it) }
    }
}

@Composable
private fun Results(model: SearchModel, go: Going, wide: Boolean, modifier: Modifier, search: (String) -> Unit) {
    val ask = model.ask ?: return
    val top = LocalSpace.current
    androidx.compose.runtime.CompositionLocalProvider(LocalSpace provides PaddingValues(bottom = top.calculateBottomPadding())) {
        TubeGrid(model.place, modifier, onEnd = { model.pages.more() }) {
            val got = ask.value
            when {
                got == null && ask.problem != null -> full("failed") { Failed(ask.problem!!) { ask.again() } }
                got == null -> full("wait") { ClipSkeletons(7) }
                model.pages.items.isEmpty() && !model.pages.busy -> full("none") { EmptyState("search", t("Nothing found"), detail = t("Try other words or fewer filters.")) }
                else -> {
                    got.correctedQuery?.takeIf { it.isNotBlank() }?.let { better ->
                        full("fixed") { Text(t("Showing results for {text}", "text" to better.clean()), Modifier.padding(horizontal = 20.dp, vertical = 8.dp), style = Prism.type.small, color = Prism.colors.text2) }
                    }
                    val all = model.pages.items
                    if (model.asked?.what == What.Shorts) shorts(all, go, wide)
                    else {
                        // Short videos have a shelf of their own, so they don't push the rest away.
                        val (short, rest) = all.partition { it.short }
                        rows(rest.take(3), go, wide)
                        if (short.isNotEmpty()) full("shorts") {
                            Column {
                                ShelfTitle(t("Shorts"))
                                ShortsRow(short.mapNotNull { (it as? TubeItem.Video)?.v1 }, go)
                            }
                        }
                        rows(rest.drop(3), go, wide)
                    }
                    end(model.pages)
                }
            }
        }
    }
}

@Composable
private fun Filters(
    what: What, onWhat: (What) -> Unit, length: TubeSearchDuration, onLength: (TubeSearchDuration) -> Unit,
    date: TubeSearchDate, onDate: (TubeSearchDate) -> Unit, sort: TubeSearchSort, onSort: (TubeSearchSort) -> Unit,
) {
    var open by remember { mutableStateOf(false) }
    val changed = length != TubeSearchDuration.ANY || date != TubeSearchDate.ANY || sort != TubeSearchSort.RELEVANCE
    Row(Modifier.fillMaxWidth().padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Row(Modifier.weight(1f).horizontalScroll(rememberScrollState()).padding(start = 20.dp, end = 8.dp), Arrangement.spacedBy(8.dp)) {
            for (w in What.entries) Chip(t(w.label), w == what, { onWhat(w) })
        }
        // YouTube Music has no such filters.
        if (what.music == null) androidx.compose.foundation.layout.Box(Modifier.padding(end = 12.dp)) {
            IconButton("filter", t("Filters"), { open = true }, selected = changed, iconSize = 20.dp, size = 44.dp)
            Menu(open, { open = false }) {
                for ((v, name) in SORTS) MenuItem(t(name), { onSort(v); open = false }, selected = v == sort)
                Divider(0.dp)
                for ((v, name) in LENGTHS) MenuItem(t(name), { onLength(v); open = false }, selected = v == length)
                Divider(0.dp)
                for ((v, name) in DATES) MenuItem(t(name), { onDate(v); open = false }, selected = v == date)
            }
        }
    }
}

/** What was searched for before, and what YouTube offers while writing. */
@Composable
private fun Words(text: String, search: (String) -> Unit, take: (String) -> Unit) {
    val app = LocalApp.current
    val c = Prism.colors
    var list by remember { mutableStateOf<List<TubeSuggestion>>(emptyList()) }
    var turn by remember { mutableStateOf(0) }
    LaunchedEffect(text, turn) {
        if (text.isNotBlank()) delay(160)
        app.core.told { core -> list = core.tubeSuggest(text) }
    }
    LazyColumn(Modifier.fillMaxSize().testTag("tube.words"), contentPadding = PaddingValues(top = 6.dp, bottom = LocalSpace.current.calculateBottomPadding())) {
        items(list, key = { it.text }) { s ->
            Row(Modifier.fillMaxWidth().press(Radii.small, shrink = false) { search(s.text) }.heightIn(min = 52.dp).padding(start = 20.dp, end = 8.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
                Icon(if (s.mine) "history" else "search", null, size = 20.dp, tint = c.text3)
                Text(s.text.clean(), Modifier.weight(1f), style = Prism.type.body, maxLines = 2)
                if (s.mine) IconButton("close", t("Remove {name}", "name" to s.text), {
                    list = list - s
                    app.actions.run { it.tubeForgetSearch(s.text) }
                }, iconSize = 18.dp, size = 40.dp)
                else IconButton("insert", t("Put into the search field"), { take(s.text + " ") }, iconSize = 18.dp, size = 40.dp)
            }
        }
    }
}
