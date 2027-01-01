package app.prism.mobile.feature.downloads

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.BarButton
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.OVER_BAR
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.Text
import app.prism.mobile.components.ambientEdge
import app.prism.mobile.components.floats
import app.prism.mobile.core.Phase
import app.prism.mobile.core.isActive
import app.prism.mobile.core.label
import app.prism.mobile.core.moving
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.LocalWindow
import app.prism.mobile.nav.Picking
import app.prism.mobile.nav.Width
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlin.math.abs
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch


/** The downloads being chosen in one list. */
@Stable
class Chosen(start: Set<String> = emptySet()) {
    var chosen by mutableStateOf(start)
    val on get() = chosen.isNotEmpty()

    fun toggle(id: String) {
        chosen = if (id in chosen) chosen - id else chosen + id
    }

    fun stop() {
        chosen = emptySet()
    }

    internal companion object {
        /** More ids than this would make the saved state too big for the system. */
        private const val MOST = 500
        val saver = Saver<Chosen, ArrayList<String>>(save = { c -> ArrayList(c.chosen.takeIf { it.size <= MOST }.orEmpty()) }, restore = { Chosen(it.toSet()) })
    }
}

/** @param trash The list shows the trash: only what is there can be chosen in it. */
@Composable
internal fun rememberChosen(trash: Boolean): Chosen {
    val app = LocalApp.current
    val choice = rememberSaveable(saver = Chosen.saver) { Chosen() }
    // Deleted, restored or removed from elsewhere: a row that this list doesn't show can't be chosen.
    val items by app.store.items.collectAsStateWithLifecycle()
    val phase by app.store.phase.collectAsStateWithLifecycle()
    LaunchedEffect(items, phase, trash) {
        if (phase == Phase.Ready && choice.on) choice.chosen.filterTo(LinkedHashSet()) { items[it]?.trashed == trash }.let { if (it.size != choice.chosen.size) choice.chosen = it }
    }
    BackHandler(choice.on) { choice.stop() }
    Picking(choice.on)
    return choice
}

/** The buttons for the chosen rows, over the bar. */
@Composable
internal fun BoxScope.PickedHost(choice: Chosen, missing: Set<String>, bottom: Dp) {
    val motion = Prism.motion
    Column(Modifier.align(Alignment.BottomCenter).padding(bottom = bottom + pickedGap()), horizontalAlignment = Alignment.CenterHorizontally) {
        AnimatedVisibility(
            choice.on, enter = fadeIn(motion.fade()) + slideInVertically(motion.enter()) { if (motion.moves) it / 2 else 0 },
            exit = fadeOut(motion.fade()) + slideOutVertically(motion.exit()) { if (motion.moves) it / 2 else 0 },
        ) { PickedBar(choice, missing) }
    }
}

/** A screen ends a little over the bar of the app; the buttons stand over that as everything that floats. */
@Composable
internal fun pickedGap(): Dp = if (LocalWindow.current.width == Width.Compact) OVER_BAR - 12.dp else OVER_BAR - 8.dp

/** Instead of the header while downloads are being chosen. */
@Composable
internal fun PickedHeader(home: Chosen, ids: List<String>) {
    val all = home.chosen.containsAll(ids)
    Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 16.dp, top = 12.dp, bottom = 8.dp).heightIn(min = 48.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
        Text(t("Selected: {count}", "count" to home.chosen.size), Modifier.weight(1f).semantics { heading(); liveRegion = LiveRegionMode.Polite }, style = Prism.type.h2, maxLines = 1)
        PrismButton(if (all) t("Select none") else t("Select all"), { home.chosen = if (all) emptySet() else home.chosen + ids }, kind = ButtonKind.Ghost, small = true)
        IconButton("close", t("Cancel the selection"), { home.stop() }, Modifier.testTag("pick.stop"), filled = true, size = 44.dp)
    }
}

/** The same while the list is scrolled: how many, all of them, and the way out stay under the status bar. */
@Composable
internal fun ChosenHead(count: Int, top: Dp, onAll: (() -> Unit)?, onStop: () -> Unit, modifier: Modifier = Modifier) {
    val c = Prism.colors
    val window = LocalWindowInfo.current.containerSize
    Box(modifier.fillMaxWidth().testTag("pick.head")) {
        Box(Modifier.matchParentSize().ambientEdge(Size(window.width.toFloat(), window.height.toFloat()), c.canvas, c.ambient1, c.ambient2, solid = 0.86f))
        Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 16.dp, top = top + 6.dp, bottom = 20.dp).heightIn(min = 44.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
            Text(t("Selected: {count}", "count" to count), Modifier.weight(1f), Prism.type.h3, maxLines = 1)
            if (onAll != null) PrismButton(t("Select all"), onAll, Modifier.testTag("pick.all"), kind = ButtonKind.Ghost, small = true)
            IconButton("close", t("Cancel the selection"), onStop, filled = true, size = 40.dp)
        }
    }
}

/** What can be done with the chosen downloads. */
@Composable
private fun PickedBar(home: Chosen, missing: Set<String>) {
    val app = LocalApp.current
    val c = Prism.colors
    val doer = rememberDoer()
    val all by app.store.items.collectAsStateWithLifecycle()
    val now = home.chosen.mapNotNull { all[it] }
    // The bar goes away with what it had, not with other buttons.
    var kept by remember { mutableStateOf(now) }
    if (now.isNotEmpty()) kept = now
    val items = kept
    val can = remember(items, missing) { doer.can(items, missing) }
    var menu by remember { mutableStateOf(false) }
    val first = listOf(Act.Restore, Act.Resume, Act.Pause, Act.Share, Act.Move, Act.Delete, Act.DeleteForGood).filter { it in can }
    fun run(a: Act) {
        doer.run(a, items)
        // A question about deleting can still be answered with no.
        if (a != Act.Delete && a != Act.DeleteFiles && a != Act.DeleteForGood) home.stop()
    }
    Row(
        Modifier.padding(horizontal = 16.dp).widthIn(max = 460.dp).fillMaxWidth().floats(Radii.bar).padding(6.dp).testTag("pick.bar"),
        Arrangement.SpaceEvenly, Alignment.CenterVertically,
    ) {
        for (a in first) BarButton(
            a.icon, if (a == Act.Move) t("Move") else if (a == Act.DeleteForGood) t("Delete") else t(a.label), { run(a) }, Modifier.testTag("pick.${a.name.lowercase()}"), danger = a.danger, says = t(a.label),
        )
        Box {
            BarButton("more-vertical", t("More…"), { menu = true }, Modifier.testTag("pick.more"), says = t("More"))
            ActMenu(menu, items, missing, { menu = false }, first.toSet()) { home.stop() }
        }
    }
}

/** Choosing several rows by moving the finger that holds one of them. */
@Stable
internal class Sweep(val scroll: LazyListState) {
    var anchor: String? = null
    var before: Set<String> = emptySet()

    fun begin(id: String, chosen: Set<String>) {
        anchor = id
        before = chosen
    }
}

internal fun Modifier.sweeping(sweep: Sweep, ids: List<String>, onChoose: (Set<String>) -> Unit): Modifier = composed {
    val now by rememberUpdatedState(ids)
    val choose by rememberUpdatedState(onChoose)
    val scope = rememberCoroutineScope()
    pointerInput(sweep) {
        val edge = 72.dp.toPx()
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
            sweep.anchor = null
            var last: String? = null
            var pace = 0f
            var rolling: Job? = null
            var y = down.position.y
            fun reach() {
                val from = sweep.anchor ?: return
                val at = sweep.scroll.layoutInfo.visibleItemsInfo.firstOrNull { y.toInt() in it.offset + sweep.scroll.layoutInfo.beforeContentPadding..it.offset + it.size + sweep.scroll.layoutInfo.beforeContentPadding }?.key as? String ?: return
                if (at == last) return
                val part = between(now, from, at)
                if (part.isEmpty()) return
                last = at
                choose(sweep.before + part)
            }
            try {
                while (true) {
                    val e = awaitPointerEvent(PointerEventPass.Initial)
                    val change = e.changes.firstOrNull { it.id == down.id } ?: break
                    if (!change.pressed) break
                    if (sweep.anchor == null || abs(change.position.y - down.position.y) < viewConfiguration.touchSlop && last == null) continue
                    y = change.position.y
                    change.consume()
                    reach()
                    pace = if (y < edge * 2) -14f else if (y > size.height - edge * 2) 14f else 0f
                    if (pace != 0f && rolling?.isActive != true) rolling = scope.launch {
                        while (pace != 0f) {
                            sweep.scroll.scrollBy(pace)
                            reach()
                            delay(16)
                        }
                    }
                }
            } finally {
                pace = 0f
                rolling?.cancel()
                sweep.anchor = null
            }
        }
    }
}
