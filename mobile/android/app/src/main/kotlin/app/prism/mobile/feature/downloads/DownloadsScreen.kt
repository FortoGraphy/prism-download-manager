package app.prism.mobile.feature.downloads

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ErrorState
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.LocalInset
import app.prism.mobile.components.MoreLink
import app.prism.mobile.components.PageHeader
import app.prism.mobile.components.Pill
import app.prism.mobile.components.ProgressBeam
import app.prism.mobile.components.SectionHeader
import app.prism.mobile.components.SettingsButton
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Text
import app.prism.mobile.components.Thumbnail
import app.prism.mobile.components.ambientEdge
import app.prism.mobile.components.cardPart
import app.prism.mobile.components.fixable
import app.prism.mobile.components.rememberFix
import app.prism.mobile.core.Phase
import app.prism.mobile.core.Via
import app.prism.mobile.core.ffi.Hold
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.core.isActive
import app.prism.mobile.core.label
import app.prism.mobile.core.moving
import app.prism.mobile.core.tr
import app.prism.mobile.core.underWay
import app.prism.mobile.format.bytesLine
import app.prism.mobile.format.counted
import app.prism.mobile.format.finishing
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.formatEta
import app.prism.mobile.format.formatPercent
import app.prism.mobile.format.formatSpeed
import app.prism.mobile.format.looking
import app.prism.mobile.format.looks
import app.prism.mobile.format.numbers
import app.prism.mobile.format.statusView
import app.prism.mobile.format.title
import app.prism.mobile.format.together
import app.prism.mobile.hero.BeamRow
import app.prism.mobile.hero.HeroSpeed
import app.prism.mobile.hero.PrismHero
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalSpace
import app.prism.mobile.nav.LocalWindow
import app.prism.mobile.nav.Route
import app.prism.mobile.nav.Tab
import app.prism.mobile.nav.Width
import app.prism.mobile.theme.Prism
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.drop

/** Rows never get wider than this: a name and its button stay together. */
internal val WIDEST = 820.dp

/** The most rows one part of the screen shows. */
private const val MANY = 4

/** One piece of the home screen; [key] stays with it wherever it moves. */
private class Piece(val key: String, val type: String, val content: @Composable (Modifier) -> Unit)

/**
 * Home: what happens now. The prism with the first four running downloads as its beams, then what
 * needs the user, what waits, and what came last; the rest is in [AllScreen]. On a phone on its
 * side the prism stands left of the list; on a wide window a download's detail stands right of it
 * (see [DownloadsAside]).
 */
@Composable
fun DownloadsScreen() {
    val app = LocalApp.current
    val nav = LocalNav.current
    val window = LocalWindow.current
    val motion = Prism.motion
    val model = homeModel()
    val phase by app.store.phase.collectAsStateWithLifecycle()
    val made by model.now.collectAsStateWithLifecycle()
    val missing by model.missing.collectAsStateWithLifecycle()
    val news by app.store.announcement.collectAsStateWithLifecycle()
    val shares = rememberShareCards()
    val copied = rememberCopied()
    val said = rememberSaid(phase)
    val stopped by app.stops.card.collectAsStateWithLifecycle()
    val now = made ?: Now()
    val running = now.running
    Looking(model, now.recent.size + now.total)
    // The first start after an install can take seconds; "Ready" over nothing would be a lie.
    val waits = phase == Phase.Starting || phase == Phase.Ready && made == null
    val choice = rememberChosen(trash = false)
    val entry = LocalEntry.current
    // The row of what the second column shows (see [Nav.beside]); without anything there it shows [Aside].
    val open by remember(nav, entry, window.low) { derivedStateOf { nav.beside(entry).let { d -> if (d != null) d.route["id"].takeIf { d.route.name == "item" } else if (!nav.twoPane || window.low) null else Aside.id } } }
    // Storage leads here to what isn't finished.
    val wish = nav.wish(Tab.Downloads)
    LaunchedEffect(wish) {
        if (wish == null) return@LaunchedEffect
        nav.granted(Tab.Downloads)
        nav.open(Route(ALL, wish.args))
    }

    // While the prism grows or shrinks, the list moves with it; gliding on their own as well,
    // the rows would lie over its beams for a while.
    var still by remember(running.size) { mutableStateOf(false) }
    LaunchedEffect(running.size) {
        delay(400)
        still = true
    }

    // Half of a phone in split screen is low too, but too narrow for two columns.
    val beside = window.low && window.width != Width.Compact && nav.beside(entry) == null
    val scroll = rememberLazyListState()
    // "Downloads" tapped again: to the beginning.
    val turn = remember { nav.again }
    LaunchedEffect(nav.again) {
        if (nav.again == turn) return@LaunchedEffect
        choice.stop()
        scroll.animateScrollToItem(0)
    }
    val away by remember(beside) { derivedStateOf { !beside && (scroll.firstVisibleItemIndex > 1 || scroll.firstVisibleItemIndex == 1 && scroll.firstVisibleItemScrollOffset > 260) } }
    val sweep = remember { Sweep(scroll) }

    val pieces = ArrayList<Piece>()
    fun title(text: String, key: String, more: @Composable (() -> Unit)? = null) = pieces.add(Piece(key, "title") { SectionHeader(text, it.padding(top = 10.dp), more) })
    fun rows(items: List<Item>, before: Boolean = false) = items.forEachIndexed { i, item ->
        pieces += Piece(item.id, "row") {
            DownloadRow(
                item, it.padding(horizontal = 20.dp).cardPart(i == 0 && !before, i == items.lastIndex, 70.dp), selected = item.id == open && !choice.on, missing = item.id in missing,
                chosen = if (choice.on) item.id in choice.chosen else null,
                onHold = {
                    choice.toggle(item.id)
                    sweep.begin(item.id, choice.chosen)
                },
                onChoose = { choice.toggle(item.id) },
            )
        }
    }
    if (copied.offered != null) pieces += Piece("copied", "card") { CopiedCard(copied, it) }
    if (stopped) pieces += Piece("stopped", "card") { StoppedCard(it) }
    said.notice?.let { n -> pieces += Piece("notice", "card") { NoticeCard(n, it) { said.seen() } } }
    news?.let { n -> pieces += Piece("news", "card") { NewsCard(n, it) } }
    when (val p = phase) {
        Phase.Starting -> pieces += Piece("skeleton", "skeleton") { SkeletonRows(4) }
        is Phase.Failed -> pieces += Piece("failed", "failed") { ErrorState(p.problem.fixable(null), onFix = rememberFix { app.core.start() }) }
        Phase.Ready -> if (made == null) pieces += Piece("skeleton", "skeleton") { SkeletonRows(4) } else {
            if (now.more.isNotEmpty()) title(t("Downloading"), "more")
            rows(now.more)
            // Old errors must not push everything else out of sight: the rest of them is one step away.
            // Several that wait for Wi-Fi are one thing to decide, so they are one row.
            val wifi = now.need.filter { it.hold == Hold.WIFI && it.status != Status.COMPLETED }.takeIf { it.size > 1 }.orEmpty()
            val needs = if (wifi.isEmpty()) now.need else now.need - wifi.toSet()
            val need = if (needs.size > MANY) needs.take(MANY - 1) else needs
            val waiting = if (now.waiting.size > MANY) now.waiting.take(MANY - 1) else now.waiting
            fun rest(all: Int, shown: Int, shelf: Shelf): @Composable (() -> Unit)? = if (all == shown) null else ({ MoreLink(t("All {count}", "count" to all), { nav.open(ALL, "shelf" to shelf.name) }) })
            if (now.need.isNotEmpty() || shares.isNotEmpty()) title(t("Needs you"), "need", rest(needs.size, need.size, Shelf.Unfinished))
            if (wifi.isNotEmpty()) pieces += Piece("wifi", "wifi") { Box(it.padding(horizontal = 20.dp).cardPart(true, shares.isEmpty() && need.isEmpty())) { WifiRow(wifi) } }
            shares.forEachIndexed { i, s -> pieces += Piece("share.${s.id}", "share") { Box(it.padding(horizontal = 20.dp).cardPart(i == 0 && wifi.isEmpty(), i == shares.lastIndex && need.isEmpty())) { CompositionLocalProvider(LocalInset provides 14.dp) { ShareRow(s) } } } }
            rows(need, before = shares.isNotEmpty() || wifi.isNotEmpty())
            if (waiting.isNotEmpty()) title(t(now.standing), "waiting", rest(now.waiting.size, waiting.size, Shelf.Waiting))
            rows(waiting)
            when {
                now.recent.isNotEmpty() -> title(t("Recently downloaded"), "recent") { MoreLink(t("All"), { nav.open(ALL) }, Modifier.testTag("all")) }
                now.total + now.trashed > running.size && now.total + now.trashed > 0 -> pieces += Piece("whole", "whole") {
                    Box(it.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp)) { MoreLink(t("All downloads"), { nav.open(ALL) }, Modifier.testTag("all")) }
                }
            }
            rows(now.recent)
            if (now.total + now.trashed == 0 && shares.isEmpty()) pieces += Piece("empty", "empty") { Beginnings(it) }
        }
    }
    val ids = pieces.filter { it.type == "row" }.map { it.key }
    // What was just begun is at the top; "Show" of the slip leads to its row wherever it is.
    LaunchedEffect(scroll) { snapshotFlow { app.slips.beat }.drop(1).collect { if (!choice.on) scroll.animateScrollToItem(0) } }
    val show = app.slips.wanted
    val before = if (beside) 0 else 2
    LaunchedEffect(show, now) {
        if (show == null || made == null) return@LaunchedEffect
        val at = pieces.indexOfFirst { it.key == show }
        when {
            running.any { it.id == show } -> scroll.animateScrollToItem(0)
            at >= 0 -> if (scroll.layoutInfo.visibleItemsInfo.none { it.key == show && it.offset > 100 && it.offset + it.size < scroll.layoutInfo.viewportEndOffset - 400 }) scroll.animateScrollToItem(at + before, -500)
            app.store.items.value[show] != null -> nav.open(ALL, "show" to show)
            else -> delay(4000)
        }
        app.slips.wanted = null
    }

    val space = LocalSpace.current
    val below = PaddingValues(top = space.calculateTopPadding(), bottom = space.calculateBottomPadding() + if (choice.on) 84.dp else 12.dp)
    val header: @Composable () -> Unit = {
        if (choice.on) PickedHeader(choice, ids) else HomeHeader(now)
    }
    val list: LazyListScope.() -> Unit = {
        items(pieces.size, { pieces[it].key }, { pieces[it].type }) {
            pieces[it].content(Modifier.widthIn(max = WIDEST).animateItem(motion.fade(), if (still) motion.move() else null, motion.fade()))
        }
    }
    Box(Modifier.fillMaxSize().testTag("home")) {
        // With a detail beside it there is no room for two columns.
        if (beside) {
            Row(Modifier.fillMaxSize()) {
                Column(Modifier.weight(0.9f).fillMaxHeight().verticalScroll(rememberScrollState()).padding(space)) {
                    header()
                    Hero(now, waits, open)
                }
                LazyColumn(Modifier.weight(1f).fillMaxHeight().sweeping(sweep, ids) { choice.chosen = it }, scroll, contentPadding = below, content = list)
            }
        } else {
            LazyColumn(Modifier.fillMaxSize().sweeping(sweep, ids) { choice.chosen = it }, scroll, contentPadding = below, horizontalAlignment = Alignment.CenterHorizontally) {
                item("header") { header() }
                item("hero") { Hero(now, waits, open, Modifier.animateContentSize(motion.move())) }
                list()
            }
        }
        AnimatedVisibility(away || choice.on && !beside && scroll.firstVisibleItemIndex > 0, Modifier.align(Alignment.TopCenter), enter = fadeIn(motion.fade()) + slideInVertically(motion.enter()) { if (motion.moves) -it / 2 else 0 }, exit = fadeOut(motion.fade())) {
            if (choice.on) ChosenHead(choice.chosen.size, space.calculateTopPadding(), { choice.chosen = choice.chosen + ids }.takeIf { !choice.chosen.containsAll(ids) }, choice::stop)
            else SlimBar(now, space.calculateTopPadding())
        }
        PickedHost(choice, missing, space.calculateBottomPadding())
    }
}

/** All that wait for Wi-Fi: one yes for the lot. The row itself shows which they are. */
@Composable
private fun WifiRow(items: List<Item>) {
    val nav = LocalNav.current
    val doer = rememberDoer()
    val size = items.mapNotNull { i -> i.size?.let { it - minOf(it, i.downloaded) } }.takeIf { it.size == items.size }?.fold(0uL, ULong::plus)
    CompositionLocalProvider(LocalInset provides 14.dp) {
        ListRow(
            t("{count} downloads", "count" to items.size), Modifier.testTag("home.wifi"), listOfNotNull(t("Waiting for Wi-Fi"), size?.takeIf { it > 0uL }?.let { formatBytes(it) }).joinToString(" · "), leading = { Thumbnail(null, "wifi", "type-image", width = 44.dp, height = 44.dp) },
            trailing = { Pill(if (doer.kept()) t("Settings") else t("Download now"), { if (doer.kept()) doer.overMobile(items.first()) else doer.run(Act.MobileData, items) }, Modifier.testTag("home.wifi.now")) },
        ) { nav.open(ALL, "shelf" to Shelf.Waiting.name) }
    }
}

@Composable
private fun HomeHeader(now: Now) {
    val nav = LocalNav.current
    PageHeader(t("Downloads")) {
        if (now.total + now.trashed > 0) IconButton("search", t("Search"), { nav.open(ALL, "search" to "1") }, Modifier.testTag("search"), filled = true, size = 44.dp)
        SettingsButton()
    }
}

/** What stays at the top when the prism has gone away with the list. */
@Composable
private fun SlimBar(now: Now, top: Dp) {
    val app = LocalApp.current
    val c = Prism.colors
    val a by app.store.activity.collectAsStateWithLifecycle()
    val window = LocalWindowInfo.current.containerSize
    val runs = now.running.isNotEmpty()
    Box(Modifier.fillMaxWidth().testTag("slim")) {
        // The light of the page itself, so the bar has no edge; the list fades away under it.
        Box(Modifier.matchParentSize().ambientEdge(Size(window.width.toFloat(), window.height.toFloat()), c.canvas, c.ambient1, c.ambient2, solid = 0.86f))
        Column(Modifier.fillMaxWidth().padding(bottom = 14.dp)) {
            Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 16.dp, top = top + 6.dp, bottom = 6.dp).heightIn(min = 44.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(if (!runs) t("Downloads") else quiet(now.running, a.speed) ?: formatSpeed(a.speed), style = Prism.type.h3.copy(fontFeatureSettings = TABULAR), maxLines = 1)
                    if (runs) Text(listOfNotNull(t("{count} downloads", "count" to a.downloading.toInt()), a.etaSecs?.let { formatEta(it.toLong()) }).joinToString(" · "), style = Prism.type.small.copy(fontFeatureSettings = TABULAR), color = c.text2, maxLines = 1)
                }
                if (now.running.size + now.more.size > 1) IconButton("pause", t("Pause all"), { app.actions.run { it.pauseAll() } }, filled = true, size = 40.dp)
            }
            if (runs) {
                val whole = a.total?.toDouble()?.takeIf { it > 0 }
                Row(Modifier.padding(horizontal = 20.dp)) { ProgressBeam(whole?.let { (a.done.toDouble() / it).toFloat().coerceIn(0f, 1f) }, c.accent, height = 3.dp) }
            }
        }
    }
}

/** Pauses everything, or starts everything when nothing goes on; for one download its own button is enough. */
@Composable
private fun Every(now: Now) {
    val app = LocalApp.current
    when {
        now.running.size + now.more.size > 1 -> Pill(t("Pause all"), { app.actions.run { it.pauseAll() } }, Modifier.testTag("every"), icon = "pause")
        now.goes == 0 && now.stands > 1 -> Pill(t("Resume all"), { app.actions.run { it.resumeAll() } }, Modifier.testTag("every"), icon = "resume")
    }
}

@Composable
private fun Hero(now: Now, waits: Boolean, open: String?, modifier: Modifier = Modifier) {
    val app = LocalApp.current
    val running = now.running
    val a by app.store.activity.collectAsStateWithLifecycle()
    val via by app.monitors.via.collectAsStateWithLifecycle()
    val beams = rememberBeams(running, app.store)
    val nav = LocalNav.current
    val hot by app.monitors.hot.collectAsStateWithLifecycle()
    val items by app.store.items.collectAsStateWithLifecycle()
    val held = remember(items) { items.all.firstOrNull { it.hold != null } }
    val queued = now.waiting.any { it.status == Status.QUEUED }
    val network = when (via) {
        Via.None -> t("No connection")
        Via.Wifi -> t("Wi-Fi")
        Via.Mobile -> t("Mobile data")
        Via.Other -> null
    }
    // The count of the core can be a moment behind the rows; without a row there is nothing to count.
    val count = if (running.isEmpty()) 0 else a.downloading.toInt()
    val trying by app.store.trying.collectAsStateWithLifecycle()
    val moving = a.moving(trying)
    val line = if (held?.hold == Hold.WIFI && running.isEmpty() && via == Via.Mobile) t("You're on mobile data now") else listOfNotNull(if (count > 0) t("{count} downloads", "count" to count) else if (running.isEmpty() && now.stands > 0) t("{count} downloads", "count" to now.stands) else null, network).joinToString(" · ")
    val phase by app.store.phase.collectAsStateWithLifecycle()
    val title = when {
        phase is Phase.Failed -> t("Not running")
        waits -> t("Loading…")
        // Between two short ones nothing runs for a moment, but the rest of the queue is on its way.
        running.isEmpty() -> held?.let { statusView(it.status, it.hold).label } ?: if (queued) statusView(Status.QUEUED).label else if (now.stands > 0) statusView(Status.PAUSED).label else if (via == Via.None) t("You're offline") else t("Ready")
        moving == 0 && count > 0 -> t("Retrying")
        else -> quiet(running, a.speed)
    }
    PrismHero(
        beams, modifier = modifier, dim = via == Via.None, still = hot || nav.sheets.isNotEmpty() || nav.covers > 0,
        speed = {
            // At rest it says how to begin.
            val rest = running.isEmpty() && held == null && !queued && now.stands == 0 && now.need.isEmpty() && phase == Phase.Ready && !waits && via != Via.None
            HeroSpeed(a.speed.toLong(), if (rest) t("Share a link here from any app, or paste it with +.").replace(" +", "\u00A0+") else if (title == t("You're offline")) t("Downloads start when you're connected again.") else line.ifEmpty { t("Ready") }, title = title) { Every(now) }
        },
        description = if (moving > 0) a.underWay(trying) + ", " + (title ?: formatSpeed(a.speed)) else title ?: t("Ready"),
    ) { i -> running.getOrNull(i)?.let { HeroRow(it, it.id == open) } }
}

/** What the head says instead of a speed, from the same states as the rows under it; `null` = the speed says it. */
@Composable
private fun quiet(running: List<Item>, speed: ULong): String? {
    val store = LocalApp.current.store
    val states = running.map { i -> key(i.id) { store.progress(i.id).collectAsStateWithLifecycle().value.let { p -> if (i.status.isActive()) p?.status ?: i.status else i.status } } }
    return together(states, speed > 0uL)?.let { statusView(it).label }
}

@Composable
private fun HeroRow(item: Item, selected: Boolean) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val doer = rememberDoer()
    val p = counted(app.store.progress(item.id).collectAsStateWithLifecycle().value)
    val n = numbers(item, p)
    val done = item.status == Status.COMPLETED
    val status = if (done) item.status else p?.status ?: item.status
    val percent = if (done) formatPercent(100.0) else n.fraction?.takeIf { !finishing(item, p) }?.let { formatPercent(it * 100.0) }
    val bytes = bytesLine(item, n).takeIf { it.isNotEmpty() }
    BeamRow(
        name = item.title,
        line = listOfNotNull(
            // Without a size there is no percent; then what is here says how far it is.
            percent ?: bytes.takeIf { status == Status.DOWNLOADING },
            when {
                item.looks(p) -> looking(item, p)
                status == Status.DOWNLOADING && n.speed > 0 -> formatSpeed(n.speed)
                status == Status.DOWNLOADING -> if (bytes == null || percent == null) p?.detail?.tr()?.takeIf { it.isNotEmpty() } ?: t("Connecting") else null
                done -> statusView(status).label
                else -> p?.detail?.tr()?.takeIf { it.isNotEmpty() } ?: statusView(status).label
            },
            n.etaSecs?.takeIf { n.speed > 0 && !done }?.let { formatEta(it) },
        ).joinToString(" · "),
        icon = if (done) "check" else item.tap(false).icon(item), action = item.tap(false).label() + ": " + item.title,
        onAction = { doer.tap(item, false) },
        onOpen = { nav.open("item", "id" to item.id) },
        modifier = Modifier.testTag("item.${item.id}").lit(item.id), file = item.media?.title.isNullOrBlank(), selected = selected,
    )
}
