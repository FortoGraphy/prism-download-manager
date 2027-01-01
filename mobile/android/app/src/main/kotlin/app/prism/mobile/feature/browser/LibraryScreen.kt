package app.prism.mobile.feature.browser

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.unit.dp
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.ErrorState
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PageHeader
import app.prism.mobile.components.SearchField
import app.prism.mobile.components.SectionHeader
import app.prism.mobile.components.SegmentedControl
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Visit
import app.prism.mobile.format.formatDate
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalSpace
import app.prism.mobile.theme.Prism
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

/** How many visits are read at once. */
private const val PAGE = 60

/** Bookmarks and the history of normal tabs. */
@Composable
internal fun LibraryScreen(history: Boolean) {
    val browser = rememberBrowser()
    val nav = LocalNav.current
    BrowserHost(browser)
    var past by rememberSaveable { mutableStateOf(history) }
    var query by rememberSaveable { mutableStateOf("") }
    val space = LocalSpace.current
    val way = LocalLayoutDirection.current
    Column(Modifier.fillMaxSize().padding(start = space.calculateStartPadding(way), end = space.calculateEndPadding(way), top = space.calculateTopPadding()), horizontalAlignment = Alignment.CenterHorizontally) {
        PageHeader(if (past) t("History") else t("Bookmarks")) {
            if (past) IconButton("trash", t("Clear browsing data"), { nav.open("browser.clear") }, filled = true, size = 44.dp)
        }
        Column(Modifier.widthIn(max = 760.dp).fillMaxSize()) {
            SegmentedControl(listOf(false to t("Bookmarks"), true to t("History")), past, { past = it }, Modifier.padding(horizontal = 20.dp, vertical = 4.dp).fillMaxWidth())
            SearchField(query, { query = it.take(200) }, if (past) t("Search history") else t("Search bookmarks"), Modifier.padding(horizontal = 20.dp, vertical = 8.dp))
            val padding = PaddingValues(bottom = space.calculateBottomPadding() + 12.dp)
            if (past) History(browser, query, padding) else Bookmarks(browser, query, padding)
        }
    }
}

@Composable
private fun Bookmarks(browser: Browser, query: String, padding: PaddingValues) {
    val all = browser.bookmarks
    val found = remember(all, query) { all.filter { query.isBlank() || it.title.contains(query.trim(), true) || it.url.contains(query.trim(), true) } }
    if (found.isEmpty()) return EmptyState(
        "star", if (all.isEmpty()) t("No bookmarks yet") else t("Nothing found"),
        detail = if (all.isEmpty()) t("Add a page with the star in the browser's menu.") else null,
    )
    LazyColumn(Modifier.fillMaxSize(), contentPadding = padding) {
        items(found, { it.id }) { b ->
            var menu by remember { mutableStateOf(false) }
            ListRow(
                b.title.ifEmpty { b.host }, Modifier.animateItem(), detail = b.url.substringAfter("://"), titleLines = 1, detailLines = 1, leading = { SiteIcon(browser, b.host, 40.dp) },
                trailing = {
                    if (b.pinned) Icon("pin", t("On the start page"), size = 16.dp, tint = Prism.colors.text3)
                    Box {
                        IconButton("more-vertical", t("More"), { menu = true })
                        BookmarkMenu(browser, b, menu) { menu = false }
                    }
                },
                onLongClick = { menu = true },
            ) { browser.go(b.url) }
        }
    }
}

@Composable
private fun History(browser: Browser, query: String, padding: PaddingValues) {
    var list by remember { mutableStateOf<List<Visit>?>(null) }
    var problem by remember { mutableStateOf<Problem?>(null) }
    var more by remember { mutableStateOf(true) }
    var turn by remember { mutableIntStateOf(0) }
    val app = browser.app
    LaunchedEffect(query, turn, browser.cleared) {
        // Every letter asks again; the older answer is thrown away.
        if (list != null) delay(120)
        try {
            val first = app.core.call { it.browserHistory(query, PAGE.toUInt(), 0u) }
            list = first
            more = first.size == PAGE
            problem = null
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            problem = Problem.of(e)
        }
    }
    val visits = list
    problem?.let { return ErrorState(it.copy(fix = Fix.RETRY)) { turn++ } }
    if (visits == null) return SkeletonRows(7)
    if (visits.isEmpty()) return EmptyState(
        "history", if (query.isBlank()) t("No history yet") else t("Nothing found"),
        detail = if (query.isBlank()) t("Pages you visit appear here. Private tabs never do.") else null,
    )
    val state = rememberLazyListState()
    val near by remember { derivedStateOf { (state.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0) > state.layoutInfo.totalItemsCount - 15 } }
    LaunchedEffect(near, visits.size, more) {
        if (!near || !more) return@LaunchedEffect
        try {
            val next = app.core.call { it.browserHistory(query, PAGE.toUInt(), visits.size.toUInt()) }
            // New visits push the older ones down: the same row can come twice.
            val known = visits.mapTo(HashSet()) { it.id }
            more = next.size == PAGE
            list = visits + next.filter { it.id !in known }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            more = false
        }
    }
    val days = remember(visits) { visits.map { day(it.at) } }
    LazyColumn(Modifier.fillMaxSize(), state, contentPadding = padding) {
        itemsIndexed(visits, { _, v -> v.id }) { i, v ->
            Column(Modifier.animateItem()) {
                if (i == 0 || days[i] != days[i - 1]) SectionHeader(days[i])
                ListRow(
                    v.title.ifEmpty { v.host }, detail = "${time(v.at)} · ${v.url.substringAfter("://")}", titleLines = 1, detailLines = 1, leading = { SiteIcon(browser, v.host, 40.dp) },
                    trailing = {
                        IconButton("close", t("Remove {name}", "name" to v.title.ifEmpty { v.host }), {
                            list = visits.filter { it.id != v.id }
                            browser.library { app.core.call { it.deleteVisit(v.id) } }
                        }, iconSize = 17.dp)
                    },
                ) { browser.go(v.url) }
            }
        }
    }
}

/** "Today", "Yesterday", a date. */
private fun day(at: Long): String {
    val zone = java.time.ZoneId.systemDefault()
    val then = java.time.Instant.ofEpochMilli(at).atZone(zone).toLocalDate()
    val now = java.time.LocalDate.now(zone)
    return when (then) {
        now -> t("Today")
        now.minusDays(1) -> t("Yesterday")
        else -> formatDate(at)
    }
}

private fun time(at: Long): String = java.text.DateFormat.getTimeInstance(java.text.DateFormat.SHORT, app.prism.mobile.i18n.I18n.locale).format(java.util.Date(at))
