package app.prism.mobile.nav

import androidx.activity.compose.LocalActivity
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.MutableTransitionState
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.compose.currentStateAsState
import androidx.lifecycle.repeatOnLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import app.prism.mobile.LocalApp
import app.prism.mobile.components.Message
import app.prism.mobile.components.MessageHost
import app.prism.mobile.components.OVER_BAR
import app.prism.mobile.components.SheetFrame
import app.prism.mobile.components.Text
import app.prism.mobile.components.ambient
import app.prism.mobile.components.ambientEdge
import app.prism.mobile.components.ambientFoot
import app.prism.mobile.components.press
import app.prism.mobile.components.readingTime
import app.prism.mobile.core.Folders
import app.prism.mobile.core.Phase
import app.prism.mobile.core.ffi.Event
import app.prism.mobile.core.ffi.SendState
import app.prism.mobile.core.underWay
import app.prism.mobile.core.tr
import app.prism.mobile.feature.browser.LateAnswer
import app.prism.mobile.feature.downloads.SlipHost
import app.prism.mobile.feature.downloads.rememberDoer
import app.prism.mobile.feature.onboarding.WelcomeHost
import app.prism.mobile.feature.player.LocalPlayer
import app.prism.mobile.feature.player.MINI_HEIGHT
import app.prism.mobile.feature.player.MiniPlayer
import app.prism.mobile.feature.player.miniPlayerShown
import app.prism.mobile.feature.send.SendHost
import app.prism.mobile.feature.send.send
import app.prism.mobile.feature.settings.KeepScreenOn
import app.prism.mobile.feature.settings.rememberPublicFolder
import app.prism.mobile.format.Tone
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.middleTruncate
import app.prism.mobile.format.shown
import app.prism.mobile.format.title
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.theme.Motion
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private const val ADD = "add"

/** How wide the rail is, with names and without them. */
private val NAMES = 220.dp
private val ICONS = 92.dp

/**
 * The frame of the app: the soft background, the bar or the rail by the width of the window, one
 * or two columns, sheets over them and messages at the bottom.
 */
@OptIn(ExperimentalComposeUiApi::class, ExperimentalLayoutApi::class)
@Composable
fun Shell(nav: Nav, screens: Screens) {
    val c = Prism.colors
    val app = LocalApp.current
    WelcomeHost(nav)
    KeepScreenOn()
    val fold = rememberFold(LocalActivity.current)
    BoxWithConstraints(
        // Tags of the UI tests are visible to uiautomator and adb.
        Modifier.fillMaxSize().ambient(c.canvas, c.ambient1, c.ambient2).semantics { testTagsAsResourceId = true },
    ) {
        // The density is read here on purpose: when only it changes (Display size in the system's
        // settings), the pixels stay the same and `maxWidth` would keep the old layout.
        val density = LocalDensity.current
        val wide = with(density) { constraints.maxWidth.toDp() }
        val tall = with(density) { constraints.maxHeight.toDp() }
        val window = Window(
            Width.of(wide), low = tall < 480.dp && wide < 1000.dp, hinge = fold?.bounds,
            tabletop = fold != null && fold.state == androidx.window.layout.FoldingFeature.State.HALF_OPENED && fold.orientation == androidx.window.layout.FoldingFeature.Orientation.HORIZONTAL,
            book = fold != null && fold.isSeparating && fold.orientation == androidx.window.layout.FoldingFeature.Orientation.VERTICAL,
        )
        val twoPane = window.width == Width.Expanded || window.book && wide >= 600.dp
        // Before anything is drawn, so a detail never shows in both places.
        remember(twoPane) { nav.arrange(twoPane) }
        val holder = rememberSaveableStateHolder()
        val stores = viewModel { EntryStores() }
        LaunchedEffect(nav) {
            var before = nav.alive
            snapshotFlow { nav.alive }.collect { alive ->
                (before - alive).forEach(holder::removeState)
                // After the change on the screen ends nothing of the closed ones is drawn.
                kotlinx.coroutines.delay(450)
                stores.keep(nav.alive)
                before = alive
            }
        }
        CompositionLocalProvider(LocalNav provides nav, LocalWindow provides window) {
            val screen = screens[nav.top.route.name]
            val full = screen.kind == Kind.Full || nav.covers > 0
            val keyboard = WindowInsets.isImeVisible
            val covered = nav.sheets.isNotEmpty()
            var column by remember { mutableStateOf<Column2?>(null) }
            val size = Size(constraints.maxWidth.toFloat(), constraints.maxHeight.toFloat())
            // A sheet takes the whole attention of a screen reader.
            Box(Modifier.fillMaxSize().then(if (covered) Modifier.clearAndSetSemantics { } else Modifier)) {
                // Split in the fold, a rail with names would leave the list too little.
                val split = fold?.bounds?.takeIf { twoPane && fold.orientation == androidx.window.layout.FoldingFeature.Orientation.VERTICAL }
                Frame(nav, screens, holder, stores, bar = !full && !keyboard, names = window.width == Width.Expanded && !window.low && split == null, rail = !full, split) { column = it }
                val top = WindowInsets.safeDrawing.asPaddingValues().calculateTopPadding()
                if (!full && screen.kind != Kind.Stage && top > 0.dp) Box(Modifier.fillMaxWidth().height(top + 6.dp).ambientEdge(size, c.canvas, c.ambient1, c.ambient2))
            }
            val right = if (window.book && fold != null) with(LocalDensity.current) { fold.bounds.right.toDp() } else 0.dp
            Sheets(nav, screens, dialog = window.width != Width.Compact, right, holder, stores)
            MobileDataNote()
            // It stands for long: never over the buttons of a full page or a sheet, nor over what is being typed.
            OwnFolderNote(!full && !covered && !keyboard)
            SendHost(nav)
            LateAnswer(nav)
            OnceEvents(nav, screens)
            PlayerEnds(nav)
            // In a sheet over its buttons at the bottom.
            val lift = if (covered) 88.dp else if (window.width == Width.Compact && !full && !keyboard) BAR + OVER_BAR else OVER_BAR
            // Beside details it stands over the list: the buttons of the details end at the bottom too.
            val over = column.takeIf { !covered }
            Column(
                (if (over != null) Modifier.align(Alignment.BottomStart).padding(start = over.start).width(over.width) else Modifier.align(Alignment.BottomCenter))
                    .windowInsetsPadding(WindowInsets.safeDrawing.only(if (over != null) WindowInsetsSides.Bottom else WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal)).padding(bottom = lift),
                Arrangement.spacedBy(8.dp), Alignment.CenterHorizontally,
            ) {
                if (nav.picking == 0 || covered) MessageHost(app.messages)
                // Under a sheet the button in it says the same.
                SlipHost(!full && !covered && nav.picking == 0 && app.messages.current.let { it == null || it.stands }, home = nav.top.route.name == Tab.Downloads.route)
            }
        }
    }
}

/** Stopped from the small player or the notification: no page of the player waits under another tab, or it would play it all again. */
@Composable
private fun PlayerEnds(nav: Nav) {
    val player = LocalPlayer
    LaunchedEffect(player, nav) {
        var plays = false
        player.state.collect { s ->
            // A page that is being looked at says itself that it ended.
            if (s == null && plays && player.views == 0) nav.leave("player")
            plays = s != null
        }
    }
}

/** Something stands over the bar already: Undo or an error first, then the slip of a download, then the small player. */
@Composable
private fun taken(nav: Nav): Boolean = LocalApp.current.run { messages.current != null || slips.shown } || nav.picking > 0

@Composable
private fun SmallPlayer(nav: Nav, room: Boolean = true) {
    val fade = Prism.motion.fade<Float>()
    AnimatedVisibility(room && !taken(nav), enter = fadeIn(fade), exit = fadeOut(fade)) { MiniPlayer() }
}

/** What the core asks for once: open a finished file ("Open finished files"), say what no button solves. */
@Composable
private fun OnceEvents(nav: Nav, screens: Screens) {
    val app = LocalApp.current
    val doer by rememberUpdatedState(rememberDoer())
    val owner = LocalLifecycleOwner.current
    LaunchedEffect(owner) {
        // Android lets no app come up by itself, and nothing opens over a film or the first steps.
        owner.lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            app.store.events.collect { e ->
                if (e !is Event.OpenFile || screens[nav.top.route.name].kind == Kind.Full) return@collect
                // An archive that was extracted by itself comes with its new folder.
                if (withContext(Dispatchers.IO) { File(e.path).isDirectory }) nav.open(Tab.Files.route, "path" to e.path)
                else app.store.items.value[e.id]?.let { doer.open(it) }
            }
        }
    }
    LaunchedEffect(owner) {
        owner.lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            app.wish.collect { w ->
                app.wish.value = null
                val item = app.store.items.value[(w ?: return@collect).id] ?: return@collect
                if (w.files) doer.sheet("files", listOf(item.id)) else doer.open(item)
            }
        }
    }
    val haptics = Prism.haptics
    LaunchedEffect(owner, haptics) {
        owner.lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            var last = 0L
            app.store.events.collect { e ->
                // Many small ones that end in a row are felt as one.
                if (e !is Event.Completed || android.os.SystemClock.uptimeMillis() - last < 2000) return@collect
                last = android.os.SystemClock.uptimeMillis()
                haptics.done()
            }
        }
    }
    LaunchedEffect(app) {
        app.store.events.collect { e ->
            if (e is Event.Message) app.messages.toast(listOfNotNull(e.text.tr(), e.detail?.lines()?.take(2)?.joinToString(", ") { shown(it) }).joinToString("\n"), "warning", Tone.Warning)
        }
    }
}

/**
 * What waits for Wi-Fi is said once and quietly: it stands at home under "Needs you" with the same
 * button, so nothing is lost when the message goes. Out of the app a notification says it.
 */
@Composable
private fun MobileDataNote() {
    val app = LocalApp.current
    val question by app.store.mobileDataQuestion.collectAsStateWithLifecycle()
    val front by LocalLifecycleOwner.current.lifecycle.currentStateAsState()
    val note = remember { arrayOfNulls<Message>(1) }
    LaunchedEffect(question?.ids?.toSet(), front) {
        val q = question
        if (q == null) {
            // Answered, or Wi-Fi is here: it isn't true any more.
            note[0]?.let(app.messages::dismiss)
            note[0] = null
            return@LaunchedEffect
        }
        if (front != Lifecycle.State.RESUMED) return@LaunchedEffect
        // Wi-Fi often drops only for a moment.
        delay(1200)
        val said = app.slips.current?.ids.orEmpty()
        val new = q.ids.filter { it !in said }
        if (new.isNotEmpty()) {
            val what = new.singleOrNull()?.let { app.store.items.value[it]?.title }?.let { shown(middleTruncate(it, 34)) } ?: t("{count} downloads", "count" to new.size)
            app.messages.toast(listOfNotNull(t("Waiting for Wi-Fi") + ": " + what, q.size?.let { formatBytes(it) }).joinToString(" · "), "cellular", Tone.Neutral, t("Download now")) { app.scope.launch { app.asks.mobileData(q, true) } }
            note[0] = app.messages.current
        }
        delay(app.readingTime(7000))
        app.asks.mobileData(q, false)
    }
}

/** Android 10, after a no to saving into Download: said once, with the way to change it. */
@Composable
private fun OwnFolderNote(room: Boolean) {
    val app = LocalApp.current
    val own by app.asks.own.collectAsStateWithLifecycle()
    val front by LocalLifecycleOwner.current.lifecycle.currentStateAsState()
    val allow by rememberUpdatedState(rememberPublicFolder())
    val other = app.messages.current
    LaunchedEffect(own, front, other, room) {
        if (!own || front != Lifecycle.State.RESUMED) return@LaunchedEffect
        // Allowed meanwhile, here or in the system's settings.
        if (!Folders.needsPermission(app)) {
            app.asks.untold(false)
            if (other?.stands == true) app.messages.dismiss(other)
        } else if (!room) {
            if (other?.stands == true) app.messages.dismiss(other)
        } else if (other == null) app.messages.stand(
            t("Without access, files go to Prism's own folder. Uninstalling Prism deletes them."), "folder", t("Allow"),
            onAction = { app.asks.untold(false); allow() }, onAway = { app.asks.untold(false) },
        )
    }
}

/** The bar, always as high and in the same place, and the space under it. */
private val HIGH = 70.dp
private val GAP = 12.dp

/** The height of the bar with the space under it. */
private val BAR = HIGH + GAP

/** Behind the upper part of the bar a list fades away; nothing over the bar gets darker by it. */
private val FADES = 40.dp

/** The height of a slip or a message over the bar, with the gap under it. */
private val SLIP = 88.dp

/** The same of the small player. */
private val MINI = MINI_HEIGHT + OVER_BAR

/** Where the list stands when details are beside it. */
private data class Column2(val start: Dp, val width: Dp)

/**
 * The bar or the rail, and what is opened. One function for all widths: `rememberSaveable` finds its
 * values by the place in the tree, so a screen has to stand in the same one before and after the
 * phone turns. Then it isn't even built anew.
 */
@Composable
private fun Frame(nav: Nav, screens: Screens, holder: androidx.compose.runtime.saveable.SaveableStateHolder, stores: EntryStores, bar: Boolean, names: Boolean, rail: Boolean, split: android.graphics.Rect?, onColumn: (Column2?) -> Unit) {
    val c = Prism.colors
    val safe = WindowInsets.safeDrawing
    val window = LocalWindow.current
    val narrow = window.width == Width.Compact
    // Where a tab's screen stood, to know the way of the change.
    val depths = remember { HashMap<Long, Pair<Tab, Int>>() }
    // With nothing in the list there are no details to show: the first steps get the whole width.
    val store = LocalApp.current.store
    val items by store.items.collectAsStateWithLifecycle()
    val phase by store.phase.collectAsStateWithLifecycle()
    val none by remember { derivedStateOf { phase == Phase.Ready && items.all.none { !it.trashed } } }
    Row(Modifier.fillMaxSize()) {
        // A new one for another layout: after a turn the rail is there at once, it doesn't push the list aside.
        key(narrow) { AnimatedVisibility(rail && !narrow) { Rail(nav, names) } }
        // One column on a middle width has bigger margins.
        val margin = if (window.width == Width.Medium && !nav.twoPane) 24.dp else 0.dp
        // The small player stands over the ends of lists too, and so does a slip or a message.
        val over = LocalApp.current.run { messages.current != null || slips.shown } && nav.picking == 0
        val player = rail && miniPlayerShown()
        // While something is being chosen, the bar of the choice stands in its place.
        // A web page isn't laid out again for what stands over its end only for a moment.
        val reads = nav.top.route.name == app.prism.mobile.feature.browser.Browser.PAGE
        val mini = if (nav.picking > 0) 0.dp else if (rail && over && !reads) SLIP else if (player) MINI else 0.dp
        val ends = safe.only(WindowInsetsSides.Vertical + WindowInsetsSides.End).asPaddingValues() + PaddingValues(start = margin, end = margin, bottom = 8.dp)
        val above = ends + PaddingValues(bottom = mini)
        // A slip lies over the list only; what stands beside it keeps its height.
        val aside = ends + PaddingValues(bottom = if (player && !over) MINI else 0.dp)
        // The columns meet in the fold: the first one ends where it is.
        val first = split?.let { with(LocalDensity.current) { it.left.toDp() } - (if (names) NAMES else ICONS) - safe.asPaddingValues().calculateStartPadding(LocalLayoutDirection.current) }
        val gap = split?.let { with(LocalDensity.current) { it.width().toDp() } } ?: 0.dp
        Box(Modifier.weight(1f).fillMaxHeight()) {
            val stack = nav.stack()
            stack.forEachIndexed { i, e -> depths[e.id] = nav.tab to i }
            val top = stack.last()
            val list = nav.left(stack)
            // One scene for a list whatever is beside it, so choosing a row never redraws the list.
            val scene = list ?: top
            // What Back leads to, as `Nav.back` goes: the gesture shows it before the finger lets go.
            val below = stack.take(stack.indexOf(scene))
            val before = when {
                list != null && top !== list -> null
                below.isEmpty() -> null
                else -> nav.left(below) ?: below.last()
            }
            // Another tab is there at once: in a change a part of the one that was left was seen over it.
            key(nav.tab) { Scenes(
                scene, before, { it.id },
                depth = { a, b ->
                    val x = depths[a.id]
                    val y = depths[b.id]
                    if (!narrow || x == null || y == null || x.first != y.first) null else y.second - x.second
                },
                onBack = { nav.back() }, Modifier.fillMaxSize(),
            ) { entry ->
                val s = screens[entry.route.name]
                val detail = if (s.kind == Kind.List) nav.beside(entry) else null
                // A phone on its side has no room for a column that nobody asked for.
                val empty = s.empty.takeIf { nav.twoPane && s.kind == Kind.List && !window.low && !(none && nav.tab == Tab.Downloads) }
                val beside = detail != null || empty != null
                val space = when {
                    s.kind == Kind.Full -> PaddingValues(0.dp)
                    narrow -> safe.asPaddingValues() + PaddingValues(bottom = (if (bar) BAR + 12.dp else 8.dp) + mini)
                    beside -> above.without(LocalLayoutDirection.current)
                    else -> above
                }
                Row(Modifier.fillMaxSize()) {
                    val density = LocalDensity.current
                    val placed = Modifier.onPlaced { at ->
                        if (entry.id == scene.id) onColumn(if (beside) with(density) { Column2(at.positionInRoot().x.toDp(), at.size.width.toDp()) } else null)
                    }
                    Box((if (beside && first != null) Modifier.width(first) else Modifier.weight(1f)).then(placed)) {
                        CompositionLocalProvider(LocalSpace provides space) { EntryContent(entry, screens, holder, stores) }
                    }
                    if (beside) {
                        Spacer(Modifier.width(gap))
                        Box(
                            // It ends over the small player, which would lie on its buttons.
                            Modifier.padding(aside).padding(top = 8.dp, start = if (first != null) 12.dp else 0.dp, end = 12.dp).weight(1.15f).fillMaxHeight()
                                // The box ends over the bars of the system: its screen must not count them once more.
                                .clip(Radii.card).consumeWindowInsets(safe).background(c.raised, Radii.card).border(1.dp, c.line, Radii.card),
                        ) {
                            // While rows are being chosen, their buttons are the only ones: another "Delete" beside them would be for another file.
                            val rests = nav.picking > 0 && nav.tab == Tab.Downloads && (detail == null || detail.route.name == "item")
                            val dim by animateFloatAsState(if (rests) 0.35f else 1f, Prism.motion.fade(), label = "dim")
                            Box(Modifier.fillMaxSize().graphicsLayer { alpha = dim }) { CompositionLocalProvider(LocalSpace provides PaddingValues(0.dp)) {
                                if (detail == null) empty?.invoke() else Scenes(
                                    detail, null, { it.id }, { _, _ -> null }, {}, Modifier.fillMaxSize(),
                                ) { EntryContent(it, screens, holder, stores) }
                                // Closed, the detail of a download would only show again (its column is never
                                // empty), and Back would seem to do nothing.
                                val same = empty != null && nav.tab == Tab.Downloads && entry.id < 0
                                androidx.activity.compose.BackHandler(detail != null && !same && nav.sheets.isEmpty()) { nav.back() }
                            } }
                            if (rests) Box(Modifier.fillMaxSize().pointerInput(Unit) { awaitPointerEventScope { while (true) awaitPointerEvent(PointerEventPass.Initial).changes.forEach { it.consume() } } })
                        }
                    }
                }
            } }
            if (narrow) {
                // A list fades out under the bar, so its text never mixes with the names of the tabs.
                if (bar && nav.top.route.name != app.prism.mobile.feature.browser.Browser.PAGE) Foot(Modifier.align(Alignment.BottomCenter).height(BAR + safe.asPaddingValues().calculateBottomPadding()))
                Bottom(nav, bar, Modifier.align(Alignment.BottomCenter))
            } else Box(Modifier.align(Alignment.BottomCenter).widthIn(max = 560.dp).padding(ends).padding(horizontal = 16.dp)) { if (rail) SmallPlayer(nav, room = bar) }
        }
    }
}

/**
 * The small player and the bar with the tabs. Under a keyboard and the first steps the bar isn't
 * seen, but it never leaves its place: it only fades, or it would jump with every tab where one writes.
 */
@Composable
private fun Bottom(nav: Nav, bar: Boolean, modifier: Modifier) {
    val fade = Prism.motion.fade<Float>()
    AnimatedVisibility(bar, modifier, enter = fadeIn(fade), exit = fadeOut(fade)) {
        Column(Modifier.navigationBarsPadding().padding(horizontal = 16.dp).padding(bottom = GAP), Arrangement.spacedBy(OVER_BAR)) {
            SmallPlayer(nav)
            BottomBar(nav)
        }
    }
}

/** The light of the page over the end of what scrolls: nothing of it is seen beside or behind the bar. */
@Composable
private fun Foot(modifier: Modifier) {
    val c = Prism.colors
    val window = LocalWindowInfo.current.containerSize
    Box(modifier.fillMaxWidth().ambientFoot(Size(window.width.toFloat(), window.height.toFloat()), c.canvas, c.ambient1, c.ambient2, FADES))
}

@Composable
private fun Sheets(nav: Nav, screens: Screens, dialog: Boolean, from: Dp, holder: androidx.compose.runtime.saveable.SaveableStateHolder, stores: EntryStores) {
    class Shown(val entry: Entry) {
        val visible = MutableTransitionState(false)
    }
    // Sheets that are open, and those just leaving.
    val shown = remember { mutableStateListOf<Shown>() }
    val open = nav.sheets.toList()
    SideEffect {
        for (e in open) if (shown.none { it.entry.id == e.id }) shown += Shown(e)
        shown.forEach { s -> s.visible.targetState = open.any { it.id == s.entry.id } }
        shown.removeAll { !it.visible.targetState && it.visible.isIdle && !it.visible.currentState }
    }
    for (s in shown) key(s.entry.id) {
        // Read here, so that a sheet that ended leaving is taken away.
        s.visible.isIdle
        SheetFrame(s.visible, dialog, onClose = { nav.close(s.entry) }, from) {
            CompositionLocalProvider(LocalSpace provides PaddingValues(0.dp)) { EntryContent(s.entry, screens, holder, stores) }
        }
    }
}

/** The same without the end: another column stands there. */
private fun PaddingValues.without(way: androidx.compose.ui.unit.LayoutDirection) =
    PaddingValues(start = calculateStartPadding(way), top = calculateTopPadding(), bottom = calculateBottomPadding())

private operator fun PaddingValues.plus(o: PaddingValues): PaddingValues {
    val a = this
    return object : PaddingValues {
        override fun calculateLeftPadding(layoutDirection: androidx.compose.ui.unit.LayoutDirection) = a.calculateLeftPadding(layoutDirection) + o.calculateLeftPadding(layoutDirection)
        override fun calculateRightPadding(layoutDirection: androidx.compose.ui.unit.LayoutDirection) = a.calculateRightPadding(layoutDirection) + o.calculateRightPadding(layoutDirection)
        override fun calculateTopPadding() = a.calculateTopPadding() + o.calculateTopPadding()
        override fun calculateBottomPadding() = a.calculateBottomPadding() + o.calculateBottomPadding()
    }
}

// ----- the bar and the rail -----------------------------------------------------------------------

/** Labels of the bar grow with the text size only a little, or they wouldn't fit; the rest does. */
@Composable
private fun BarText(most: Float = 1.2f, content: @Composable () -> Unit) {
    val d = LocalDensity.current
    CompositionLocalProvider(LocalDensity provides Density(d.density, d.fontScale.coerceAtMost(most)), content = content)
}

@Composable
private fun BottomBar(nav: Nav) {
    val c = Prism.colors
    BarText {
        BoxWithConstraints(Modifier.widthIn(max = 520.dp).fillMaxWidth()) {
            val label = tabStyle(maxWidth)
            val moves = Prism.motion.moves
            // Where the light stands and its colour: read only while drawing, so gliding draws nothing else again.
            val at = animateDpAsState(lightAt(nav.tab.ordinal, maxWidth), if (moves) tween(250, easing = Motion.STANDARD) else snap(), label = "light")
            val ray = animateColorAsState(c.ray(nav.tab.ordinal), if (moves) tween(250, easing = Motion.STANDARD) else snap(), label = "ray")
            Row(
                Modifier.fillMaxWidth().then(if (Prism.motion.shadows) (if (c.dark) Modifier.shadow(20.dp, Radii.bar, clip = false) else Modifier.shadow(14.dp, Radii.bar, clip = false, ambientColor = c.text.copy(alpha = 0.25f), spotColor = c.text.copy(alpha = 0.35f))) else Modifier)
                    .then(if (Prism.motion.shadows) Modifier.drawBehind { glow(at.value, ray.value) } else Modifier)
                    .background(c.glass, Radii.bar).border(1.dp, c.line2, Radii.bar).height(HIGH).clip(Radii.bar).drawBehind { light(at.value, ray.value, if (c.dark) 0.42f else 0.34f) }
                    .padding(horizontal = 6.dp).selectableGroup(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TabButton(nav, Tab.Downloads, label, Modifier.weight(1f))
                TabButton(nav, Tab.Files, label, Modifier.weight(1f))
                AddButton(nav, Modifier.padding(horizontal = 4.dp))
                TabButton(nav, Tab.Browser, label, Modifier.weight(1f))
                TabButton(nav, Tab.Send, label, Modifier.weight(1f))
            }
        }
    }
}

/** The middle of the [n]-th tab in a bar this wide: two stand before the button "+" and two after it. */
internal fun lightAt(n: Int, bar: Dp): Dp {
    val plus = 62.dp
    val one = (bar - 12.dp - plus) / 4
    return 6.dp + one * (n + 0.5f) + if (n > 1) plus else 0.dp
}

/** The light on the open tab: a bright edge at the top of the bar and a cone that falls from it on the icon and its name. */
private fun DrawScope.light(at: Dp, ray: Color, strong: Float) {
    val x = if (layoutDirection == LayoutDirection.Rtl) size.width - at.toPx() else at.toPx()
    val low = size.height.coerceAtMost(60.dp.toPx())
    val cone = Path().apply {
        moveTo(x - 21.dp.toPx(), 0f)
        lineTo(x + 21.dp.toPx(), 0f)
        lineTo(x + 40.dp.toPx(), low)
        lineTo(x - 40.dp.toPx(), low)
        close()
    }
    drawPath(cone, Brush.verticalGradient(listOf(ray.copy(alpha = strong), ray.copy(alpha = 0f)), 0f, low))
    val high = 4.dp.toPx()
    val round = CornerRadius(high)
    drawPath(Path().apply { addRoundRect(RoundRect(x - 23.dp.toPx(), 0f, x + 23.dp.toPx(), high, bottomLeftCornerRadius = round, bottomRightCornerRadius = round)) }, ray)
}

/** What shines from that edge over the bar. */
private fun DrawScope.glow(at: Dp, ray: Color) {
    val middle = Offset(if (layoutDirection == LayoutDirection.Rtl) size.width - at.toPx() else at.toPx(), 2.dp.toPx())
    val r = 36.dp.toPx()
    scale(1f, 0.36f, middle) { drawCircle(Brush.radialGradient(0f to ray.copy(alpha = 0.7f), 0.55f to ray.copy(alpha = 0.32f), 1f to ray.copy(alpha = 0f), center = middle, radius = r), r, middle) }
}

/** On a phone 360 dp wide the longest name doesn't fit by a hair: all four get a little smaller then. */
@Composable
private fun tabStyle(bar: Dp): TextStyle {
    // The same letters whether it is open or not: bolder ones are wider, and the name jumped.
    val type = Prism.type.tab.copy(fontWeight = FontWeight.SemiBold)
    val names = Tab.entries.map { t(it.label) }
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    return remember(bar, type, names, measurer, density) {
        val room = with(density) { ((bar - 20.dp - (HIGH - 16.dp)) / 4 - 3.dp).toPx() }
        val widest = names.maxOf { measurer.measure(it, type, maxLines = 1, density = density).size.width }
        if (widest <= room) type else type.copy(fontSize = type.fontSize * (room / widest).coerceAtLeast(0.8f))
    }
}

/** What a screen reader says: the ring and the number over Downloads are only for the eyes. */
@Composable
private fun spoken(tab: Tab): String {
    val app = LocalApp.current
    if (tab == Tab.Send) {
        val from by remember { app.send.state.map { s -> s.transfers.firstOrNull { it.incoming && it.state == SendState.SENDING }?.device }.distinctUntilChanged() }.collectAsStateWithLifecycle(null)
        return from?.let { t(tab.label) + ", " + t("Receiving from {device}", "device" to shown(it)) } ?: t(tab.label)
    }
    if (tab != Tab.Downloads) return t(tab.label)
    val runs by remember { combine(app.store.activity, app.store.trying) { a, trying -> a.underWay(trying) }.distinctUntilChanged() }.collectAsStateWithLifecycle(null)
    return listOfNotNull(t(tab.label), runs).joinToString(", ")
}

@Composable
private fun TabButton(nav: Nav, tab: Tab, label: TextStyle, modifier: Modifier) {
    val c = Prism.colors
    val on = nav.tab == tab
    val ink = if (on) c.rayInk(tab.ordinal) else c.text2
    val name = t(tab.label)
    val spoken = spoken(tab)
    Column(
        modifier.fillMaxHeight().testTag(tab.tag).selectable(on, remember { MutableInteractionSource() }, null, role = Role.Tab) { nav.tap(tab) }.semantics { contentDescription = spoken },
        Arrangement.spacedBy(2.dp, Alignment.CenterVertically), Alignment.CenterHorizontally,
    ) {
        Box(Modifier.size(36.dp, 32.dp), Alignment.Center) {
            when (tab) {
                Tab.Downloads -> DownloadsIcon(ink)
                Tab.Send -> SendIcon(ink)
                else -> Icon(tab.icon, null, size = 23.dp, tint = ink)
            }
        }
        Text(name, Modifier.clearAndSetSemantics { }, style = label, color = ink, maxLines = 1)
    }
}

@Composable
private fun AddButton(nav: Nav, modifier: Modifier = Modifier, label: Boolean = false, high: Dp = 54.dp) {
    val c = Prism.colors
    val name = t("Add download")
    val shape = androidx.compose.foundation.shape.RoundedCornerShape(19.dp)
    Row(
        modifier.testTag(ADD).press(shape) { nav.open(ADD) }.background(c.accentSolid, shape).defaultMinSize(54.dp, high)
            .semantics { contentDescription = name }.then(if (label) Modifier.fillMaxWidth().padding(horizontal = 16.dp) else Modifier),
        Arrangement.spacedBy(12.dp, if (label) Alignment.Start else Alignment.CenterHorizontally), Alignment.CenterVertically,
    ) {
        Icon("plus", null, size = 26.dp, tint = c.onAccent)
        if (label) Text(name, Modifier.clearAndSetSemantics { }, style = Prism.type.button, color = c.onAccent, maxLines = 2)
    }
}

/** The same light in the rail: it comes from the edge at its side. */
private fun DrawScope.side(ray: Color, there: Float, strong: Float, shines: Boolean) = scale(if (layoutDirection == LayoutDirection.Rtl) -1f else 1f, 1f) {
    drawRect(Brush.horizontalGradient(listOf(ray.copy(alpha = strong * there), ray.copy(alpha = 0.04f * there))))
    val middle = Offset(2.dp.toPx(), center.y)
    val r = 26.dp.toPx()
    if (shines) scale(0.5f, 1f, middle) { drawCircle(Brush.radialGradient(listOf(ray.copy(alpha = 0.55f * there), ray.copy(alpha = 0f)), middle, r), r, middle) }
    val high = 32.dp.toPx().coerceAtMost(size.height)
    drawRoundRect(ray, Offset(0f, center.y - high / 2), Size(4.dp.toPx(), high), CornerRadius(2.dp.toPx()), alpha = there)
}

/** The rail of a wide window: icons, or icons with names from 840 dp. */
@Composable
private fun Rail(nav: Nav, names: Boolean) {
    // A phone on its side: closer together, so that no tab ends cut by the edge.
    val low = LocalWindow.current.low
    BarText(if (names) 1.2f else 1.1f) {
        BoxWithConstraints(Modifier.fillMaxHeight().windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Vertical + WindowInsetsSides.Start))) {
            // On a small phone even that isn't enough: without the words all five still fit.
            val bare = low && maxHeight < 324.dp
            Column(
                Modifier.fillMaxHeight()
                    .width(if (names) NAMES else ICONS).verticalScroll(rememberScrollState()).padding(horizontal = if (names) 12.dp else 8.dp, vertical = if (bare) 0.dp else if (low) 4.dp else 12.dp).selectableGroup(),
                Arrangement.spacedBy(if (low) 0.dp else 6.dp), Alignment.CenterHorizontally,
            ) {
                AddButton(nav, Modifier.padding(bottom = if (bare) 0.dp else if (low) 4.dp else 10.dp), label = names, high = if (bare) 44.dp else if (low) 48.dp else 54.dp)
                for (tab in Tab.entries) RailItem(t(tab.label), tab.icon, tab.tag, nav.tab == tab && nav.stack().none { it.route.name == SETTINGS }, names, spoken(tab), bare) { nav.place(tab) }
                if (!bare) Spacer(Modifier.height(if (low) 4.dp else 16.dp))
                RailItem(t("Settings"), "settings", "settings", nav.stack().any { it.route.name == SETTINGS }, names, bare = bare) { nav.settings() }
            }
        }
    }
}

@Composable
private fun RailItem(label: String, icon: String, tag: String, on: Boolean, names: Boolean, spoken: String = label, bare: Boolean = false, onClick: () -> Unit) {
    val c = Prism.colors
    // Settings are no part with a colour of its own.
    val part = Tab.entries.firstOrNull { it.tag == tag }?.ordinal
    val ink = if (!on) c.text2 else part?.let(c::rayInk) ?: c.accent
    val ray = part?.let(c::ray) ?: c.accent
    val shines = Prism.motion.shadows
    val lit = animateFloatAsState(if (on) 1f else 0f, Prism.motion.fade(), label = "light")
    val base = Modifier.fillMaxWidth().testTag(tag).press(Radii.button, shrink = false, role = Role.Tab, onClick = onClick)
        .clip(Radii.button).drawBehind { if (lit.value > 0f) side(ray, lit.value, if (c.dark) 0.34f else 0.28f, shines) }
        .semantics {
            contentDescription = spoken
            this[androidx.compose.ui.semantics.SemanticsProperties.Selected] = on
        }
    val picture: @Composable () -> Unit = {
        when (tag) {
            Tab.Downloads.tag -> DownloadsIcon(ink)
            Tab.Send.tag -> SendIcon(ink)
            else -> Icon(icon, null, tint = ink)
        }
    }
    if (names) {
        Row(base.defaultMinSize(minHeight = 52.dp).padding(horizontal = 16.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
            Box(Modifier.width(24.dp), Alignment.Center) { Box(Modifier.wrapContentSize(unbounded = true)) { picture() } }
            Text(label, style = Prism.type.bodyStrong, color = ink, maxLines = 1)
        }
    } else {
        Column(base.defaultMinSize(minHeight = if (LocalWindow.current.low) 48.dp else 60.dp).padding(vertical = if (bare) 0.dp else if (LocalWindow.current.low) 2.dp else 8.dp), Arrangement.spacedBy(if (LocalWindow.current.low) 2.dp else 4.dp, Alignment.CenterVertically), Alignment.CenterHorizontally) {
            picture()
            if (!bare) Text(label, style = Prism.type.tab, color = ink, maxLines = 1)
        }
    }
}
