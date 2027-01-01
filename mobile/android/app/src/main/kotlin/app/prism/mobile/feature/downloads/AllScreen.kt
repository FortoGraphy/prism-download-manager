package app.prism.mobile.feature.downloads

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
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
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.Chip
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.ErrorState
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.PageHeader
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SearchField
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Text
import app.prism.mobile.components.ambientHere
import app.prism.mobile.components.cardPart
import app.prism.mobile.components.fadeBottom
import app.prism.mobile.components.fixable
import app.prism.mobile.components.rememberFix
import app.prism.mobile.core.Phase
import app.prism.mobile.feature.settings.categoryIcon
import app.prism.mobile.feature.settings.displayName
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalSpace
import app.prism.mobile.nav.LocalWindow
import app.prism.mobile.nav.Route
import app.prism.mobile.theme.Prism

/** All downloads. `search`: with the keyboard; `shelf`: with a filter; `show`: at one of them. */
internal const val ALL = "downloads.all"

/** The sheet "Sort and filter" of [ALL]. */
internal const val FILTER = "downloads.filter"

/** The kinds a filter offers, in the order of Files. */
private val KINDS = listOf(
    "type-video" to tk("Video"), "type-audio" to tk("Music"), "type-image" to tk("Images"), "type-document" to tk("Documents"),
    "type-archive" to tk("Compressed"), "type-program" to tk("Programs"), "type-other" to tk("Other"),
)

/** Everything that was ever downloaded and is still in the list, with search and filters. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun AllScreen(route: Route) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val window = LocalWindow.current
    val motion = Prism.motion
    val model = homeModel()
    var begun by rememberSaveable { mutableStateOf(false) }
    // Before the first picture, so an old filter doesn't show for a moment.
    remember(entry.id) {
        if (!begun) model.wanted = model.wanted.whole().copy(shelf = Shelf.entries.firstOrNull { it.name == route["shelf"] } ?: Shelf.All)
        begun = true
    }
    val phase by app.store.phase.collectAsStateWithLifecycle()
    val made by model.list.collectAsStateWithLifecycle()
    val missing by model.missing.collectAsStateWithLifecycle()
    val categories by app.store.categories.collectAsStateWithLifecycle()
    val list = made ?: Listing()
    val asked = model.wanted
    val choice = rememberChosen(asked.shelf == Shelf.Trash)
    Looking(model, list.counts[Shelf.Completed] ?: 0)
    // The chosen filter had its last download removed: the list went back to all of them.
    LaunchedEffect(made?.wanted) {
        val shown = made?.wanted ?: return@LaunchedEffect
        val w = model.wanted
        if (shown != w && w.shelf != Shelf.Unfinished && shown.copy(shelf = w.shelf, category = w.category, queue = w.queue, kind = w.kind) == w) model.wanted = shown
    }
    val open by remember(nav, entry, window.low) { derivedStateOf { nav.beside(entry).let { d -> if (d != null) d.route["id"].takeIf { d.route.name == "item" } else if (!nav.twoPane || window.low) null else Aside.id } } }
    val rows = list.rows
    val ids = remember(list) { rows.map { it.id } }
    val scroll = rememberLazyListState()
    val sweep = remember { Sweep(scroll) }
    LaunchedEffect(asked.shelf, asked.category, asked.queue, asked.kind, asked.sort, asked.ascending) { if (scroll.firstVisibleItemIndex > 2) scroll.scrollToItem(1) }
    // "Show" of a slip: its row, wherever it is.
    var show by rememberSaveable { mutableStateOf(route["show"]) }
    LaunchedEffect(show, list) {
        val at = ids.indexOf(show ?: return@LaunchedEffect)
        if (at < 0) return@LaunchedEffect
        show = null
        scroll.scrollToItem(at + 2, -400)
    }
    val space = LocalSpace.current
    val clock = with(LocalDensity.current) { space.calculateTopPadding().toPx() }.coerceAtLeast(1f)
    // An empty search says so; the filters above it stay where they are.
    LazyColumn(
        Modifier.fillMaxSize().testTag("all.list").sweeping(sweep, ids) { choice.chosen = it }, scroll,
        contentPadding = PaddingValues(top = space.calculateTopPadding(), bottom = space.calculateBottomPadding() + if (choice.on) 84.dp else 12.dp), horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        item("header") {
            if (choice.on) PickedHeader(choice, ids) else PageHeader(t("All downloads")) {
                IconButton("filter", t("Sort and filter"), { nav.open(FILTER) }, Modifier.testTag("list.menu"), selected = asked.filtered || asked.sort != Sort.Added, filled = true, size = 44.dp)
            }
        }
        stickyHeader("filters") { Filters(model, list, focus = route["search"] != null, stuck = { scroll.firstVisibleItemIndex > 0 }, seen = {
            // It slides under the clock; what would stick out from there fades on the way.
            if (scroll.firstVisibleItemIndex == 0) 1f else if (scroll.firstVisibleItemIndex == 1) (1f - scroll.firstVisibleItemScrollOffset / clock).coerceIn(0f, 1f) else 0f
        }) }
        when (val p = phase) {
            Phase.Starting -> item("skeleton") { SkeletonRows(6) }
            is Phase.Failed -> item("failed") { ErrorState(p.problem.fixable(null), onFix = rememberFix { app.core.start() }) }
            Phase.Ready -> {
                if (made == null) item("skeleton") { SkeletonRows(6) }
                itemsIndexed(rows, { _, i -> i.id }, { _, _ -> "row" }) { i, item ->
                    DownloadRow(
                        item, Modifier.widthIn(max = WIDEST).animateItem(motion.fade(), motion.move(), motion.fade()).padding(horizontal = 20.dp).cardPart(i == 0, i == rows.lastIndex, 70.dp),
                        selected = item.id == open && !choice.on, missing = item.id in missing, chosen = if (choice.on) item.id in choice.chosen else null,
                        onHold = {
                            choice.toggle(item.id)
                            sweep.begin(item.id, choice.chosen)
                        },
                        onChoose = { choice.toggle(item.id) },
                    )
                }
                if (made != null && list.nothing) item("nothing") { Nothing(model, list) }
            }
        }
    }
    val gone by remember { derivedStateOf { scroll.firstVisibleItemIndex > 0 } }
    AnimatedVisibility(choice.on && gone, enter = fadeIn(motion.fade()), exit = fadeOut(motion.fade())) {
        ChosenHead(choice.chosen.size, space.calculateTopPadding(), { choice.chosen = choice.chosen + ids }.takeIf { !choice.chosen.containsAll(ids) }, choice::stop)
    }
    Box(Modifier.fillMaxSize()) { PickedHost(choice, missing, space.calculateBottomPadding()) }
}

/** The search and the filters; they stay in sight while the list goes under them. */
@Composable
private fun Filters(model: HomeModel, list: Listing, focus: Boolean, stuck: () -> Boolean, seen: () -> Float) {
    val app = LocalApp.current
    val doer = rememberDoer()
    val w = model.wanted
    val requester = remember { FocusRequester() }
    var begun by rememberSaveable { mutableStateOf(!focus) }
    LaunchedEffect(Unit) {
        if (!begun) runCatching { requester.requestFocus() }
        begun = true
    }
    val categories by app.store.categories.collectAsStateWithLifecycle()
    val queues by app.store.queues.collectAsStateWithLifecycle()
    val under by remember { derivedStateOf(stuck) }
    var typing by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxWidth().then(if (under) Modifier.fadeBottom(16.dp).ambientHere() else Modifier).padding(bottom = 6.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        SearchField(w.search, { model.wanted = w.copy(search = it) }, t("Search downloads"), Modifier.widthIn(max = WIDEST).fillMaxWidth().padding(horizontal = 20.dp).graphicsLayer { alpha = if (typing) 1f else seen() }.onFocusChanged { typing = it.hasFocus }.focusRequester(requester).testTag("search.field"))
        val shelves = shelves(list.counts, w.shelf)
        if (shelves.isEmpty() && !w.filtered) Spacer(Modifier.height(8.dp))
        else Row(Modifier.widthIn(max = WIDEST).fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(8.dp)) {
            for (s in shelves) {
                val count = list.counts[s] ?: 0
                Chip(t(s.label), w.shelf == s, { model.wanted = w.copy(shelf = s) }, Modifier.testTag("filter.${s.name.lowercase()}"), count = if (w.search.isBlank()) count.takeIf { it > 0 } else list.hits[s] ?: 0)
            }
            // What the sheet of the filter chose is seen and taken away here.
            if (w.shelf in HIDDEN) Chip(t(w.shelf.label), true, { model.wanted = w.copy(shelf = Shelf.All) }, onRemove = { model.wanted = w.copy(shelf = Shelf.All) })
            w.kind?.let { k -> KINDS.firstOrNull { it.first == k }?.let { Chip(t(it.second), true, { model.wanted = w.copy(kind = null) }, onRemove = { model.wanted = w.copy(kind = null) }) } }
            w.category?.let { id -> categories.firstOrNull { it.id == id }?.let { Chip(displayName(it.name), true, { model.wanted = w.copy(category = null) }, onRemove = { model.wanted = w.copy(category = null) }) } }
            w.queue?.let { id -> queues.firstOrNull { it.id == id }?.let { Chip(displayName(it.name), true, { model.wanted = w.copy(queue = null) }, onRemove = { model.wanted = w.copy(queue = null) }) } }
            if (w.shelf == Shelf.Trash && !list.nothing) PrismButton(t("Empty trash"), { doer.run(Act.DeleteForGood, app.store.items.value.all.filter { it.trashed }) }, Modifier.testTag("trash.empty"), ButtonKind.Danger, "delete", small = true)
        }
    }
}

@Composable
private fun Nothing(model: HomeModel, list: Listing) {
    val search = model.wanted.search.trim()
    when {
        search.isNotEmpty() -> EmptyState("search", t("No matches for “{search}”", "search" to shown(search)), detail = t("Search looks at file names, addresses and descriptions."))
        list.wanted.narrowed -> EmptyState("filter", t("Nothing here with this filter"), action = t("Show all"), onAction = { model.wanted = model.wanted.whole() })
        else -> EmptyState("download", t("Nothing here yet"))
    }
}

/** The order of the list and everything it can be narrowed by. Each choice shows at once behind the sheet. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun FilterSheet(close: () -> Unit) {
    val app = LocalApp.current
    val model = homeModel()
    val made by model.list.collectAsStateWithLifecycle()
    val settings by app.store.settings.collectAsStateWithLifecycle()
    val categories by app.store.categories.collectAsStateWithLifecycle()
    val queues by app.store.queues.collectAsStateWithLifecycle()
    val list = made ?: Listing()
    val w = model.wanted
    @Composable
    fun part(title: String, chips: @Composable () -> Unit) {
        Text(title, Modifier.padding(start = 20.dp, end = 20.dp, top = 14.dp, bottom = 8.dp), Prism.type.smallStrong, Prism.colors.text2)
        FlowRow(Modifier.padding(horizontal = 20.dp), Arrangement.spacedBy(8.dp), Arrangement.spacedBy(4.dp)) { chips() }
    }
    SheetBody(
        t("Sort and filter"), close, Modifier.testTag("filter"),
        footer = {
            Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(10.dp)) {
                if (w.filtered || w.sort != Sort.Added || w.ascending) PrismButton(t("Reset"), { model.wanted = Wanted(shelf = w.shelf.takeIf { it !in HIDDEN } ?: Shelf.All, search = w.search) }, Modifier.weight(1f).testTag("filter.reset"), ButtonKind.Secondary)
                PrismButton(t("Done"), close, Modifier.weight(1.5f).testTag("filter.done"))
            }
        },
    ) {
        part(t("Sort by")) { for (s in Sort.entries) Chip(t(s.label), s == w.sort, { model.wanted = w.sorted(s) }, Modifier.testTag("sort.${s.name.lowercase()}"), icon = if (s != w.sort) null else if (w.ascending) "sort-asc" else "sort-desc") }
        val states = HIDDEN.filter { (list.counts[it] ?: 0) > 0 || it == w.shelf }
        if (states.isNotEmpty()) part(t("Status")) { for (s in states) Chip(t(s.label), s == w.shelf, { model.wanted = w.copy(shelf = if (s == w.shelf) Shelf.All else s) }, Modifier.testTag("filter.${s.name.lowercase()}"), s.icon, list.counts[s]) }
        val kinds = KINDS.filter { it.first in list.kinds }
        // Categories say nearly the same, and people name them as they like.
        if ((settings?.showCategories == false && kinds.size > 1) || w.kind != null) part(t("Type")) { for ((k, name) in kinds) Chip(t(name), k == w.kind, { model.wanted = w.copy(kind = if (k == w.kind) null else k) }) }
        val groups = categories.filter { it.id in list.categories }.sortedBy { it.position }
        if (settings?.showCategories != false && groups.size > 1 || w.category != null) part(t("Category")) { for (k in groups) Chip(displayName(k.name), k.id == w.category, { model.wanted = w.copy(category = if (k.id == w.category) null else k.id) }, icon = categoryIcon(k)) }
        val lines = queues.filter { it.id in list.queues }.sortedBy { it.position }
        if (lines.isNotEmpty()) part(t("Queue")) { for (q in lines) Chip(displayName(q.name), q.id == w.queue, { model.wanted = w.copy(queue = if (q.id == w.queue) null else q.id) }, icon = "queue") }
    }
}
